//! Mobile (Android) Controller-Only Cross-Screen KVM client.
//!
//! Phase A/B scope: Android acts exclusively as a remote touchpad + keyboard +
//! manual clipboard controller for paired desktop peers (macOS / Windows).
//! Android never acts as a Controlled desktop screen and never shows other
//! mobile devices as remote KVM targets.

use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use engine::{
    inspect_connection_link, read_kvm_message, short_fingerprint_from_endpoint_id,
    write_kvm_message, KvmClipboardPayload, KvmControlMessage, KvmEdge, KvmInputEvent, KvmOs,
    KvmScreenMetrics, KvmTransportPath, PairedDeviceInfo, KVM_KEEPALIVE_INTERVAL_MS,
    KVM_MAX_INPUT_BATCH_LEN, KVM_PROTOCOL_VERSION,
};
use serde::{Deserialize, Serialize};
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Emitter as _, State};
use tokio::sync::{mpsc, oneshot};

use crate::state::AppStateMutex;

const MOBILE_HELLO_ACK_TIMEOUT_SECS: u64 = 50;
const REQUEST_CLIPBOARD_TIMEOUT_MS: u64 = 1500;
const MOBILE_DEFAULT_SCREEN: KvmScreenMetrics = KvmScreenMetrics {
    width_px: 1080,
    height_px: 2400,
    scale_factor: 3.0,
};

pub const EVENT_MOBILE_KVM_STATE_CHANGED: &str = "kvm-mobile-state-changed";
pub const EVENT_MOBILE_KVM_CLIPBOARD: &str = "kvm-mobile-clipboard";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MobileKvmPhase {
    Idle,
    Connecting,
    Connected,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MobileKvmTargetDto {
    pub id: String,
    pub name: String,
    pub os: String,
    pub online: bool,
    pub transport: KvmTransportPath,
    pub latency_ms: Option<f64>,
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MobileKvmStateDto {
    pub phase: MobileKvmPhase,
    pub peer_id: Option<String>,
    pub peer_name: Option<String>,
    pub peer_os: Option<KvmOs>,
    pub peer_screen: Option<KvmScreenMetrics>,
    pub transport: KvmTransportPath,
    pub latency_ms: Option<f64>,
    pub error: Option<String>,
}

impl Default for MobileKvmStateDto {
    fn default() -> Self {
        Self {
            phase: MobileKvmPhase::Idle,
            peer_id: None,
            peer_name: None,
            peer_os: None,
            peer_screen: None,
            transport: KvmTransportPath::Offline,
            latency_ms: None,
            error: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MobileKvmClipboardEvent {
    pub text: String,
    pub sha256: String,
    pub byte_len: usize,
}

struct ActiveMobileLink {
    session_id: u64,
    connection: iroh::endpoint::Connection,
    outbound_tx: mpsc::UnboundedSender<KvmControlMessage>,
    next_seq: u64,
    reader_task: JoinHandle<()>,
    writer_task: JoinHandle<()>,
    keepalive_task: JoinHandle<()>,
}

impl ActiveMobileLink {
    fn abort_all(self) {
        self.reader_task.abort();
        self.writer_task.abort();
        self.keepalive_task.abort();
        self.connection.close(0u32.into(), b"mobile kvm disconnect");
    }
}

struct MobileKvmInner {
    state: MobileKvmStateDto,
    active: Option<ActiveMobileLink>,
    next_session_id: u64,
    pending_clipboard: Option<oneshot::Sender<Option<String>>>,
    last_inbound_sha256: Option<String>,
}

pub struct MobileKvmManager {
    app: AppHandle,
    inner: StdMutex<MobileKvmInner>,
}

impl MobileKvmManager {
    pub fn new(app: AppHandle) -> Arc<Self> {
        Arc::new(Self {
            app,
            inner: StdMutex::new(MobileKvmInner {
                state: MobileKvmStateDto::default(),
                active: None,
                next_session_id: 1,
                pending_clipboard: None,
                last_inbound_sha256: None,
            }),
        })
    }

    pub fn current_state(&self) -> MobileKvmStateDto {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .state
            .clone()
    }

    fn set_and_emit_state(&self, next: MobileKvmStateDto) {
        {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.state = next.clone();
        }
        let _ = self.app.emit(EVENT_MOBILE_KVM_STATE_CHANGED, next);
    }

    fn allocate_session_id(&self) -> u64 {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let id = guard.next_session_id;
        guard.next_session_id = guard.next_session_id.wrapping_add(1).max(1);
        id
    }

    pub async fn list_targets(
        &self,
        node_state: &AppStateMutex,
    ) -> Result<Vec<MobileKvmTargetDto>, String> {
        let node = {
            let guard = node_state.lock().await;
            guard.node.clone()
        };
        let Some(node) = node else {
            return Ok(Vec::new());
        };

        let paired = node.list_paired().unwrap_or_default();
        let mut links = Vec::with_capacity(paired.len());
        for device in &paired {
            if device.pairing_status.is_active()
                && device.online
                && normalize_desktop_target_os(&device.os).is_some()
            {
                let quality = node.inspect_paired_link(&device.endpoint_id).await;
                links.push((device.endpoint_id.clone(), quality));
            }
        }
        Ok(build_mobile_targets_from_paired(&paired, &links))
    }

    pub async fn connect(
        self: &Arc<Self>,
        node_state: &AppStateMutex,
        peer_id: String,
        allow_relay: bool,
    ) -> Result<MobileKvmStateDto, String> {
        let trimmed_peer = peer_id.trim().to_string();
        if trimmed_peer.is_empty() {
            return Err("Target device id is required".to_string());
        }

        // Disconnect any previous session cleanly before starting a new one.
        self.disconnect_internal(None).await;

        let node = {
            let guard = node_state.lock().await;
            guard.node.clone()
        }
        .ok_or_else(|| "Device network node is not ready yet".to_string())?;

        let paired = node.list_paired().unwrap_or_default();
        let target = paired
            .into_iter()
            .find(|d| {
                d.endpoint_id.eq_ignore_ascii_case(&trimmed_peer) && d.pairing_status.is_active()
            })
            .ok_or_else(|| "Selected device is no longer paired".to_string())?;

        let target_os_str = normalize_desktop_target_os(&target.os)
            .ok_or_else(|| "Only paired macOS or Windows desktops can be controlled".to_string())?;
        let expected_os = if target_os_str == "macos" {
            KvmOs::Macos
        } else {
            KvmOs::Windows
        };

        self.set_and_emit_state(MobileKvmStateDto {
            phase: MobileKvmPhase::Connecting,
            peer_id: Some(target.endpoint_id.clone()),
            peer_name: Some(target.display_name.clone()),
            peer_os: Some(expected_os),
            peer_screen: None,
            transport: KvmTransportPath::Offline,
            latency_ms: None,
            error: None,
        });

        let conn = match node.connect_kvm(&target.endpoint_id).await {
            Ok(c) => c,
            Err(e) => {
                let msg = format!("Failed to connect KVM channel: {e}");
                self.set_and_emit_state(MobileKvmStateDto {
                    phase: MobileKvmPhase::Error,
                    peer_id: Some(target.endpoint_id),
                    peer_name: Some(target.display_name),
                    peer_os: Some(expected_os),
                    error: Some(msg.clone()),
                    ..Default::default()
                });
                return Err(msg);
            }
        };

        let link_quality = inspect_connection_link(&conn);
        if link_quality.path == KvmTransportPath::Relay && !allow_relay {
            conn.close(403u32.into(), b"relay disabled by mobile kvm policy");
            let msg =
                "LAN direct path unavailable (enable Allow Relay to connect remotely)".to_string();
            self.set_and_emit_state(MobileKvmStateDto {
                phase: MobileKvmPhase::Error,
                peer_id: Some(target.endpoint_id),
                peer_name: Some(target.display_name),
                peer_os: Some(expected_os),
                error: Some(msg.clone()),
                ..Default::default()
            });
            return Err(msg);
        }

        let (mut send, mut recv) = match conn.open_bi().await {
            Ok(streams) => streams,
            Err(e) => {
                conn.close(0u32.into(), b"open_bi failed");
                let msg = format!("Failed to open KVM control stream: {e}");
                self.set_and_emit_state(MobileKvmStateDto {
                    phase: MobileKvmPhase::Error,
                    peer_id: Some(target.endpoint_id),
                    peer_name: Some(target.display_name),
                    peer_os: Some(expected_os),
                    error: Some(msg.clone()),
                    ..Default::default()
                });
                return Err(msg);
            }
        };

        let local_info = node.device_info();
        if let Err(e) = write_kvm_message(
            &mut send,
            &KvmControlMessage::Hello {
                version: KVM_PROTOCOL_VERSION,
                device_name: local_info.display_name,
                // Desktop v1.0.0 peers treat `KvmOs::Android` as the mobile
                // touchpad controller marker (skipping cursor warp & edge glow).
                // Keep sending it on both Android and iOS for wire compatibility.
                os: KvmOs::Android,
                screen: MOBILE_DEFAULT_SCREEN,
                allow_relay,
            },
        )
        .await
        {
            conn.close(0u32.into(), b"hello send failed");
            let msg = format!("Failed to send KVM Hello: {e}");
            self.set_and_emit_state(MobileKvmStateDto {
                phase: MobileKvmPhase::Error,
                peer_id: Some(target.endpoint_id),
                peer_name: Some(target.display_name),
                peer_os: Some(expected_os),
                error: Some(msg.clone()),
                ..Default::default()
            });
            return Err(msg);
        }

        let ack = match tokio::time::timeout(
            Duration::from_secs(MOBILE_HELLO_ACK_TIMEOUT_SECS),
            read_kvm_message(&mut recv),
        )
        .await
        {
            Ok(Ok(msg)) => msg,
            Ok(Err(e)) => {
                conn.close(0u32.into(), b"hello ack read failed");
                let msg = format!("Failed reading KVM HelloAck: {e}");
                self.set_and_emit_state(MobileKvmStateDto {
                    phase: MobileKvmPhase::Error,
                    peer_id: Some(target.endpoint_id),
                    peer_name: Some(target.display_name),
                    peer_os: Some(expected_os),
                    error: Some(msg.clone()),
                    ..Default::default()
                });
                return Err(msg);
            }
            Err(_) => {
                conn.close(0u32.into(), b"hello ack timeout");
                let msg = "Timed out waiting for desktop authorization".to_string();
                self.set_and_emit_state(MobileKvmStateDto {
                    phase: MobileKvmPhase::Error,
                    peer_id: Some(target.endpoint_id),
                    peer_name: Some(target.display_name),
                    peer_os: Some(expected_os),
                    error: Some(msg.clone()),
                    ..Default::default()
                });
                return Err(msg);
            }
        };

        let (peer_name, peer_os, peer_screen) = match ack {
            KvmControlMessage::HelloAck {
                accepted: true,
                device_name,
                os,
                screen,
                ..
            } => (
                if device_name.trim().is_empty() {
                    target.display_name.clone()
                } else {
                    device_name
                },
                os,
                screen.sanitized(),
            ),
            KvmControlMessage::HelloAck {
                accepted: false,
                reason,
                ..
            } => {
                conn.close(0u32.into(), b"hello rejected");
                let msg = reason
                    .unwrap_or_else(|| "Desktop declined mobile touchpad connection".to_string());
                self.set_and_emit_state(MobileKvmStateDto {
                    phase: MobileKvmPhase::Error,
                    peer_id: Some(target.endpoint_id),
                    peer_name: Some(target.display_name),
                    peer_os: Some(expected_os),
                    error: Some(msg.clone()),
                    ..Default::default()
                });
                return Err(msg);
            }
            _ => {
                conn.close(0u32.into(), b"unexpected handshake response");
                let msg = "Unexpected handshake response from desktop".to_string();
                self.set_and_emit_state(MobileKvmStateDto {
                    phase: MobileKvmPhase::Error,
                    peer_id: Some(target.endpoint_id),
                    peer_name: Some(target.display_name),
                    peer_os: Some(expected_os),
                    error: Some(msg.clone()),
                    ..Default::default()
                });
                return Err(msg);
            }
        };

        // Activate controlled desktop session (desktop skips warp & glow for Android).
        if let Err(e) = write_kvm_message(
            &mut send,
            &KvmControlMessage::EnterScreen {
                entry_edge: KvmEdge::Left,
                entry_norm_x: 0.5,
                entry_norm_y: 0.5,
                clipboard: None,
            },
        )
        .await
        {
            conn.close(0u32.into(), b"enter screen failed");
            let msg = format!("Failed to enter desktop control session: {e}");
            self.set_and_emit_state(MobileKvmStateDto {
                phase: MobileKvmPhase::Error,
                peer_id: Some(target.endpoint_id),
                peer_name: Some(peer_name),
                peer_os: Some(peer_os),
                error: Some(msg.clone()),
                ..Default::default()
            });
            return Err(msg);
        }

        let session_id = self.allocate_session_id();
        let (outbound_tx, mut outbound_rx) = mpsc::unbounded_channel::<KvmControlMessage>();

        let writer_task = tauri::async_runtime::spawn(async move {
            while let Some(msg) = outbound_rx.recv().await {
                if write_kvm_message(&mut send, &msg).await.is_err() {
                    break;
                }
            }
            let _ = send.finish();
        });

        let mgr_reader = Arc::clone(self);
        let reader_task = tauri::async_runtime::spawn(async move {
            let mut disconnect_error: Option<String> = None;
            loop {
                match read_kvm_message(&mut recv).await {
                    Ok(KvmControlMessage::ClipboardSync { clipboard }) => {
                        if clipboard.validate().is_ok() {
                            mgr_reader.handle_inbound_clipboard(clipboard);
                        }
                    }
                    Ok(KvmControlMessage::ScreenMetricsUpdate { screen }) => {
                        mgr_reader.update_connected_screen(session_id, screen.sanitized());
                    }
                    Ok(KvmControlMessage::Pong { .. }) => {}
                    Ok(KvmControlMessage::Disconnect { reason }) => {
                        if !reason.trim().is_empty() {
                            disconnect_error = Some(reason);
                        }
                        break;
                    }
                    Err(_) => {
                        disconnect_error = Some("Connection to desktop closed".to_string());
                        break;
                    }
                    Ok(_) => {}
                }
            }
            mgr_reader
                .handle_session_ended(session_id, disconnect_error)
                .await;
        });

        let keepalive_tx = outbound_tx.clone();
        let keepalive_conn = conn.clone();
        let mgr_keepalive = Arc::clone(self);
        let keepalive_task = tauri::async_runtime::spawn(async move {
            let mut ticker =
                tokio::time::interval(Duration::from_millis(KVM_KEEPALIVE_INTERVAL_MS));
            let mut ping_seq: u64 = 0;
            loop {
                ticker.tick().await;
                if keepalive_conn.close_reason().is_some() {
                    break;
                }
                let quality = inspect_connection_link(&keepalive_conn);
                if quality.path == KvmTransportPath::Relay && !allow_relay {
                    let _ = keepalive_tx.send(KvmControlMessage::ReleaseAllKeys);
                    let _ = keepalive_tx.send(KvmControlMessage::Disconnect {
                        reason: "relay disabled by mobile kvm policy".to_string(),
                    });
                    keepalive_conn.close(403u32.into(), b"relay disabled by mobile kvm policy");
                    mgr_keepalive
                        .handle_session_ended(
                            session_id,
                            Some("LAN direct path lost while Allow Relay is disabled".to_string()),
                        )
                        .await;
                    break;
                }
                mgr_keepalive.refresh_link_if_needed(session_id, quality.path, quality.rtt_ms);
                ping_seq = ping_seq.wrapping_add(1);
                if keepalive_tx
                    .send(KvmControlMessage::Ping {
                        seq: ping_seq,
                        sent_at_ms: now_epoch_ms(),
                    })
                    .is_err()
                {
                    break;
                }
            }
        });

        let initial_quality = inspect_connection_link(&conn);
        let connected_state = MobileKvmStateDto {
            phase: MobileKvmPhase::Connected,
            peer_id: Some(target.endpoint_id.clone()),
            peer_name: Some(peer_name),
            peer_os: Some(peer_os),
            peer_screen: Some(peer_screen),
            transport: initial_quality.path,
            latency_ms: initial_quality.rtt_ms,
            error: None,
        };

        {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(prev) = guard.active.replace(ActiveMobileLink {
                session_id,
                connection: conn,
                outbound_tx,
                next_seq: 1,
                reader_task,
                writer_task,
                keepalive_task,
            }) {
                prev.abort_all();
            }
            guard.state = connected_state.clone();
        }
        let _ = self
            .app
            .emit(EVENT_MOBILE_KVM_STATE_CHANGED, connected_state.clone());

        Ok(connected_state)
    }

    pub async fn disconnect(&self) -> MobileKvmStateDto {
        self.disconnect_internal(None).await
    }

    async fn disconnect_internal(&self, error_reason: Option<String>) -> MobileKvmStateDto {
        let link = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(waiter) = guard.pending_clipboard.take() {
                let _ = waiter.send(None);
            }
            guard.active.take()
        };

        if let Some(active) = link {
            let _ = active.outbound_tx.send(KvmControlMessage::ReleaseAllKeys);
            let _ = active.outbound_tx.send(KvmControlMessage::LeaveScreen {
                park_cursor: false,
                clipboard: None,
            });
            let _ = active.outbound_tx.send(KvmControlMessage::Disconnect {
                reason: error_reason
                    .clone()
                    .unwrap_or_else(|| "mobile user disconnected".to_string()),
            });
            tokio::time::sleep(Duration::from_millis(25)).await;
            active.abort_all();
        }

        let next = MobileKvmStateDto {
            phase: if error_reason.is_some() {
                MobileKvmPhase::Error
            } else {
                MobileKvmPhase::Idle
            },
            error: error_reason,
            ..Default::default()
        };
        self.set_and_emit_state(next.clone());
        next
    }

    async fn handle_session_ended(&self, session_id: u64, error_reason: Option<String>) {
        let should_clear = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if guard
                .active
                .as_ref()
                .is_some_and(|a| a.session_id == session_id)
            {
                if let Some(waiter) = guard.pending_clipboard.take() {
                    let _ = waiter.send(None);
                }
                if let Some(active) = guard.active.take() {
                    active.abort_all();
                }
                true
            } else {
                false
            }
        };

        if should_clear {
            let next = MobileKvmStateDto {
                phase: if error_reason.is_some() {
                    MobileKvmPhase::Error
                } else {
                    MobileKvmPhase::Idle
                },
                error: error_reason,
                ..Default::default()
            };
            self.set_and_emit_state(next);
        }
    }

    fn update_connected_screen(&self, session_id: u64, screen: KvmScreenMetrics) {
        let next = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if !guard
                .active
                .as_ref()
                .is_some_and(|a| a.session_id == session_id)
            {
                return;
            }
            guard.state.peer_screen = Some(screen);
            guard.state.clone()
        };
        let _ = self.app.emit(EVENT_MOBILE_KVM_STATE_CHANGED, next);
    }

    fn refresh_link_if_needed(
        &self,
        session_id: u64,
        next_path: KvmTransportPath,
        next_rtt: Option<f64>,
    ) {
        let next = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if !guard
                .active
                .as_ref()
                .is_some_and(|a| a.session_id == session_id)
            {
                return;
            }
            let rtt_changed = match (guard.state.latency_ms, next_rtt) {
                (None, None) => false,
                (Some(a), Some(b)) => (a - b).abs() >= 1.5,
                _ => true,
            };
            if guard.state.transport == next_path && !rtt_changed {
                return;
            }
            guard.state.transport = next_path;
            guard.state.latency_ms = next_rtt;
            guard.state.clone()
        };
        let _ = self.app.emit(EVENT_MOBILE_KVM_STATE_CHANGED, next);
    }

    fn handle_inbound_clipboard(&self, payload: KvmClipboardPayload) {
        if payload.is_image() && payload.text.is_empty() {
            let waiter = {
                let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                guard.last_inbound_sha256 = Some(payload.sha256);
                guard.pending_clipboard.take()
            };
            if let Some(tx) = waiter {
                let _ = tx.send(None);
            }
            return;
        }
        let text = payload.text.clone();
        let event = MobileKvmClipboardEvent {
            byte_len: payload.text.len(),
            text: payload.text,
            sha256: payload.sha256.clone(),
        };
        let waiter = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.last_inbound_sha256 = Some(payload.sha256);
            guard.pending_clipboard.take()
        };
        if let Some(tx) = waiter {
            let _ = tx.send(Some(text));
        }
        let _ = self.app.emit(EVENT_MOBILE_KVM_CLIPBOARD, event);
    }

    pub fn send_input(&self, events: Vec<KvmInputEvent>) -> Result<(), String> {
        if events.is_empty() {
            return Ok(());
        }
        for ev in &events {
            ev.validate()
                .map_err(|e| format!("Invalid input event: {e}"))?;
        }

        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let active = guard
            .active
            .as_mut()
            .ok_or_else(|| "Not connected to any desktop".to_string())?;

        for chunk in events.chunks(KVM_MAX_INPUT_BATCH_LEN) {
            let seq = active.next_seq;
            active.next_seq = active.next_seq.wrapping_add(1).max(1);
            active
                .outbound_tx
                .send(KvmControlMessage::InputBatch {
                    seq,
                    events: chunk.to_vec(),
                })
                .map_err(|_| "KVM outbound channel closed".to_string())?;
        }
        Ok(())
    }

    pub fn push_clipboard(&self, text: String) -> Result<bool, String> {
        if text.is_empty() {
            return Ok(false);
        }
        let payload = KvmClipboardPayload::from_text(text)
            .map_err(|e| format!("Clipboard text exceeds limit: {e}"))?;

        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard
            .last_inbound_sha256
            .as_ref()
            .is_some_and(|h| h.eq_ignore_ascii_case(&payload.sha256))
        {
            // Loop guard: desktop just sent this exact content to us.
            return Ok(false);
        }
        let active = guard
            .active
            .as_ref()
            .ok_or_else(|| "Not connected to any desktop".to_string())?;
        active
            .outbound_tx
            .send(KvmControlMessage::ClipboardSync { clipboard: payload })
            .map_err(|_| "KVM outbound channel closed".to_string())?;
        Ok(true)
    }

    pub async fn request_clipboard(&self) -> Result<Option<String>, String> {
        let rx = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let (tx, rx) = oneshot::channel::<Option<String>>();
            if let Some(prev) = guard.pending_clipboard.replace(tx) {
                let _ = prev.send(None);
            }
            let active = guard
                .active
                .as_ref()
                .ok_or_else(|| "Not connected to any desktop".to_string())?;
            active
                .outbound_tx
                .send(KvmControlMessage::RequestClipboard)
                .map_err(|_| "KVM outbound channel closed".to_string())?;
            rx
        };

        match tokio::time::timeout(Duration::from_millis(REQUEST_CLIPBOARD_TIMEOUT_MS), rx).await {
            Ok(Ok(text)) => Ok(text),
            Ok(Err(_)) | Err(_) => {
                let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                guard.pending_clipboard = None;
                Ok(None)
            }
        }
    }
}

pub fn normalize_desktop_target_os(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "macos" | "darwin" | "mac" => Some("macos"),
        "windows" | "win32" | "win" => Some("windows"),
        // Phase A/B: mobile never controls Android/iOS/Linux peers.
        _ => None,
    }
}

pub fn build_mobile_targets_from_paired(
    paired: &[PairedDeviceInfo],
    links: &[(String, engine::KvmLinkQuality)],
) -> Vec<MobileKvmTargetDto> {
    let mut targets = Vec::new();
    for device in paired {
        if !device.pairing_status.is_active() {
            continue;
        }
        let Some(os) = normalize_desktop_target_os(&device.os) else {
            continue;
        };
        let quality = links
            .iter()
            .find(|(id, _)| id.eq_ignore_ascii_case(&device.endpoint_id))
            .map(|(_, q)| *q)
            .unwrap_or(engine::KvmLinkQuality {
                path: KvmTransportPath::Offline,
                rtt_ms: None,
            });
        let online = device.online && quality.path != KvmTransportPath::Offline;
        targets.push(MobileKvmTargetDto {
            id: device.endpoint_id.clone(),
            name: device.effective_display_name().to_string(),
            os: os.to_string(),
            online,
            transport: if online {
                quality.path
            } else {
                KvmTransportPath::Offline
            },
            latency_ms: if online { quality.rtt_ms } else { None },
            fingerprint: short_fingerprint_from_endpoint_id(&device.endpoint_id),
        });
    }
    targets
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

// ---- Tauri Commands ----

#[tauri::command]
pub async fn kvm_mobile_list_targets(
    manager: State<'_, Arc<MobileKvmManager>>,
    app_state: State<'_, AppStateMutex>,
) -> Result<Vec<MobileKvmTargetDto>, String> {
    manager.inner().list_targets(app_state.inner()).await
}

#[tauri::command]
pub async fn kvm_mobile_connect(
    manager: State<'_, Arc<MobileKvmManager>>,
    app_state: State<'_, AppStateMutex>,
    peer_id: String,
    allow_relay: bool,
) -> Result<MobileKvmStateDto, String> {
    manager
        .inner()
        .connect(app_state.inner(), peer_id, allow_relay)
        .await
}

#[tauri::command]
pub async fn kvm_mobile_disconnect(
    manager: State<'_, Arc<MobileKvmManager>>,
) -> Result<MobileKvmStateDto, String> {
    Ok(manager.inner().disconnect().await)
}

#[tauri::command]
pub fn kvm_mobile_send_input(
    manager: State<'_, Arc<MobileKvmManager>>,
    events: Vec<KvmInputEvent>,
) -> Result<(), String> {
    manager.inner().send_input(events)
}

#[tauri::command]
pub fn kvm_mobile_push_clipboard(
    manager: State<'_, Arc<MobileKvmManager>>,
    text: String,
) -> Result<bool, String> {
    manager.inner().push_clipboard(text)
}

#[tauri::command]
pub async fn kvm_mobile_request_clipboard(
    manager: State<'_, Arc<MobileKvmManager>>,
) -> Result<Option<String>, String> {
    manager.inner().request_clipboard().await
}

#[tauri::command]
pub fn kvm_mobile_get_state(
    manager: State<'_, Arc<MobileKvmManager>>,
) -> Result<MobileKvmStateDto, String> {
    Ok(manager.inner().current_state())
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::PairingStatus;

    fn fake_device(id: &str, name: &str, os: &str, online: bool, active: bool) -> PairedDeviceInfo {
        PairedDeviceInfo {
            endpoint_id: id.to_string(),
            display_name: name.to_string(),
            device_type: "desktop".to_string(),
            os: os.to_string(),
            paired_at: 1_700_000_000_000,
            last_seen_at: 1_700_000_000_000,
            relay_url: None,
            pairing_status: if active {
                PairingStatus::Active
            } else {
                PairingStatus::UnpairedRemotely
            },
            trusted: false,
            local_alias: None,
            avatar_hash: None,
            avatar_updated_at: None,
            profile_updated_at: 0,
            online,
        }
    }

    #[test]
    fn filters_mobile_targets_to_active_paired_desktops_only() {
        let paired = vec![
            fake_device("mac-1", "MacBook Pro", "macos", true, true),
            fake_device("win-1", "Win PC", "Windows", true, true),
            fake_device("and-1", "Pixel 9", "android", true, true),
            fake_device("ios-1", "iPhone", "ios", true, true),
            fake_device("unpaired-mac", "Old Mac", "darwin", true, false),
        ];
        let links = vec![
            (
                "mac-1".to_string(),
                engine::KvmLinkQuality {
                    path: KvmTransportPath::Direct,
                    rtt_ms: Some(3.2),
                },
            ),
            (
                "win-1".to_string(),
                engine::KvmLinkQuality {
                    path: KvmTransportPath::Offline,
                    rtt_ms: None,
                },
            ),
        ];

        let targets = build_mobile_targets_from_paired(&paired, &links);
        assert_eq!(targets.len(), 2);
        assert_eq!(targets[0].id, "mac-1");
        assert_eq!(targets[0].os, "macos");
        assert!(targets[0].online);
        assert_eq!(targets[0].transport, KvmTransportPath::Direct);
        assert_eq!(targets[0].latency_ms, Some(3.2));

        assert_eq!(targets[1].id, "win-1");
        assert_eq!(targets[1].os, "windows");
        assert!(!targets[1].online);
        assert_eq!(targets[1].transport, KvmTransportPath::Offline);
    }

    #[test]
    fn mobile_payload_rejects_oversized_clipboard_and_text_input() {
        let big = "x".repeat(engine::KVM_MAX_CLIPBOARD_BYTES + 1);
        assert!(KvmClipboardPayload::from_text(big).is_err());

        let too_long_ime = KvmInputEvent::TextInput {
            text: "a".repeat(engine::KVM_MAX_TEXT_INPUT_BYTES + 1),
        };
        assert!(too_long_ime.validate().is_err());

        let ok_ime = KvmInputEvent::TextInput {
            text: "你好世界".to_string(),
        };
        assert!(ok_ime.validate().is_ok());
    }
}
