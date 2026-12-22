//! Cross-Screen KVM runtime coordinator managing both Controller (主控端) and
//! Controlled (被控端) lifecycles, edge crossing dwell + 48px corner dead-zones,
//! LAN-direct policy enforcement, first-time Controlled authorization + trust
//! whitelist, bidirectional plain-text clipboard sync, 450ms keepalive / 1500ms
//! watchdog key-release safety, and native edge glow + Floating Ball / Tray sync.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use engine::{
    inspect_connection_link, read_kvm_message, short_fingerprint_from_endpoint_id,
    write_kvm_message, KvmControlMessage, KvmEdge, KvmIncomingConnection, KvmInputEvent,
    KvmLinkQuality, KvmOs, KvmScreenMetrics, KvmTransportPath, NodeService, PairedDeviceInfo,
    KVM_KEEPALIVE_INTERVAL_MS, KVM_MAX_INPUT_BATCH_LEN, KVM_PROTOCOL_VERSION,
    KVM_WATCHDOG_TIMEOUT_MS,
};
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Emitter as _};
use tokio::sync::{mpsc, oneshot, Mutex as AsyncMutex};

use super::backend::{self, CaptureHandle, HeldInputState, KvmCapturedEvent};
use super::clipboard::ClipboardSyncGuard;
use super::edge_glow;
use super::keymap::{self, HotkeyChord};
use super::layout::{self, CrossingDirection, LogicalSize, ScreenRect};
use super::trust::{self, KvmConfigStore};
use super::types::{
    KvmActiveSessionStatus, KvmEdgeFeedbackMode, KvmPendingAuthRequestDto, KvmPermissionStatus,
    KvmPersistedConfig, KvmPreferences, KvmRemoteLayoutEntry, KvmResidualCursorMode, KvmRole,
    KvmScreenDto, KvmSessionPhase, KvmStateSnapshot, KvmTrustedControllerDto,
};
use super::{current_kvm_os, current_kvm_platform_name, is_kvm_platform_supported};

const CONTROLLED_AUTH_TIMEOUT_SECS: u64 = 45;
const EDGE_TRIGGER_THRESHOLD_PX: f64 = 2.0;
const KVM_DISCONNECT_REASON_HOST_MANUAL: &str = "host_manual_disconnect";
const KVM_DISCONNECT_REASON_SCREEN_LOCKED: &str = "host_screen_locked";
const EDGE_REENTRY_COOLDOWN_MS: u64 = 160;
const HOST_MANUAL_DISCONNECT_COOLDOWN_MS: u64 = 5_000;
const SCREEN_LOCKED_COOLDOWN_MS: u64 = 2_000;
const REMOTE_DROP_COOLDOWN_MS: u64 = 800;
const CONNECT_ERROR_COOLDOWN_MS: u64 = 1_500;
const QUIC_GRACEFUL_CLOSE_DRAIN_MS: u64 = 150;

static NEXT_CONTROLLED_SESSION_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy)]
struct AuthDecision {
    allow: bool,
    remember: bool,
}

struct PendingAuthEntry {
    request: KvmPendingAuthRequestDto,
    responder: oneshot::Sender<AuthDecision>,
}

/// Snapshot of a remote display used inside the synchronous OS capture callback.
#[derive(Debug, Clone)]
struct RemoteCanvasSnapshot {
    id: String,
    name: String,
    os: KvmOs,
    edge: KvmEdge,
    remote_rect: ScreenRect,
    online: bool,
    enabled: bool,
}

#[derive(Debug, Clone)]
struct EdgeDwellState {
    remote_id: String,
    edge: KvmEdge,
    started_at: Instant,
}

#[derive(Debug, Clone)]
struct ActiveRemoteTrack {
    remote_id: String,
    remote_os: KvmOs,
    edge_on_local: KvmEdge,
    remote_rect: ScreenRect,
    virtual_x: f64,
    virtual_y: f64,
}

/// Fast synchronous state accessed directly from the OS input-hook thread.
struct CaptureRuntimeState {
    local_os: KvmOs,
    local_rect: ScreenRect,
    local_screen_locked: bool,
    preferences: KvmPreferences,
    quick_switch_chord: Option<HotkeyChord>,
    panic_chord: Option<HotkeyChord>,
    remotes: Vec<RemoteCanvasSnapshot>,
    held_local_keys: HashSet<u16>,
    edge_dwell: Option<EdgeDwellState>,
    crossing_pending: Option<Instant>,
    reentry_cooldown_until: Option<Instant>,
    peer_reentry_cooldowns: HashMap<String, Instant>,
    active_remote: Option<ActiveRemoteTrack>,
}

impl CaptureRuntimeState {
    fn new() -> Self {
        let prefs = KvmPreferences::default();
        let metrics = backend::primary_screen_metrics();
        Self {
            local_os: current_kvm_os().unwrap_or(KvmOs::Macos),
            local_rect: layout::compute_local_rect("local", metrics),
            local_screen_locked: false,
            quick_switch_chord: HotkeyChord::parse(&prefs.quick_switch_hotkey),
            panic_chord: HotkeyChord::parse(&prefs.panic_hotkey),
            preferences: prefs,
            remotes: Vec::new(),
            held_local_keys: HashSet::new(),
            edge_dwell: None,
            crossing_pending: None,
            reentry_cooldown_until: None,
            peer_reentry_cooldowns: HashMap::new(),
            active_remote: None,
        }
    }

    fn update_preferences(&mut self, prefs: KvmPreferences) {
        self.quick_switch_chord = HotkeyChord::parse(&prefs.quick_switch_hotkey);
        self.panic_chord = HotkeyChord::parse(&prefs.panic_hotkey);
        self.preferences = prefs;
    }
}

enum ControllerSignal {
    CrossToRemote {
        remote_id: String,
        edge: KvmEdge,
        entry_norm_x: f64,
        entry_norm_y: f64,
        anchor_percent: f64,
    },
    ReturnToLocal {
        remote_id: String,
        edge: KvmEdge,
        local_x: f64,
        local_y: f64,
        anchor_percent: f64,
    },
    QuickSwitch,
    PanicRelease,
    ForwardInput(KvmInputEvent),
    ManualSwitch {
        remote_id: String,
    },
    ManualRelease,
    RemoteDisconnected {
        remote_id: String,
    },
    RemoteMetricsUpdated {
        remote_id: String,
        metrics: KvmScreenMetrics,
    },
    ReleaseAndAck(oneshot::Sender<()>),
}

struct ActiveControllerLink {
    peer_id: String,
    peer_name: String,
    peer_os: KvmOs,
    remote_metrics: KvmScreenMetrics,
    connection: iroh::endpoint::Connection,
    outbound_tx: mpsc::UnboundedSender<KvmControlMessage>,
    reader_task: JoinHandle<()>,
    writer_task: JoinHandle<()>,
    keepalive_task: JoinHandle<()>,
}

impl ActiveControllerLink {
    fn abort_all(self) {
        self.reader_task.abort();
        self.writer_task.abort();
        self.keepalive_task.abort();
        self.connection.close(0u32.into(), b"kvm disconnect");
    }
}

struct ControlledSessionHandle {
    session_id: u64,
    peer_id: String,
    peer_os: KvmOs,
    cancel_tx: Option<oneshot::Sender<String>>,
    connection: iroh::endpoint::Connection,
}

struct KvmMutableState {
    config: KvmPersistedConfig,
    session: KvmActiveSessionStatus,
    pending_auth: Option<PendingAuthEntry>,
    runtime_error: Option<String>,
    capture_handle: Option<CaptureHandle>,
    controller_signal_tx: Option<mpsc::UnboundedSender<ControllerSignal>>,
    controller_task: Option<JoinHandle<()>>,
    controlled_listener_task: Option<JoinHandle<()>>,
    active_controlled: Option<ControlledSessionHandle>,
}

pub struct KvmManager {
    app: AppHandle,
    store: KvmConfigStore,
    node: AsyncMutex<Option<Arc<NodeService>>>,
    state: StdMutex<KvmMutableState>,
    capture_state: Arc<StdMutex<CaptureRuntimeState>>,
    clipboard_guard: Arc<StdMutex<ClipboardSyncGuard>>,
}

impl KvmManager {
    pub fn new(app: AppHandle, data_dir: &Path) -> Arc<Self> {
        let store = KvmConfigStore::new(data_dir);
        let config = store.load();

        let mut cap_state = CaptureRuntimeState::new();
        cap_state.update_preferences(config.preferences.clone());

        Arc::new(Self {
            app,
            store,
            node: AsyncMutex::new(None),
            state: StdMutex::new(KvmMutableState {
                config,
                session: KvmActiveSessionStatus::default(),
                pending_auth: None,
                runtime_error: None,
                capture_handle: None,
                controller_signal_tx: None,
                controller_task: None,
                controlled_listener_task: None,
                active_controlled: None,
            }),
            capture_state: Arc::new(StdMutex::new(cap_state)),
            clipboard_guard: Arc::new(StdMutex::new(ClipboardSyncGuard::new())),
        })
    }

    /// Attaches the DashBeam `NodeService` once initialized and starts any
    /// enabled KVM runtime (Controller hook or Controlled listener).
    pub async fn attach_node(self: &Arc<Self>, node: Arc<NodeService>) {
        *self.node.lock().await = Some(node.clone());

        if is_kvm_platform_supported() {
            let (tx, rx) = mpsc::unbounded_channel();
            node.set_kvm_inbound_handler(Some(tx)).await;
            let mgr = Arc::clone(self);
            let task = tauri::async_runtime::spawn(async move {
                mgr.run_inbound_listener(rx).await;
            });
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(prev) = st.controlled_listener_task.replace(task) {
                prev.abort();
            }
        }

        self.refresh_canvas_snapshot().await;
        self.reconcile_runtime().await;
        self.broadcast_state().await;
    }

    pub async fn shutdown(self: &Arc<Self>) {
        self.stop_controller_runtime();
        self.stop_active_controlled(false);
        if let Some(node) = self.node.lock().await.clone() {
            node.set_kvm_inbound_handler(None).await;
        }
        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(task) = st.controlled_listener_task.take() {
                task.abort();
            }
            if let Some(pending) = st.pending_auth.take() {
                let _ = pending.responder.send(AuthDecision {
                    allow: false,
                    remember: false,
                });
            }
            st.session = KvmActiveSessionStatus::default();
        }
        edge_glow::hide_immediately(&self.app);
    }

    pub fn current_session_status(&self) -> KvmActiveSessionStatus {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .session
            .clone()
    }

    /// Builds a complete live `KvmStateSnapshot` for the frontend settings page
    /// and Floating Ball bridge.
    pub async fn get_state_snapshot(self: &Arc<Self>) -> KvmStateSnapshot {
        let local_metrics = backend::primary_screen_metrics();
        let permissions = backend::check_permissions();
        let supported = is_kvm_platform_supported();
        let platform = current_kvm_platform_name().to_string();

        let (local_id, local_name, paired_devices, link_map) = self.query_node_devices().await;
        let local_os = current_kvm_os().unwrap_or(KvmOs::Macos);

        let (config, pending_auth, session, runtime_error) = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            (
                st.config.clone(),
                st.pending_auth.as_ref().map(|p| p.request.clone()),
                st.session.clone(),
                st.runtime_error.clone(),
            )
        };

        let local_screen = KvmScreenDto {
            id: local_id,
            name: local_name,
            os: local_os,
            is_local: true,
            width_px: local_metrics.width_px,
            height_px: local_metrics.height_px,
            scale_factor: local_metrics.scale_factor,
            edge: None,
            offset: 0,
            online: true,
            transport: KvmTransportPath::Direct,
            latency_ms: Some(0.0),
            authorized: true,
            enabled: true,
        };

        let default_edges = [KvmEdge::Right, KvmEdge::Left, KvmEdge::Top, KvmEdge::Bottom];
        let mut remotes = Vec::new();
        let mut edge_index = 0usize;

        for device in &paired_devices {
            if !device.pairing_status.is_active() {
                continue;
            }
            let Some(peer_os) = parse_paired_kvm_os(&device.os) else {
                // Phase 1 targets macOS ↔ Windows only; skip mobile/Linux devices on canvas.
                continue;
            };
            let layout_entry = config
                .remote_layouts
                .get(&device.endpoint_id)
                .cloned()
                .unwrap_or_else(|| {
                    let edge = default_edges[edge_index % default_edges.len()];
                    edge_index += 1;
                    KvmRemoteLayoutEntry {
                        edge,
                        offset: 0,
                        enabled: true,
                        screen: default_screen_for_os(peer_os),
                        authorized: false,
                    }
                });
            let link =
                link_map
                    .get(&device.endpoint_id)
                    .copied()
                    .unwrap_or(engine::KvmLinkQuality {
                        path: KvmTransportPath::Offline,
                        rtt_ms: None,
                    });

            let online = device.online && link.path != KvmTransportPath::Offline;
            remotes.push(KvmScreenDto {
                id: device.endpoint_id.clone(),
                name: device.display_name.clone(),
                os: peer_os,
                is_local: false,
                width_px: layout_entry.screen.width_px,
                height_px: layout_entry.screen.height_px,
                scale_factor: layout_entry.screen.scale_factor,
                edge: Some(layout_entry.edge),
                offset: layout_entry.offset,
                online,
                transport: if online {
                    link.path
                } else {
                    KvmTransportPath::Offline
                },
                latency_ms: if online { link.rtt_ms } else { None },
                authorized: layout_entry.authorized,
                enabled: layout_entry.enabled,
            });
        }

        let trusted_controllers: Vec<KvmTrustedControllerDto> = config
            .trusted_controllers
            .iter()
            .map(|rec| {
                let paired = paired_devices
                    .iter()
                    .find(|d| d.endpoint_id.eq_ignore_ascii_case(&rec.id));
                let link = link_map
                    .get(&rec.id)
                    .copied()
                    .unwrap_or(engine::KvmLinkQuality {
                        path: KvmTransportPath::Offline,
                        rtt_ms: None,
                    });
                let online =
                    paired.is_some_and(|d| d.online) && link.path != KvmTransportPath::Offline;
                KvmTrustedControllerDto {
                    id: rec.id.clone(),
                    name: paired
                        .map(|d| d.display_name.clone())
                        .unwrap_or_else(|| rec.name.clone()),
                    os: rec.os,
                    fingerprint: rec.fingerprint.clone(),
                    trusted_at: trust::format_relative_timestamp_iso(rec.trusted_at_ms),
                    last_connected_at: trust::format_relative_timestamp_iso(
                        rec.last_connected_at_ms,
                    ),
                    transport: if online {
                        link.path
                    } else {
                        KvmTransportPath::Offline
                    },
                    latency_ms: if online { link.rtt_ms } else { None },
                    online,
                }
            })
            .collect();

        // Keep synchronous capture state in sync with latest display & paired topology.
        self.sync_capture_topology(local_metrics, &remotes);

        KvmStateSnapshot {
            supported,
            platform,
            permissions,
            local_screen,
            remotes,
            preferences: config.preferences,
            trusted_controllers,
            pending_auth,
            session,
            runtime_error,
        }
    }

    pub async fn update_preferences(
        self: &Arc<Self>,
        prefs: KvmPreferences,
    ) -> Result<KvmStateSnapshot, String> {
        let sanitized = prefs.sanitized();
        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.config.preferences = sanitized.clone();
            st.runtime_error = None;
            self.store.save(&st.config)?;
        }
        {
            let mut cap = self.capture_state.lock().unwrap_or_else(|e| e.into_inner());
            cap.update_preferences(sanitized);
        }

        self.reconcile_runtime().await;
        let snapshot = self.broadcast_state().await;
        Ok(snapshot)
    }

    pub async fn update_remote_layout(
        self: &Arc<Self>,
        remote_id: String,
        edge: KvmEdge,
        offset: i32,
        enabled: Option<bool>,
    ) -> Result<KvmStateSnapshot, String> {
        let local_metrics = backend::primary_screen_metrics();
        let local_size = layout::get_logical_size(local_metrics);

        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let entry = st
                .config
                .remote_layouts
                .entry(remote_id.clone())
                .or_default();
            let remote_size = layout::get_logical_size(entry.screen);
            entry.edge = edge;
            entry.offset =
                layout::clamp_offset_for_edge(local_size, remote_size, edge, offset as f64);
            if let Some(en) = enabled {
                entry.enabled = en;
            }
            self.store.save(&st.config)?;
        }

        let snapshot = self.broadcast_state().await;
        Ok(snapshot)
    }

    pub async fn respond_auth(
        self: &Arc<Self>,
        peer_id: String,
        allow: bool,
        remember: bool,
    ) -> Result<KvmStateSnapshot, String> {
        let sender = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            match st.pending_auth.take() {
                Some(entry) if entry.request.id.eq_ignore_ascii_case(&peer_id) => {
                    Some(entry.responder)
                }
                Some(entry) => {
                    // Put back unrelated request
                    st.pending_auth = Some(entry);
                    None
                }
                None => None,
            }
        };

        if let Some(tx) = sender {
            let _ = tx.send(AuthDecision { allow, remember });
        }

        let snapshot = self.broadcast_state().await;
        Ok(snapshot)
    }

    pub async fn revoke_trusted_controller(
        self: &Arc<Self>,
        peer_id: String,
    ) -> Result<KvmStateSnapshot, String> {
        let disconnect_handle = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            trust::revoke_trusted_controller(&mut st.config, &peer_id);
            self.store.save(&st.config)?;

            if st
                .active_controlled
                .as_ref()
                .is_some_and(|c| c.peer_id.eq_ignore_ascii_case(&peer_id))
            {
                st.active_controlled.take()
            } else {
                None
            }
        };

        if let Some(handle) = disconnect_handle {
            cancel_controlled_handle_gracefully(handle, 403, "kvm trust revoked".to_string());
        }

        let snapshot = self.broadcast_state().await;
        Ok(snapshot)
    }

    pub async fn switch_to_remote(self: &Arc<Self>, remote_id: String) -> Result<(), String> {
        let tx = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if !st.config.preferences.enabled || st.config.preferences.role != KvmRole::Controller {
                return Err("Enable KVM in Controller mode before switching screens".to_string());
            }
            st.controller_signal_tx.clone()
        };

        if let Some(tx) = tx {
            let _ = tx.send(ControllerSignal::ManualSwitch { remote_id });
            Ok(())
        } else {
            Err("KVM controller capture loop is not active (check OS permissions)".to_string())
        }
    }

    pub async fn release_control(self: &Arc<Self>) -> Result<KvmStateSnapshot, String> {
        // Controller side: send release signal & immediately drop local cursor suppression.
        // Controlled side (Option A): explicitly notify the controller and pause
        // Controlled receiving so the remote controller cannot silently auto-reconnect.
        let (controller_tx, controlled_handle, updated_prefs, paused_controlled_mode) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(cap) = st.capture_handle.as_ref() {
                cap.set_suppressed(false, None);
            }
            let controlled = st.active_controlled.take();
            let mut updated_prefs = None;
            let mut paused_controlled_mode = false;
            if let Some(ref handle) = controlled {
                let was_controlled_role = st.config.preferences.role == KvmRole::Controlled;
                if apply_host_manual_disconnect_policy(&mut st.config.preferences, handle.peer_os) {
                    let _ = self.store.save(&st.config);
                    updated_prefs = Some(st.config.preferences.clone());
                    paused_controlled_mode = was_controlled_role;
                }
            }
            (
                st.controller_signal_tx.clone(),
                controlled,
                updated_prefs,
                paused_controlled_mode,
            )
        };

        {
            let mut cap = self.capture_state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(prefs) = updated_prefs {
                cap.update_preferences(prefs);
            }
            cap.active_remote = None;
            cap.edge_dwell = None;
            cap.crossing_pending = None;
        }

        if let Some(tx) = controller_tx {
            let _ = tx.send(ControllerSignal::ManualRelease);
        }

        if let Some(handle) = controlled_handle {
            cancel_controlled_handle_gracefully(
                handle,
                0,
                KVM_DISCONNECT_REASON_HOST_MANUAL.to_string(),
            );
        }

        if paused_controlled_mode {
            self.reconcile_runtime().await;
        }

        self.set_session_status(KvmActiveSessionStatus::default())
            .await;
        Ok(self.broadcast_state().await)
    }

    pub fn preview_edge_glow(&self, edge: KvmEdge, anchor_percent: f64, target_name: String) {
        edge_glow::trigger_edge_glow(&self.app, edge, anchor_percent, target_name, "enter-remote");
    }

    pub async fn check_permissions(self: &Arc<Self>) -> KvmPermissionStatus {
        let perms = backend::check_permissions();
        self.reconcile_runtime().await;
        self.broadcast_state().await;
        perms
    }

    pub async fn request_permissions(self: &Arc<Self>) -> KvmPermissionStatus {
        let perms = backend::request_permissions();
        self.reconcile_runtime().await;
        self.broadcast_state().await;
        perms
    }

    pub fn open_permission_settings(&self, kind: &str) -> Result<(), String> {
        backend::open_permission_settings(kind)
    }

    pub async fn on_paired_devices_changed(self: &Arc<Self>) {
        self.refresh_canvas_snapshot().await;
        self.broadcast_state().await;
    }

    // ---- Internal Runtime Management ----

    async fn query_node_devices(
        &self,
    ) -> (
        String,
        String,
        Vec<PairedDeviceInfo>,
        HashMap<String, engine::KvmLinkQuality>,
    ) {
        let node = self.node.lock().await.clone();
        let Some(node) = node else {
            return (
                "local".to_string(),
                "This Device".to_string(),
                Vec::new(),
                HashMap::new(),
            );
        };

        let info = node.device_info();
        let devices = node.list_paired().unwrap_or_default();
        let mut links = HashMap::with_capacity(devices.len());
        for d in &devices {
            if d.pairing_status.is_active() && d.online {
                let quality = node.inspect_paired_link(&d.endpoint_id).await;
                links.insert(d.endpoint_id.clone(), quality);
            }
        }

        (info.endpoint_id, info.display_name, devices, links)
    }

    async fn refresh_canvas_snapshot(self: &Arc<Self>) {
        let _ = self.get_state_snapshot().await;
    }

    fn sync_capture_topology(&self, local_metrics: KvmScreenMetrics, remotes: &[KvmScreenDto]) {
        let local_rect = layout::compute_local_rect("local", local_metrics);
        let local_size = LogicalSize {
            width: local_rect.width,
            height: local_rect.height,
        };
        let mut entries = Vec::with_capacity(remotes.len());
        for remote in remotes {
            let Some(edge) = remote.edge else {
                continue;
            };
            let metrics = KvmScreenMetrics {
                width_px: remote.width_px,
                height_px: remote.height_px,
                scale_factor: remote.scale_factor,
            }
            .sanitized();
            let remote_rect =
                layout::compute_remote_rect(local_size, &remote.id, metrics, edge, remote.offset);
            entries.push(RemoteCanvasSnapshot {
                id: remote.id.clone(),
                name: remote.name.clone(),
                os: remote.os,
                edge,
                remote_rect,
                online: remote.online,
                enabled: remote.enabled,
            });
        }

        let mut cap = self.capture_state.lock().unwrap_or_else(|e| e.into_inner());
        cap.local_rect = local_rect;
        cap.remotes = entries;
        let updated_active = cap.active_remote.as_ref().and_then(|active| {
            cap.remotes
                .iter()
                .find(|r| r.id == active.remote_id)
                .map(|r| (r.edge, r.remote_rect.clone()))
        });
        if let (Some(active), Some((edge, new_rect))) = (cap.active_remote.as_mut(), updated_active)
        {
            active.edge_on_local = edge;
            if active.remote_rect != new_rect {
                remap_active_remote_for_rect(active, new_rect);
            }
        }
    }

    async fn reconcile_runtime(self: &Arc<Self>) {
        if !is_kvm_platform_supported() {
            self.stop_controller_runtime();
            self.stop_active_controlled(false);
            return;
        }

        let prefs = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.config.preferences.clone()
        };

        if prefs.enabled && prefs.edge_feedback_mode == KvmEdgeFeedbackMode::Glow {
            edge_glow::prewarm(&self.app);
        }

        if !prefs.enabled {
            self.stop_controller_runtime();
            self.stop_active_controlled(false);
            self.set_session_status(KvmActiveSessionStatus::default())
                .await;
            return;
        }

        match prefs.role {
            KvmRole::Controller => {
                self.stop_active_controlled(prefs.allow_mobile_controller);
                self.ensure_controller_runtime();
            }
            KvmRole::Controlled => {
                if !prefs.allow_mobile_controller {
                    self.stop_non_desktop_controlled();
                }
                self.stop_controller_runtime();
                let perms = backend::check_permissions();
                match should_admit_inbound_permissions(&perms) {
                    Ok(()) => self.set_runtime_error(None),
                    Err(reason) => self.set_runtime_error(Some(reason.to_string())),
                }
            }
        }
    }

    fn ensure_controller_runtime(self: &Arc<Self>) {
        let already_running = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.capture_handle.is_some() && st.controller_task.is_some()
        };
        if already_running {
            return;
        }

        let (sig_tx, sig_rx) = mpsc::unbounded_channel::<ControllerSignal>();
        let cap_state = Arc::clone(&self.capture_state);
        let suppression = Arc::new(backend::CaptureSuppressionState::new());
        let suppression_cb = Arc::clone(&suppression);
        let sig_tx_cb = sig_tx.clone();

        let callback: backend::CaptureCallback = Arc::new(move |event| {
            handle_captured_event(&cap_state, &suppression_cb, &sig_tx_cb, event)
        });

        match backend::start_capture(callback, suppression) {
            Ok(handle) => {
                let mgr = Arc::clone(self);
                let task = tauri::async_runtime::spawn(async move {
                    mgr.run_controller_loop(sig_rx).await;
                });

                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                st.capture_handle = Some(handle);
                st.controller_signal_tx = Some(sig_tx);
                st.controller_task = Some(task);
                st.runtime_error = None;
            }
            Err(err) => {
                tracing::warn!(%err, "failed to start KVM controller capture hook");
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                st.runtime_error = Some(err);
            }
        }
    }

    fn stop_controller_runtime(&self) {
        let (handle, task) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.controller_signal_tx = None;
            (st.capture_handle.take(), st.controller_task.take())
        };
        if let Some(h) = handle {
            h.set_suppressed(false, None);
            drop(h);
        }
        if let Some(t) = task {
            t.abort();
        }
        let mut cap = self.capture_state.lock().unwrap_or_else(|e| e.into_inner());
        cap.active_remote = None;
        cap.edge_dwell = None;
        cap.crossing_pending = None;
        cap.held_local_keys.clear();
    }

    fn stop_active_controlled(&self, keep_android: bool) {
        let handle = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if keep_android
                && st
                    .active_controlled
                    .as_ref()
                    .is_some_and(|h| h.peer_os == KvmOs::Android)
            {
                None
            } else {
                st.active_controlled.take()
            }
        };
        if let Some(h) = handle {
            cancel_controlled_handle_gracefully(h, 0, "kvm role switched".to_string());
        }
    }

    fn stop_non_desktop_controlled(&self) {
        let handle = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if st
                .active_controlled
                .as_ref()
                .is_some_and(|h| h.peer_os == KvmOs::Android)
            {
                st.active_controlled.take()
            } else {
                None
            }
        };
        if let Some(h) = handle {
            cancel_controlled_handle_gracefully(h, 0, "mobile kvm disabled".to_string());
        }
    }

    fn set_runtime_error(&self, err: Option<String>) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.runtime_error = err;
    }

    fn set_local_suppression(&self, suppressed: bool, anchor: Option<(f64, f64)>) {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(handle) = st.capture_handle.as_ref() {
            handle.set_suppressed(suppressed, anchor);
        }
    }

    async fn set_session_status(self: &Arc<Self>, status: KvmActiveSessionStatus) {
        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if st.session == status {
                return;
            }
            st.session = status.clone();
        }
        let _ = self.app.emit("kvm-session-changed", &status);
        crate::tray::refresh_kvm_status(&self.app);
        // Broadcast full state asynchronously so rapid screen crossings never stall
        // waiting on `query_node_devices()` inside `run_controller_loop`.
        let mgr = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            mgr.broadcast_state().await;
        });
    }

    async fn refresh_active_session_link(self: &Arc<Self>, peer_id: &str, quality: KvmLinkQuality) {
        let updated = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if st.session.phase == KvmSessionPhase::Idle
                || st.session.peer_id.as_deref() != Some(peer_id)
                || !should_refresh_session_link(&st.session, quality.path, quality.rtt_ms)
            {
                None
            } else {
                st.session.transport = quality.path;
                st.session.latency_ms = quality.rtt_ms;
                Some(st.session.clone())
            }
        };
        if let Some(status) = updated {
            let _ = self.app.emit("kvm-session-changed", &status);
            self.broadcast_state().await;
        }
    }

    async fn broadcast_state(self: &Arc<Self>) -> KvmStateSnapshot {
        let snapshot = self.get_state_snapshot().await;
        let _ = self.app.emit("kvm-state-changed", &snapshot);
        snapshot
    }

    // ---- Controller Async Loop ----

    async fn run_controller_loop(
        self: Arc<Self>,
        mut sig_rx: mpsc::UnboundedReceiver<ControllerSignal>,
    ) {
        let mut active_link: Option<ActiveControllerLink> = None;
        let mut input_seq: u64 = 0;
        let mut lock_tick = tokio::time::interval(Duration::from_millis(500));
        lock_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        let mut was_local_locked =
            backend::is_screen_locked() || backend::should_disconnect_for_session_lock();
        {
            let mut cap = self.capture_state.lock().unwrap_or_else(|e| e.into_inner());
            cap.local_screen_locked = was_local_locked;
        }
        let mut last_secure_input = backend::detect_secure_input();
        let mut last_secure_input_check = Instant::now();

        loop {
            tokio::select! {
                maybe_signal = sig_rx.recv() => {
                    let Some(signal) = maybe_signal else {
                        break;
                    };
                    match signal {
                        ControllerSignal::ForwardInput(first_ev) => {
                            let Some(link) = active_link.as_ref() else {
                                continue;
                            };
                            let mut batch = Vec::with_capacity(16);
                            push_coalesced_input(&mut batch, first_ev);

                            // Drain any immediately queued events so high-frequency 120Hz+
                            // mouse moves coalesce into one crisp QUIC frame.
                            while batch.len() < KVM_MAX_INPUT_BATCH_LEN {
                                match sig_rx.try_recv() {
                                    Ok(ControllerSignal::ForwardInput(ev)) => {
                                        push_coalesced_input(&mut batch, ev);
                                    }
                                    Ok(other) => {
                                        // Flush current batch first, then process control signal.
                                        input_seq = input_seq.wrapping_add(1);
                                        let _ = link.outbound_tx.send(KvmControlMessage::InputBatch {
                                            seq: input_seq,
                                            events: std::mem::take(&mut batch),
                                        });
                                        self.handle_controller_control_signal(other, &mut active_link)
                                            .await;
                                        break;
                                    }
                                    Err(_) => break,
                                }
                            }

                            if !batch.is_empty() {
                                if let Some(link) = active_link.as_ref() {
                                    input_seq = input_seq.wrapping_add(1);
                                    let _ = link.outbound_tx.send(KvmControlMessage::InputBatch {
                                        seq: input_seq,
                                        events: batch,
                                    });
                                }
                            }
                        }
                        other => {
                            self.handle_controller_control_signal(other, &mut active_link)
                                .await;
                        }
                    }
                }
                _ = lock_tick.tick() => {
                    let locked =
                        backend::is_screen_locked() || backend::should_disconnect_for_session_lock();
                    if locked && !was_local_locked {
                        was_local_locked = true;
                        let (active_remote, local_center) = {
                            let mut cap = self.capture_state.lock().unwrap_or_else(|e| e.into_inner());
                            cap.local_screen_locked = true;
                            cap.held_local_keys.clear();
                            cap.edge_dwell = None;
                            cap.crossing_pending = None;
                            let center = (
                                cap.local_rect.width as f64 / 2.0,
                                cap.local_rect.height as f64 / 2.0,
                            );
                            (cap.active_remote.clone(), center)
                        };
                        if let Some(active) = active_remote {
                            tracing::info!(
                                peer = %active.remote_id,
                                "Controller screen locked; returning local cursor while keeping KVM link alive"
                            );
                            self.leave_remote_screen(
                                &mut active_link,
                                &active.remote_id,
                                active.edge_on_local,
                                local_center,
                                50.0,
                                false,
                            )
                            .await;
                        } else {
                            self.set_local_suppression(false, None);
                        }
                    } else if !locked && was_local_locked {
                        was_local_locked = false;
                        {
                            let mut cap = self.capture_state.lock().unwrap_or_else(|e| e.into_inner());
                            cap.local_screen_locked = false;
                            cap.held_local_keys.clear();
                            cap.edge_dwell = None;
                            cap.crossing_pending = None;
                            cap.reentry_cooldown_until = None;
                            cap.peer_reentry_cooldowns.clear();
                        }
                        self.set_local_suppression(false, None);
                        tracing::info!("Controller screen unlocked; refreshing display topology for seamless KVM recovery");
                        self.broadcast_state().await;
                    }

                    if last_secure_input_check.elapsed() >= Duration::from_millis(1500) {
                        last_secure_input_check = Instant::now();
                        let current_secure_input = backend::detect_secure_input();
                        if current_secure_input != last_secure_input {
                            last_secure_input = current_secure_input;
                            let mgr_broadcast = Arc::clone(&self);
                            tauri::async_runtime::spawn(async move {
                                mgr_broadcast.broadcast_state().await;
                            });
                        }
                    }
                }
            }
        }

        if let Some(link) = active_link.take() {
            let _ = link.outbound_tx.send(KvmControlMessage::ReleaseAllKeys);
            let _ = link.outbound_tx.send(KvmControlMessage::Disconnect {
                reason: "controller stopped".to_string(),
            });
            link.abort_all();
        }
        {
            let mut cap = self.capture_state.lock().unwrap_or_else(|e| e.into_inner());
            cap.local_screen_locked = false;
        }
        self.set_local_suppression(false, None);
    }

    async fn handle_controller_control_signal(
        self: &Arc<Self>,
        signal: ControllerSignal,
        active_link: &mut Option<ActiveControllerLink>,
    ) {
        match signal {
            ControllerSignal::CrossToRemote {
                remote_id,
                edge,
                entry_norm_x,
                entry_norm_y,
                anchor_percent,
            } => {
                self.enter_remote_screen(
                    active_link,
                    &remote_id,
                    Some(edge),
                    entry_norm_x,
                    entry_norm_y,
                    anchor_percent,
                )
                .await;
            }
            ControllerSignal::ManualSwitch { remote_id } => {
                let target_edge = {
                    let mut cap = self.capture_state.lock().unwrap_or_else(|e| e.into_inner());
                    cap.peer_reentry_cooldowns.remove(&remote_id);
                    cap.reentry_cooldown_until = None;
                    cap.remotes
                        .iter()
                        .find(|r| r.id == remote_id)
                        .map(|r| r.edge)
                };
                self.enter_remote_screen(active_link, &remote_id, target_edge, 0.5, 0.5, 50.0)
                    .await;
            }
            ControllerSignal::QuickSwitch => {
                let currently_active = {
                    let cap = self.capture_state.lock().unwrap_or_else(|e| e.into_inner());
                    cap.active_remote.clone()
                };
                if let Some(active) = currently_active {
                    let local_center = {
                        let cap = self.capture_state.lock().unwrap_or_else(|e| e.into_inner());
                        (
                            cap.local_rect.width as f64 / 2.0,
                            cap.local_rect.height as f64 / 2.0,
                        )
                    };
                    self.leave_remote_screen(
                        active_link,
                        &active.remote_id,
                        active.edge_on_local,
                        local_center,
                        50.0,
                        false,
                    )
                    .await;
                } else {
                    let first_target = {
                        let mut cap = self.capture_state.lock().unwrap_or_else(|e| e.into_inner());
                        cap.reentry_cooldown_until = None;
                        let target = cap
                            .remotes
                            .iter()
                            .find(|r| r.online && r.enabled)
                            .map(|r| (r.id.clone(), r.edge));
                        if let Some((ref id, _)) = target {
                            cap.peer_reentry_cooldowns.remove(id);
                        }
                        target
                    };
                    if let Some((remote_id, edge)) = first_target {
                        self.enter_remote_screen(
                            active_link,
                            &remote_id,
                            Some(edge),
                            0.5,
                            0.5,
                            50.0,
                        )
                        .await;
                    }
                }
            }
            ControllerSignal::ReturnToLocal {
                remote_id,
                edge,
                local_x,
                local_y,
                anchor_percent,
            } => {
                self.leave_remote_screen(
                    active_link,
                    &remote_id,
                    edge,
                    (local_x, local_y),
                    anchor_percent,
                    false,
                )
                .await;
            }
            ControllerSignal::PanicRelease | ControllerSignal::ManualRelease => {
                self.perform_controller_release(active_link).await;
            }
            ControllerSignal::RemoteDisconnected { remote_id } => {
                if active_link
                    .as_ref()
                    .is_some_and(|link| link.peer_id == remote_id)
                {
                    if let Some(link) = active_link.take() {
                        link.abort_all();
                    }
                }
            }
            ControllerSignal::RemoteMetricsUpdated { remote_id, metrics } => {
                if let Some(link) = active_link.as_mut() {
                    if link.peer_id == remote_id {
                        link.remote_metrics = metrics.sanitized();
                    }
                }
            }
            ControllerSignal::ReleaseAndAck(ack) => {
                self.perform_controller_release(active_link).await;
                let _ = ack.send(());
            }
            ControllerSignal::ForwardInput(_) => {}
        }
    }

    async fn perform_controller_release(
        self: &Arc<Self>,
        active_link: &mut Option<ActiveControllerLink>,
    ) {
        let active = {
            let mut cap = self.capture_state.lock().unwrap_or_else(|e| e.into_inner());
            cap.edge_dwell = None;
            cap.crossing_pending = None;
            cap.active_remote.take()
        };
        self.set_local_suppression(false, None);

        if let Some(link) = active_link.take() {
            let _ = link.outbound_tx.send(KvmControlMessage::ReleaseAllKeys);
            let _ = link.outbound_tx.send(KvmControlMessage::LeaveScreen {
                park_cursor: self.current_preferences().residual_cursor_mode
                    == KvmResidualCursorMode::Park,
                clipboard: None,
            });
            let _ = link.outbound_tx.send(KvmControlMessage::Disconnect {
                reason: "released by controller".to_string(),
            });
            tokio::time::sleep(Duration::from_millis(25)).await;
            link.abort_all();
        } else if let Some(act) = active {
            let _ = act;
        }
        self.set_session_status(KvmActiveSessionStatus::default())
            .await;
    }

    async fn enter_remote_screen(
        self: &Arc<Self>,
        active_link: &mut Option<ActiveControllerLink>,
        remote_id: &str,
        edge_hint: Option<KvmEdge>,
        entry_norm_x: f64,
        entry_norm_y: f64,
        anchor_percent: f64,
    ) {
        let prefs = self.current_preferences();
        let (local_locked, remote_snapshot) = {
            let cap = self.capture_state.lock().unwrap_or_else(|e| e.into_inner());
            (
                cap.local_screen_locked,
                cap.remotes.iter().find(|r| r.id == remote_id).cloned(),
            )
        };
        if local_locked
            || backend::is_screen_locked()
            || backend::should_disconnect_for_session_lock()
        {
            self.clear_crossing_pending();
            self.set_local_suppression(false, None);
            return;
        }
        let Some(remote_snap) = remote_snapshot else {
            self.clear_crossing_pending();
            return;
        };
        let edge = edge_hint.unwrap_or(remote_snap.edge);

        // Reuse existing warm connection to the same peer if still alive; otherwise connect.
        let need_connect = !matches!(
            active_link.as_ref(),
            Some(link) if link.peer_id == remote_id && link.connection.close_reason().is_none()
        );

        if need_connect {
            if let Some(old) = active_link.take() {
                let _ = old.outbound_tx.send(KvmControlMessage::Disconnect {
                    reason: "switching target screen".to_string(),
                });
                old.abort_all();
            }

            self.set_session_status(KvmActiveSessionStatus {
                phase: KvmSessionPhase::Connecting,
                peer_id: Some(remote_id.to_string()),
                peer_name: Some(remote_snap.name.clone()),
                peer_os: Some(remote_snap.os),
                transport: KvmTransportPath::Offline,
                latency_ms: None,
                entry_edge: Some(edge),
                detail: Some("connecting".to_string()),
            })
            .await;

            match self
                .establish_controller_connection(remote_id, &remote_snap, &prefs)
                .await
            {
                Ok(link) => {
                    *active_link = Some(link);
                }
                Err(err) => {
                    tracing::warn!(%err, remote_id, "failed to establish KVM controller session");
                    {
                        let mut cap = self.capture_state.lock().unwrap_or_else(|e| e.into_inner());
                        cap.crossing_pending = None;
                        cap.edge_dwell = None;
                        cap.peer_reentry_cooldowns.insert(
                            remote_id.to_string(),
                            Instant::now() + Duration::from_millis(CONNECT_ERROR_COOLDOWN_MS),
                        );
                    }
                    self.set_runtime_error(Some(err));
                    self.set_session_status(KvmActiveSessionStatus::default())
                        .await;
                    return;
                }
            }
        }

        let Some(link) = active_link.as_ref() else {
            self.clear_crossing_pending();
            return;
        };

        let entry_quality = inspect_connection_link(&link.connection);
        if should_disconnect_for_relay_policy(entry_quality.path, prefs.allow_relay) {
            if let Some(link) = active_link.take() {
                let _ = link.outbound_tx.send(KvmControlMessage::ReleaseAllKeys);
                let _ = link.outbound_tx.send(KvmControlMessage::Disconnect {
                    reason: "relay disabled by kvm policy".to_string(),
                });
                link.connection
                    .close(403u32.into(), b"relay disabled by kvm policy");
                link.abort_all();
            }
            self.clear_crossing_pending();
            self.set_runtime_error(Some(
                "LAN direct path unavailable (enable 'Allow Relay Connection' in KVM settings to permit relay)"
                    .to_string(),
            ));
            self.set_session_status(KvmActiveSessionStatus::default())
                .await;
            return;
        }

        // Capture outbound plain-text clipboard if enabled.
        let clipboard = if prefs.clipboard_sync {
            let mut guard = self
                .clipboard_guard
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            guard.capture_outbound(prefs.clipboard_max_bytes())
        } else {
            None
        };

        let _ = link.outbound_tx.send(KvmControlMessage::EnterScreen {
            entry_edge: edge.opposite(),
            entry_norm_x: entry_norm_x.clamp(0.0, 1.0),
            entry_norm_y: entry_norm_y.clamp(0.0, 1.0),
            clipboard,
        });

        // Compute anchor point on local screen center (safe against OS edge clamping)
        // and initialize virtual pointer on the remote screen at the exact crossing point.
        let (anchor, remote_rect) = {
            let cap = self.capture_state.lock().unwrap_or_else(|e| e.into_inner());
            let local_size = LogicalSize {
                width: cap.local_rect.width,
                height: cap.local_rect.height,
            };
            let rect = layout::compute_remote_rect(
                local_size,
                &link.peer_id,
                link.remote_metrics,
                edge,
                if layout::is_vertical_edge(edge) {
                    remote_snap.remote_rect.y
                } else {
                    remote_snap.remote_rect.x
                },
            );
            let anchor = (
                (cap.local_rect.width as f64 / 2.0).max(16.0),
                (cap.local_rect.height as f64 / 2.0).max(16.0),
            );
            (anchor, rect)
        };

        let remote_rect = {
            let cap = self.capture_state.lock().unwrap_or_else(|e| e.into_inner());
            cap.remotes
                .iter()
                .find(|r| r.id == remote_id)
                .map(|r| r.remote_rect.clone())
                .unwrap_or(remote_rect)
        };

        let virtual_x = remote_rect.x as f64
            + entry_norm_x.clamp(0.0, 1.0) * (remote_rect.width as f64 - 1.0).max(1.0);
        let virtual_y = remote_rect.y as f64
            + entry_norm_y.clamp(0.0, 1.0) * (remote_rect.height as f64 - 1.0).max(1.0);

        // Publish active_remote BEFORE enabling local suppression so the hook
        // thread can never observe `suppressed == true` with `active_remote == None`.
        {
            let mut cap = self.capture_state.lock().unwrap_or_else(|e| e.into_inner());
            cap.edge_dwell = None;
            cap.crossing_pending = None;
            cap.reentry_cooldown_until = None;
            cap.active_remote = Some(ActiveRemoteTrack {
                remote_id: link.peer_id.clone(),
                remote_os: link.peer_os,
                edge_on_local: edge,
                remote_rect,
                virtual_x,
                virtual_y,
            });
        }

        self.set_local_suppression(true, Some(anchor));

        if prefs.edge_feedback_mode == KvmEdgeFeedbackMode::Glow {
            edge_glow::trigger_edge_glow(
                &self.app,
                edge,
                anchor_percent,
                link.peer_name.clone(),
                "enter-remote",
            );
        }

        let quality = inspect_connection_link(&link.connection);
        self.set_runtime_error(None);
        self.set_session_status(KvmActiveSessionStatus {
            phase: KvmSessionPhase::Controlling,
            peer_id: Some(link.peer_id.clone()),
            peer_name: Some(link.peer_name.clone()),
            peer_os: Some(link.peer_os),
            transport: quality.path,
            latency_ms: quality.rtt_ms,
            entry_edge: Some(edge),
            detail: None,
        })
        .await;
    }

    async fn leave_remote_screen(
        self: &Arc<Self>,
        active_link: &mut Option<ActiveControllerLink>,
        remote_id: &str,
        edge: KvmEdge,
        local_return: (f64, f64),
        anchor_percent: f64,
        disconnect: bool,
    ) {
        let prefs = self.current_preferences();
        {
            let mut cap = self.capture_state.lock().unwrap_or_else(|e| e.into_inner());
            cap.active_remote = None;
            cap.edge_dwell = None;
            cap.crossing_pending = None;
            cap.reentry_cooldown_until =
                Some(Instant::now() + Duration::from_millis(EDGE_REENTRY_COOLDOWN_MS));
        }
        self.set_local_suppression(false, Some(local_return));

        let peer_name = active_link
            .as_ref()
            .filter(|l| l.peer_id == remote_id)
            .map(|l| l.peer_name.clone())
            .unwrap_or_default();

        if let Some(link) = active_link.as_ref() {
            let _ = link.outbound_tx.send(KvmControlMessage::ReleaseAllKeys);
            let _ = link.outbound_tx.send(KvmControlMessage::LeaveScreen {
                park_cursor: prefs.residual_cursor_mode == KvmResidualCursorMode::Park,
                clipboard: None,
            });
        }

        if disconnect {
            if let Some(link) = active_link.take() {
                let _ = link.outbound_tx.send(KvmControlMessage::Disconnect {
                    reason: "session disconnected".to_string(),
                });
                link.abort_all();
            }
        }

        if prefs.edge_feedback_mode == KvmEdgeFeedbackMode::Glow && !peer_name.is_empty() {
            edge_glow::trigger_edge_glow(
                &self.app,
                edge,
                anchor_percent,
                peer_name,
                "return-local",
            );
        }

        self.set_session_status(KvmActiveSessionStatus::default())
            .await;
    }

    async fn establish_controller_connection(
        self: &Arc<Self>,
        remote_id: &str,
        remote_snap: &RemoteCanvasSnapshot,
        prefs: &KvmPreferences,
    ) -> Result<ActiveControllerLink, String> {
        let node = self
            .node
            .lock()
            .await
            .clone()
            .ok_or_else(|| "Device network node is not ready yet".to_string())?;

        let conn = node
            .connect_kvm(remote_id)
            .await
            .map_err(|e| format!("Failed to connect KVM channel: {e}"))?;

        let link_quality = inspect_connection_link(&conn);
        if link_quality.path == KvmTransportPath::Relay && !prefs.allow_relay {
            conn.close(403u32.into(), b"relay disabled by kvm policy");
            return Err(
                "LAN direct path unavailable (enable 'Allow Relay Connection' in KVM settings to permit relay)"
                    .to_string(),
            );
        }

        let (mut send, mut recv) = conn
            .open_bi()
            .await
            .map_err(|e| format!("Failed to open KVM control stream: {e}"))?;

        let local_info = node.device_info();
        let local_metrics = backend::primary_screen_metrics();
        let local_os = current_kvm_os().unwrap_or(KvmOs::Macos);

        write_kvm_message(
            &mut send,
            &KvmControlMessage::Hello {
                version: KVM_PROTOCOL_VERSION,
                device_name: local_info.display_name,
                os: local_os,
                screen: local_metrics,
                allow_relay: prefs.allow_relay,
            },
        )
        .await
        .map_err(|e| format!("Failed to send KVM Hello: {e}"))?;

        // Allow up to 48s so the Controlled device has time to confirm first-time authorization dialog.
        let ack = tokio::time::timeout(
            Duration::from_secs(CONTROLLED_AUTH_TIMEOUT_SECS + 5),
            read_kvm_message(&mut recv),
        )
        .await
        .map_err(|_| "Timed out waiting for Controlled device authorization".to_string())?
        .map_err(|e| format!("Failed reading KVM HelloAck: {e}"))?;

        let (peer_name, peer_os, peer_screen) = match ack {
            KvmControlMessage::HelloAck {
                accepted: true,
                device_name,
                os,
                screen,
                ..
            } => (device_name, os, screen.sanitized()),
            KvmControlMessage::HelloAck {
                accepted: false,
                reason,
                ..
            } => {
                conn.close(0u32.into(), b"hello rejected");
                return Err(
                    reason.unwrap_or_else(|| "Controlled device declined KVM request".to_string())
                );
            }
            _ => {
                conn.close(0u32.into(), b"unexpected handshake response");
                return Err("Unexpected handshake message from KVM peer".to_string());
            }
        };

        // Persist the remote's real reported screen metrics and authorized flag!
        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let entry = st
                .config
                .remote_layouts
                .entry(remote_id.to_string())
                .or_insert_with(|| KvmRemoteLayoutEntry {
                    edge: remote_snap.edge,
                    offset: 0,
                    enabled: true,
                    screen: peer_screen,
                    authorized: true,
                });
            entry.screen = peer_screen;
            entry.authorized = true;
            let _ = self.store.save(&st.config);
        }
        self.refresh_canvas_snapshot().await;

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
        let peer_id_for_reader = remote_id.to_string();
        let peer_name_for_reader = peer_name.clone();
        let reader_conn = conn.clone();
        let reader_task = tauri::async_runtime::spawn(async move {
            loop {
                match read_kvm_message(&mut recv).await {
                    Ok(KvmControlMessage::ClipboardSync { clipboard }) => {
                        let prefs = mgr_reader.current_preferences();
                        if prefs.clipboard_sync {
                            let mut guard = mgr_reader
                                .clipboard_guard
                                .lock()
                                .unwrap_or_else(|e| e.into_inner());
                            let _ = guard.apply_inbound(&clipboard, prefs.clipboard_max_bytes());
                        }
                    }
                    Ok(KvmControlMessage::ScreenMetricsUpdate { screen }) => {
                        let sanitized = screen.sanitized();
                        let (layout_edge_offset, signal_tx) = {
                            let mut st = mgr_reader.state.lock().unwrap_or_else(|e| e.into_inner());
                            let edge_offset = if let Some(entry) =
                                st.config.remote_layouts.get_mut(&peer_id_for_reader)
                            {
                                entry.screen = sanitized;
                                Some((entry.edge, entry.offset))
                            } else {
                                None
                            };
                            if edge_offset.is_some() {
                                let _ = mgr_reader.store.save(&st.config);
                            }
                            (edge_offset, st.controller_signal_tx.clone())
                        };
                        if let Some(tx) = signal_tx {
                            let _ = tx.send(ControllerSignal::RemoteMetricsUpdated {
                                remote_id: peer_id_for_reader.clone(),
                                metrics: sanitized,
                            });
                        }
                        {
                            let mut cap = mgr_reader
                                .capture_state
                                .lock()
                                .unwrap_or_else(|e| e.into_inner());
                            let local_size = LogicalSize {
                                width: cap.local_rect.width,
                                height: cap.local_rect.height,
                            };
                            let updated_rect = if let Some(remote) =
                                cap.remotes.iter_mut().find(|r| r.id == peer_id_for_reader)
                            {
                                let (edge, offset) = layout_edge_offset.unwrap_or_else(|| {
                                    let off = if layout::is_vertical_edge(remote.edge) {
                                        remote.remote_rect.y
                                    } else {
                                        remote.remote_rect.x
                                    };
                                    (remote.edge, off)
                                });
                                let new_rect = layout::compute_remote_rect(
                                    local_size, &remote.id, sanitized, edge, offset,
                                );
                                remote.edge = edge;
                                remote.remote_rect = new_rect.clone();
                                Some((edge, new_rect))
                            } else {
                                None
                            };
                            if let Some((edge, new_rect)) = updated_rect {
                                if let Some(active) = cap.active_remote.as_mut() {
                                    if active.remote_id == peer_id_for_reader {
                                        active.edge_on_local = edge;
                                        remap_active_remote_for_rect(active, new_rect);
                                    }
                                }
                            }
                        }
                        let mgr_broadcast = Arc::clone(&mgr_reader);
                        tauri::async_runtime::spawn(async move {
                            mgr_broadcast.broadcast_state().await;
                        });
                    }
                    Ok(KvmControlMessage::Pong { .. }) => {}
                    Ok(KvmControlMessage::Disconnect { reason }) => {
                        mgr_reader
                            .handle_remote_peer_disconnected(
                                &peer_id_for_reader,
                                &peer_name_for_reader,
                                Some(reason),
                            )
                            .await;
                        break;
                    }
                    Err(_) => {
                        let close_reason = reader_conn.close_reason().map(|r| r.to_string());
                        mgr_reader
                            .handle_remote_peer_disconnected(
                                &peer_id_for_reader,
                                &peer_name_for_reader,
                                close_reason,
                            )
                            .await;
                        break;
                    }
                    Ok(_) => {}
                }
            }
        });

        let keepalive_tx = outbound_tx.clone();
        let keepalive_conn = conn.clone();
        let mgr_keepalive = Arc::clone(self);
        let peer_id_for_keepalive = remote_id.to_string();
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
                let prefs = mgr_keepalive.current_preferences();
                if should_disconnect_for_relay_policy(quality.path, prefs.allow_relay) {
                    let _ = keepalive_tx.send(KvmControlMessage::ReleaseAllKeys);
                    let _ = keepalive_tx.send(KvmControlMessage::Disconnect {
                        reason: "relay disabled by kvm policy".to_string(),
                    });
                    tokio::select! {
                        _ = keepalive_conn.closed() => {}
                        _ = tokio::time::sleep(Duration::from_millis(80)) => {}
                    }
                    if keepalive_conn.close_reason().is_none() {
                        keepalive_conn.close(403u32.into(), b"relay disabled by kvm policy");
                    }
                    let (was_controlling, safe_center) = {
                        let mut cap = mgr_keepalive
                            .capture_state
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        let center = (
                            (cap.local_rect.width as f64 / 2.0).max(16.0),
                            (cap.local_rect.height as f64 / 2.0).max(16.0),
                        );
                        cap.peer_reentry_cooldowns.insert(
                            peer_id_for_keepalive.clone(),
                            Instant::now() + Duration::from_millis(REMOTE_DROP_COOLDOWN_MS),
                        );
                        if cap
                            .active_remote
                            .as_ref()
                            .is_some_and(|a| a.remote_id == peer_id_for_keepalive)
                        {
                            cap.active_remote = None;
                            cap.edge_dwell = None;
                            cap.crossing_pending = None;
                            (true, center)
                        } else {
                            (false, center)
                        }
                    };
                    if was_controlling {
                        mgr_keepalive.set_local_suppression(false, Some(safe_center));
                        mgr_keepalive.set_runtime_error(Some(
                            "LAN direct path lost (connection fell back to Relay while 'Allow Relay Connection' is disabled)"
                                .to_string(),
                        ));
                        mgr_keepalive
                            .set_session_status(KvmActiveSessionStatus::default())
                            .await;
                    }
                    mgr_keepalive.notify_remote_disconnected(&peer_id_for_keepalive);
                    break;
                }
                mgr_keepalive
                    .refresh_active_session_link(&peer_id_for_keepalive, quality)
                    .await;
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

        Ok(ActiveControllerLink {
            peer_id: remote_id.to_string(),
            peer_name: if peer_name.is_empty() {
                remote_snap.name.clone()
            } else {
                peer_name
            },
            peer_os,
            remote_metrics: peer_screen,
            connection: conn,
            outbound_tx,
            reader_task,
            writer_task,
            keepalive_task,
        })
    }

    fn notify_remote_disconnected(&self, peer_id: &str) {
        let tx = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.controller_signal_tx.clone()
        };
        if let Some(tx) = tx {
            let _ = tx.send(ControllerSignal::RemoteDisconnected {
                remote_id: peer_id.to_string(),
            });
        }
    }

    async fn handle_remote_peer_disconnected(
        self: &Arc<Self>,
        peer_id: &str,
        peer_name: &str,
        reason: Option<String>,
    ) {
        let is_host_manual = reason
            .as_deref()
            .is_some_and(|r| r.contains(KVM_DISCONNECT_REASON_HOST_MANUAL));
        let is_screen_locked = reason
            .as_deref()
            .is_some_and(|r| r.contains(KVM_DISCONNECT_REASON_SCREEN_LOCKED));
        let cooldown_ms = if is_host_manual {
            HOST_MANUAL_DISCONNECT_COOLDOWN_MS
        } else if is_screen_locked {
            SCREEN_LOCKED_COOLDOWN_MS
        } else {
            REMOTE_DROP_COOLDOWN_MS
        };

        let (was_controlling_this_peer, safe_center) = {
            let mut cap = self.capture_state.lock().unwrap_or_else(|e| e.into_inner());
            let center = (
                (cap.local_rect.width as f64 / 2.0).max(16.0),
                (cap.local_rect.height as f64 / 2.0).max(16.0),
            );
            cap.peer_reentry_cooldowns.insert(
                peer_id.to_string(),
                Instant::now() + Duration::from_millis(cooldown_ms),
            );
            if cap
                .active_remote
                .as_ref()
                .is_some_and(|a| a.remote_id == peer_id)
            {
                cap.active_remote = None;
                cap.edge_dwell = None;
                cap.crossing_pending = None;
                (true, center)
            } else {
                (false, center)
            }
        };

        let label = if peer_name.trim().is_empty() {
            "Controlled device"
        } else {
            peer_name
        };
        let disconnect_notice = if is_host_manual {
            Some(format!(
                "{label} disconnected the KVM session and paused Controlled mode"
            ))
        } else if is_screen_locked {
            Some(format!("{label} locked its screen; KVM session paused"))
        } else {
            None
        };

        if was_controlling_this_peer {
            // Move local cursor to screen center so it never sits on the edge
            // and immediately bounces back into the disconnected peer.
            self.set_local_suppression(false, Some(safe_center));
            if let Some(notice) = disconnect_notice {
                self.set_runtime_error(Some(notice));
            }
            self.set_session_status(KvmActiveSessionStatus::default())
                .await;
        } else if let Some(notice) = disconnect_notice {
            self.set_runtime_error(Some(notice));
            let mgr = Arc::clone(self);
            tauri::async_runtime::spawn(async move {
                mgr.broadcast_state().await;
            });
        }

        self.notify_remote_disconnected(peer_id);
    }

    // ---- Controlled (被控端) Inbound Handler ----

    async fn run_inbound_listener(
        self: Arc<Self>,
        mut rx: mpsc::UnboundedReceiver<KvmIncomingConnection>,
    ) {
        while let Some(incoming) = rx.recv().await {
            let mgr = Arc::clone(&self);
            tauri::async_runtime::spawn(async move {
                mgr.handle_inbound_connection(incoming).await;
            });
        }
    }

    async fn handle_inbound_connection(self: Arc<Self>, incoming: KvmIncomingConnection) {
        let local_os = current_kvm_os().unwrap_or(KvmOs::Macos);
        let local_metrics = backend::primary_screen_metrics();
        let local_name = self
            .node
            .lock()
            .await
            .as_ref()
            .map(|n| n.device_info().display_name)
            .unwrap_or_else(|| "This Device".to_string());

        let Some((mut send, mut recv)) =
            tokio::time::timeout(Duration::from_secs(5), incoming.connection.accept_bi())
                .await
                .ok()
                .and_then(|res| res.ok())
        else {
            return;
        };

        let hello =
            match tokio::time::timeout(Duration::from_secs(5), read_kvm_message(&mut recv)).await {
                Ok(Ok(KvmControlMessage::Hello {
                    version,
                    device_name,
                    os,
                    ..
                })) => (version, device_name, os),
                _ => {
                    incoming
                        .connection
                        .close(400u32.into(), b"invalid kvm hello");
                    return;
                }
            };

        let (version, controller_name, controller_os) = hello;
        let prefs = self.current_preferences();

        let reject = |reason: &str| KvmControlMessage::HelloAck {
            version: KVM_PROTOCOL_VERSION,
            accepted: false,
            device_name: local_name.clone(),
            os: local_os,
            screen: local_metrics,
            reason: Some(reason.to_string()),
        };

        if version != KVM_PROTOCOL_VERSION {
            send_final_message_and_close(
                &mut send,
                &incoming.connection,
                &reject("protocol_version_mismatch"),
                400,
                b"version mismatch",
            )
            .await;
            return;
        }

        if let Err(reason) = should_admit_inbound_controller(&prefs, controller_os) {
            send_final_message_and_close(
                &mut send,
                &incoming.connection,
                &reject(reason),
                451,
                b"kvm inbound policy rejected",
            )
            .await;
            return;
        }

        let local_perms = backend::check_permissions();
        if let Err(reason) = should_admit_inbound_permissions(&local_perms) {
            self.set_runtime_error(Some(reason.to_string()));
            self.broadcast_state().await;
            send_final_message_and_close(
                &mut send,
                &incoming.connection,
                &reject(reason),
                403,
                b"kvm accessibility permission required",
            )
            .await;
            return;
        }

        let incoming_link = inspect_connection_link(&incoming.connection);
        if incoming_link.path == KvmTransportPath::Relay && !prefs.allow_relay {
            send_final_message_and_close(
                &mut send,
                &incoming.connection,
                &reject("Controlled device only accepts LAN direct KVM connections"),
                403,
                b"relay disabled",
            )
            .await;
            return;
        }

        // First-time authorization ritual vs remembered permanent trust.
        let already_trusted = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            trust::is_trusted_controller(&st.config, &incoming.peer_endpoint_id)
        };

        let display_name = if controller_name.trim().is_empty() {
            incoming.peer_display_name.clone()
        } else {
            controller_name
        };
        let fingerprint = if incoming.fingerprint.is_empty() {
            short_fingerprint_from_endpoint_id(&incoming.peer_endpoint_id)
        } else {
            incoming.fingerprint.clone()
        };

        if already_trusted {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            trust::touch_trusted_controller(
                &mut st.config,
                &incoming.peer_endpoint_id,
                now_epoch_ms(),
            );
            let _ = self.store.save(&st.config);
        } else {
            let (resp_tx, resp_rx) = oneshot::channel::<AuthDecision>();
            let req_dto = KvmPendingAuthRequestDto {
                id: incoming.peer_endpoint_id.clone(),
                name: display_name.clone(),
                os: controller_os,
                fingerprint: fingerprint.clone(),
                transport: incoming_link.path,
                latency_ms: incoming_link.rtt_ms.unwrap_or(1.0),
            };

            {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(prev) = st.pending_auth.replace(PendingAuthEntry {
                    request: req_dto.clone(),
                    responder: resp_tx,
                }) {
                    let _ = prev.responder.send(AuthDecision {
                        allow: false,
                        remember: false,
                    });
                }
            }

            let _ = self.app.emit("kvm-auth-request", &req_dto);
            self.broadcast_state().await;

            let decision = match tokio::time::timeout(
                Duration::from_secs(CONTROLLED_AUTH_TIMEOUT_SECS),
                resp_rx,
            )
            .await
            {
                Ok(Ok(d)) => d,
                _ => {
                    // Clean up timed-out pending auth
                    let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    if st
                        .pending_auth
                        .as_ref()
                        .is_some_and(|p| p.request.id == incoming.peer_endpoint_id)
                    {
                        st.pending_auth = None;
                    }
                    AuthDecision {
                        allow: false,
                        remember: false,
                    }
                }
            };

            self.broadcast_state().await;

            if !decision.allow {
                send_final_message_and_close(
                    &mut send,
                    &incoming.connection,
                    &reject("Controlled user declined the KVM authorization request"),
                    403,
                    b"auth declined",
                )
                .await;
                return;
            }

            if decision.remember {
                {
                    let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    trust::upsert_trusted_controller(
                        &mut st.config,
                        &incoming.peer_endpoint_id,
                        &display_name,
                        controller_os,
                        &fingerprint,
                        now_epoch_ms(),
                    );
                    let _ = self.store.save(&st.config);
                }
                self.broadcast_state().await;
            }
        }

        // If a mobile controller connects while this desktop is actively controlling
        // another computer, cleanly release remote control before admitting Android.
        if controller_os == KvmOs::Android {
            let sig_tx = {
                let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                st.controller_signal_tx.clone()
            };
            if let Some(tx) = sig_tx {
                let (ack_tx, ack_rx) = oneshot::channel();
                if tx.send(ControllerSignal::ReleaseAndAck(ack_tx)).is_ok() {
                    let _ = tokio::time::timeout(Duration::from_millis(1000), ack_rx).await;
                }
            }
        }

        // Accept handshake!
        if write_kvm_message(
            &mut send,
            &KvmControlMessage::HelloAck {
                version: KVM_PROTOCOL_VERSION,
                accepted: true,
                device_name: local_name,
                os: local_os,
                screen: local_metrics,
                reason: None,
            },
        )
        .await
        .is_err()
        {
            return;
        }

        let is_mobile_controller = controller_os == KvmOs::Android;

        // Register this active controlled session (replacing any previous one).
        let session_id = NEXT_CONTROLLED_SESSION_ID.fetch_add(1, Ordering::Relaxed);
        let (cancel_tx, mut cancel_rx) = oneshot::channel::<String>();
        let replaced_session = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.active_controlled.replace(ControlledSessionHandle {
                session_id,
                peer_id: incoming.peer_endpoint_id.clone(),
                peer_os: controller_os,
                cancel_tx: Some(cancel_tx),
                connection: incoming.connection.clone(),
            })
        };
        if let Some(prev) = replaced_session {
            cancel_controlled_handle_gracefully(
                prev,
                0,
                "replaced by newer kvm session".to_string(),
            );
        }

        let mut held = HeldInputState::default();
        let mut last_reported_metrics = local_metrics;
        backend::sync_cursor_from_os(last_reported_metrics, &mut held);
        let mut screen_active = false;
        let mut last_activity = Instant::now();
        let mut last_entry_edge = KvmEdge::Left;
        let mut last_secure_input = backend::detect_secure_input();
        let mut last_secure_input_check = Instant::now();
        let mut watchdog = tokio::time::interval(Duration::from_millis(250));
        watchdog.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                cancel_res = &mut cancel_rx => {
                    let reason = cancel_res
                        .unwrap_or_else(|_| KVM_DISCONNECT_REASON_HOST_MANUAL.to_string());
                    let live_metrics = backend::primary_screen_metrics();
                    backend::release_all_held(live_metrics, &mut held);
                    send_final_message_and_close(
                        &mut send,
                        &incoming.connection,
                        &KvmControlMessage::Disconnect {
                            reason: reason.clone(),
                        },
                        0,
                        reason.as_bytes(),
                    )
                    .await;
                    break;
                }
                _ = watchdog.tick() => {
                    if backend::should_disconnect_for_session_lock() {
                        tracing::info!(
                            peer = %incoming.peer_endpoint_id,
                            "Controlled session moved off console or entered secure desktop; releasing held keys and pausing KVM session"
                        );
                        backend::release_all_held(last_reported_metrics, &mut held);
                        send_final_message_and_close(
                            &mut send,
                            &incoming.connection,
                            &KvmControlMessage::Disconnect {
                                reason: KVM_DISCONNECT_REASON_SCREEN_LOCKED.to_string(),
                            },
                            0,
                            KVM_DISCONNECT_REASON_SCREEN_LOCKED.as_bytes(),
                        )
                        .await;
                        break;
                    }
                    if last_secure_input_check.elapsed() >= Duration::from_millis(1500) {
                        last_secure_input_check = Instant::now();
                        let current_secure_input = backend::detect_secure_input();
                        if current_secure_input != last_secure_input {
                            last_secure_input = current_secure_input;
                            let mgr_broadcast = Arc::clone(&self);
                            tauri::async_runtime::spawn(async move {
                                mgr_broadcast.broadcast_state().await;
                            });
                        }
                    }
                    let live_metrics = backend::primary_screen_metrics();
                    if screen_metrics_changed(last_reported_metrics, live_metrics) {
                        remap_held_pointer_for_metrics(&mut held, last_reported_metrics, live_metrics);
                        last_reported_metrics = live_metrics;
                        if write_kvm_message(
                            &mut send,
                            &KvmControlMessage::ScreenMetricsUpdate {
                                screen: live_metrics,
                            },
                        )
                        .await
                        .is_err()
                        {
                            break;
                        }
                        let mgr_broadcast = Arc::clone(&self);
                        tauri::async_runtime::spawn(async move {
                            mgr_broadcast.broadcast_state().await;
                        });
                    }
                    let quality = inspect_connection_link(&incoming.connection);
                    let current_prefs = self.current_preferences();
                    if should_disconnect_for_relay_policy(quality.path, current_prefs.allow_relay) {
                        backend::release_all_held(last_reported_metrics, &mut held);
                        send_final_message_and_close(
                            &mut send,
                            &incoming.connection,
                            &KvmControlMessage::Disconnect {
                                reason: "relay disabled by kvm policy".to_string(),
                            },
                            403,
                            b"relay disabled by kvm policy",
                        )
                        .await;
                        if screen_active {
                            self.set_runtime_error(Some(
                                "Controlled device only accepts LAN direct KVM connections (session closed after falling back to Relay)"
                                    .to_string(),
                            ));
                        }
                        break;
                    }
                    if screen_active {
                        self.refresh_active_session_link(&incoming.peer_endpoint_id, quality)
                            .await;
                    }
                    if screen_active
                        && last_activity.elapsed() > Duration::from_millis(KVM_WATCHDOG_TIMEOUT_MS)
                    {
                        tracing::warn!(
                            peer = %incoming.peer_endpoint_id,
                            "KVM watchdog timeout reached; releasing all held keys and buttons"
                        );
                        backend::release_all_held(last_reported_metrics, &mut held);
                        screen_active = false;
                        if self.is_active_controlled_session(session_id) {
                            self.set_session_status(KvmActiveSessionStatus::default())
                                .await;
                        }
                    }
                }
                msg = read_kvm_message(&mut recv) => {
                    match msg {
                        Ok(KvmControlMessage::Ping { seq, sent_at_ms }) => {
                            last_activity = Instant::now();
                            if write_kvm_message(
                                &mut send,
                                &KvmControlMessage::Pong {
                                    seq,
                                    echo_sent_at_ms: sent_at_ms,
                                },
                            )
                            .await
                            .is_err()
                            {
                                break;
                            }
                        }
                        Ok(KvmControlMessage::EnterScreen {
                            entry_edge,
                            entry_norm_x,
                            entry_norm_y,
                            clipboard,
                        }) => {
                            let current_prefs = self.current_preferences();
                            let quality = inspect_connection_link(&incoming.connection);
                            if should_disconnect_for_relay_policy(
                                quality.path,
                                current_prefs.allow_relay,
                            ) {
                                backend::release_all_held(last_reported_metrics, &mut held);
                                send_final_message_and_close(
                                    &mut send,
                                    &incoming.connection,
                                    &KvmControlMessage::Disconnect {
                                        reason: "relay disabled by kvm policy".to_string(),
                                    },
                                    403,
                                    b"relay disabled by kvm policy",
                                )
                                .await;
                                self.set_runtime_error(Some(
                                    "Controlled device only accepts LAN direct KVM connections"
                                        .to_string(),
                                ));
                                break;
                            }
                            if backend::should_disconnect_for_session_lock() {
                                backend::release_all_held(last_reported_metrics, &mut held);
                                send_final_message_and_close(
                                    &mut send,
                                    &incoming.connection,
                                    &KvmControlMessage::Disconnect {
                                        reason: KVM_DISCONNECT_REASON_SCREEN_LOCKED.to_string(),
                                    },
                                    0,
                                    KVM_DISCONNECT_REASON_SCREEN_LOCKED.as_bytes(),
                                )
                                .await;
                                break;
                            }
                            backend::wake_display(true);
                            last_activity = Instant::now();
                            screen_active = true;
                            last_entry_edge = entry_edge;
                            let live_metrics = backend::primary_screen_metrics();
                            if screen_metrics_changed(last_reported_metrics, live_metrics) {
                                remap_held_pointer_for_metrics(
                                    &mut held,
                                    last_reported_metrics,
                                    live_metrics,
                                );
                                last_reported_metrics = live_metrics;
                                if write_kvm_message(
                                    &mut send,
                                    &KvmControlMessage::ScreenMetricsUpdate {
                                        screen: live_metrics,
                                    },
                                )
                                .await
                                .is_err()
                                {
                                    break;
                                }
                                let mgr_broadcast = Arc::clone(&self);
                                tauri::async_runtime::spawn(async move {
                                    mgr_broadcast.broadcast_state().await;
                                });
                            }

                            if current_prefs.clipboard_sync {
                                if let Some(payload) = clipboard {
                                    let mut guard = self
                                        .clipboard_guard
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner());
                                    let _ = guard.apply_inbound(&payload, current_prefs.clipboard_max_bytes());
                                }
                            }

                            if is_mobile_controller {
                                backend::sync_cursor_from_os(live_metrics, &mut held);
                            } else {
                                backend::inject_event(
                                    &KvmInputEvent::PointerMoveAbs {
                                        norm_x: entry_norm_x,
                                        norm_y: entry_norm_y,
                                    },
                                    live_metrics,
                                    &mut held,
                                );

                                if current_prefs.edge_feedback_mode == KvmEdgeFeedbackMode::Glow {
                                    let anchor_pct = if layout::is_vertical_edge(entry_edge) {
                                        entry_norm_y * 100.0
                                    } else {
                                        entry_norm_x * 100.0
                                    };
                                    edge_glow::trigger_edge_glow(
                                        &self.app,
                                        entry_edge,
                                        anchor_pct,
                                        display_name.clone(),
                                        "enter-remote",
                                    );
                                }
                            }

                            self.set_session_status(KvmActiveSessionStatus {
                                phase: KvmSessionPhase::Controlled,
                                peer_id: Some(incoming.peer_endpoint_id.clone()),
                                peer_name: Some(display_name.clone()),
                                peer_os: Some(controller_os),
                                transport: quality.path,
                                latency_ms: quality.rtt_ms,
                                entry_edge: Some(entry_edge),
                                detail: None,
                            })
                            .await;
                        }
                        Ok(KvmControlMessage::InputBatch { events, .. }) => {
                            backend::wake_display(false);
                            last_activity = Instant::now();
                            let live_metrics = backend::primary_screen_metrics();
                            if screen_metrics_changed(last_reported_metrics, live_metrics) {
                                remap_held_pointer_for_metrics(
                                    &mut held,
                                    last_reported_metrics,
                                    live_metrics,
                                );
                                last_reported_metrics = live_metrics;
                                if write_kvm_message(
                                    &mut send,
                                    &KvmControlMessage::ScreenMetricsUpdate {
                                        screen: live_metrics,
                                    },
                                )
                                .await
                                .is_err()
                                {
                                    break;
                                }
                                let mgr_broadcast = Arc::clone(&self);
                                tauri::async_runtime::spawn(async move {
                                    mgr_broadcast.broadcast_state().await;
                                });
                            }
                            for ev in &events {
                                backend::inject_event(ev, live_metrics, &mut held);
                            }
                        }
                        Ok(KvmControlMessage::LeaveScreen {
                            park_cursor,
                            clipboard,
                        }) => {
                            last_activity = Instant::now();
                            screen_active = false;
                            let current_prefs = self.current_preferences();
                            let live_metrics = backend::primary_screen_metrics();

                            backend::release_all_held(live_metrics, &mut held);

                            if current_prefs.clipboard_sync {
                                if let Some(payload) = clipboard {
                                    let mut guard = self
                                        .clipboard_guard
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner());
                                    let _ = guard.apply_inbound(&payload, current_prefs.clipboard_max_bytes());
                                }
                                let outbound = {
                                    let mut guard = self
                                        .clipboard_guard
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner());
                                    guard.capture_outbound(current_prefs.clipboard_max_bytes())
                                };
                                if let Some(clip) = outbound {
                                    let _ = write_kvm_message(
                                        &mut send,
                                        &KvmControlMessage::ClipboardSync { clipboard: clip },
                                    )
                                    .await;
                                }
                            }

                            if !is_mobile_controller && park_cursor {
                                backend::park_cursor_bottom_right(live_metrics, &mut held);
                            }

                            if !is_mobile_controller
                                && current_prefs.edge_feedback_mode == KvmEdgeFeedbackMode::Glow
                            {
                                edge_glow::trigger_edge_glow(
                                    &self.app,
                                    last_entry_edge,
                                    50.0,
                                    display_name.clone(),
                                    "return-local",
                                );
                            }

                            if self.is_active_controlled_session(session_id) {
                                self.set_session_status(KvmActiveSessionStatus::default())
                                    .await;
                            }
                        }
                        Ok(KvmControlMessage::ClipboardSync { clipboard }) => {
                            last_activity = Instant::now();
                            let current_prefs = self.current_preferences();
                            if current_prefs.clipboard_sync {
                                let mut guard = self
                                    .clipboard_guard
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner());
                                let _ = guard.apply_inbound(&clipboard, current_prefs.clipboard_max_bytes());
                            }
                        }
                        Ok(KvmControlMessage::RequestClipboard) => {
                            last_activity = Instant::now();
                            let current_prefs = self.current_preferences();
                            if current_prefs.clipboard_sync {
                                let outbound = {
                                    let mut guard = self
                                        .clipboard_guard
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner());
                                    guard.capture_on_demand(
                                        current_prefs.clipboard_max_bytes(),
                                        !is_mobile_controller,
                                    )
                                };
                                if let Some(clip) = outbound {
                                    if write_kvm_message(
                                        &mut send,
                                        &KvmControlMessage::ClipboardSync { clipboard: clip },
                                    )
                                    .await
                                    .is_err()
                                    {
                                        break;
                                    }
                                }
                            }
                        }
                        Ok(KvmControlMessage::ReleaseAllKeys) => {
                            last_activity = Instant::now();
                            let live_metrics = backend::primary_screen_metrics();
                            backend::release_all_held(live_metrics, &mut held);
                        }
                        Ok(KvmControlMessage::Disconnect { .. }) | Err(_) => {
                            break;
                        }
                        Ok(_) => {}
                    }
                }
            }
        }

        // Guaranteed safety cleanup: NEVER leave any key or button pressed.
        let live_metrics = backend::primary_screen_metrics();
        backend::release_all_held(live_metrics, &mut held);

        let was_current_session = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let active_id = st.active_controlled.as_ref().map(|c| c.session_id);
            if should_clear_controlled_session(active_id, session_id) {
                st.active_controlled = None;
                true
            } else {
                false
            }
        };
        if was_current_session {
            self.set_session_status(KvmActiveSessionStatus::default())
                .await;
        }
    }

    fn is_active_controlled_session(&self, session_id: u64) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active_controlled
            .as_ref()
            .is_some_and(|c| c.session_id == session_id)
    }

    fn current_preferences(&self) -> KvmPreferences {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .config
            .preferences
            .clone()
    }

    fn clear_crossing_pending(&self) {
        let mut cap = self.capture_state.lock().unwrap_or_else(|e| e.into_inner());
        cap.crossing_pending = None;
        cap.edge_dwell = None;
    }
}

/// Synchronous OS capture callback executed on the platform hook/tap thread.
/// Must never block or perform I/O; returns `true` to swallow the event locally.
fn handle_captured_event(
    cap_state: &Arc<StdMutex<CaptureRuntimeState>>,
    suppression: &backend::CaptureSuppressionState,
    sig_tx: &mpsc::UnboundedSender<ControllerSignal>,
    event: KvmCapturedEvent,
) -> bool {
    let mut state = cap_state.lock().unwrap_or_else(|e| e.into_inner());
    if !state.preferences.enabled || state.preferences.role != KvmRole::Controller {
        return false;
    }

    // Track local keys & evaluate highest-priority Panic / Quick-Switch hotkeys first.
    if let KvmCapturedEvent::Key {
        hid_usage,
        pressed,
        repeat,
    } = event
    {
        if pressed && !repeat {
            if state
                .panic_chord
                .as_ref()
                .is_some_and(|chord| chord.matches(&state.held_local_keys, hid_usage))
            {
                state.active_remote = None;
                state.edge_dwell = None;
                state.crossing_pending = None;
                drop(state);
                suppression.set_suppressed(false, None);
                let _ = sig_tx.send(ControllerSignal::PanicRelease);
                return true;
            }

            if (!state.local_screen_locked || state.active_remote.is_some())
                && state
                    .quick_switch_chord
                    .as_ref()
                    .is_some_and(|chord| chord.matches(&state.held_local_keys, hid_usage))
            {
                let _ = sig_tx.send(ControllerSignal::QuickSwitch);
                return true;
            }
        }

        if pressed {
            state.held_local_keys.insert(hid_usage);
        } else {
            state.held_local_keys.remove(&hid_usage);
        }
    }

    // Branch A: Actively controlling a remote screen -> swallow & forward!
    if let Some(mut active) = state.active_remote.take() {
        match event {
            KvmCapturedEvent::PointerMove { dx, dy, .. } => {
                if dx.abs() < 1e-6 && dy.abs() < 1e-6 {
                    state.active_remote = Some(active);
                    return true;
                }
                let next_x = active.virtual_x + dx;
                let next_y = active.virtual_y + dy;

                let crossed_back = match active.edge_on_local {
                    KvmEdge::Right => next_x < active.remote_rect.x as f64,
                    KvmEdge::Left => {
                        next_x > (active.remote_rect.x + active.remote_rect.width) as f64
                    }
                    KvmEdge::Bottom => next_y < active.remote_rect.y as f64,
                    KvmEdge::Top => {
                        next_y > (active.remote_rect.y + active.remote_rect.height) as f64
                    }
                };

                if crossed_back {
                    let axis_pos = if layout::is_vertical_edge(active.edge_on_local) {
                        next_y
                    } else {
                        next_x
                    };
                    let result = layout::evaluate_edge_crossing(
                        &state.local_rect,
                        &active.remote_rect,
                        active.edge_on_local,
                        CrossingDirection::RemoteToLocal,
                        axis_pos,
                        state.preferences.corner_dead_zone_px,
                    );
                    if result.allowed {
                        state.edge_dwell = None;
                        state.crossing_pending = Some(Instant::now());
                        state.reentry_cooldown_until =
                            Some(Instant::now() + Duration::from_millis(EDGE_REENTRY_COOLDOWN_MS));
                        drop(state);
                        suppression.set_suppressed(false, None);
                        let _ = sig_tx.send(ControllerSignal::ReturnToLocal {
                            remote_id: active.remote_id,
                            edge: active.edge_on_local,
                            local_x: result.target_point.x,
                            local_y: result.target_point.y,
                            anchor_percent: result.target_normalized * 100.0,
                        });
                        // active_remote remains None so local control resumes cleanly.
                        return true;
                    }
                }

                // Clamp virtual cursor inside remote screen bounds and forward delta.
                let min_x = active.remote_rect.x as f64;
                let max_x = (active.remote_rect.x + active.remote_rect.width) as f64 - 1.0;
                let min_y = active.remote_rect.y as f64;
                let max_y = (active.remote_rect.y + active.remote_rect.height) as f64 - 1.0;
                active.virtual_x = next_x.clamp(min_x, max_x.max(min_x));
                active.virtual_y = next_y.clamp(min_y, max_y.max(min_y));

                let _ = sig_tx.send(ControllerSignal::ForwardInput(
                    KvmInputEvent::PointerDelta { dx, dy },
                ));
            }
            KvmCapturedEvent::MouseButton { button, pressed } => {
                let _ = sig_tx.send(ControllerSignal::ForwardInput(KvmInputEvent::MouseButton {
                    button,
                    pressed,
                }));
            }
            KvmCapturedEvent::Wheel { dx, dy, precise } => {
                let (ndx, ndy) = keymap::normalize_scroll(
                    dx,
                    dy,
                    precise,
                    state.local_os,
                    active.remote_os,
                    state.preferences.invert_scroll,
                    state.preferences.scroll_speed,
                );
                let _ = sig_tx.send(ControllerSignal::ForwardInput(KvmInputEvent::Wheel {
                    dx: ndx,
                    dy: ndy,
                    precise,
                }));
            }
            KvmCapturedEvent::Key {
                hid_usage,
                pressed,
                repeat,
            } => {
                let mapped = keymap::remap_hid_for_os(
                    hid_usage,
                    state.local_os,
                    active.remote_os,
                    state.preferences.swap_cmd_ctrl,
                );
                let _ = sig_tx.send(ControllerSignal::ForwardInput(KvmInputEvent::Key {
                    hid_usage: mapped,
                    pressed,
                    repeat,
                }));
            }
        }

        state.active_remote = Some(active);
        return true;
    }

    // Branch B: Controlling local screen -> monitor boundary edges for smooth crossing!
    if state.local_screen_locked {
        state.edge_dwell = None;
        return false;
    }

    if let KvmCapturedEvent::PointerMove { x, y, .. } = event {
        // Avoid duplicate crossing triggers while a handshake or return warp is in flight.
        if let Some(pending_since) = state.crossing_pending {
            if pending_since.elapsed() < Duration::from_secs(5) {
                return false;
            }
            state.crossing_pending = None;
        }

        // Enforce a brief anti-bounce cooldown right after returning to local screen so
        // sliding inside the edge glow cannot oscillate rapidly between screens.
        let now = Instant::now();
        if let Some(until) = state.reentry_cooldown_until {
            if now < until {
                state.edge_dwell = None;
                return false;
            }
            state.reentry_cooldown_until = None;
        }

        let local_w = state.local_rect.width as f64;
        let local_h = state.local_rect.height as f64;

        let hit_edge = if x >= local_w - EDGE_TRIGGER_THRESHOLD_PX {
            Some((KvmEdge::Right, y))
        } else if x <= EDGE_TRIGGER_THRESHOLD_PX {
            Some((KvmEdge::Left, y))
        } else if y >= local_h - EDGE_TRIGGER_THRESHOLD_PX {
            Some((KvmEdge::Bottom, x))
        } else if y <= EDGE_TRIGGER_THRESHOLD_PX {
            Some((KvmEdge::Top, x))
        } else {
            None
        };

        let Some((edge, axis_pos)) = hit_edge else {
            state.edge_dwell = None;
            return false;
        };

        // Find an online, enabled remote docked on this edge whose active seam accepts `axis_pos`
        // and is not currently in a post-disconnect re-entry cooldown.
        let candidate = state.remotes.iter().find_map(|remote| {
            if !remote.online || !remote.enabled || remote.edge != edge {
                return None;
            }
            if state
                .peer_reentry_cooldowns
                .get(&remote.id)
                .is_some_and(|until| now < *until)
            {
                return None;
            }
            let crossing = layout::evaluate_edge_crossing(
                &state.local_rect,
                &remote.remote_rect,
                edge,
                CrossingDirection::LocalToRemote,
                axis_pos,
                state.preferences.corner_dead_zone_px,
            );
            if crossing.allowed {
                Some((remote.id.clone(), remote.remote_rect.clone(), crossing))
            } else {
                None
            }
        });

        let Some((remote_id, _remote_rect, crossing)) = candidate else {
            state.edge_dwell = None;
            return false;
        };

        let dwell_ms = state.preferences.edge_dwell_ms as u128;
        let ready = if dwell_ms == 0 {
            true
        } else {
            match state.edge_dwell.as_ref() {
                Some(prev) if prev.remote_id == remote_id && prev.edge == edge => {
                    prev.started_at.elapsed().as_millis() >= dwell_ms
                }
                _ => {
                    state.edge_dwell = Some(EdgeDwellState {
                        remote_id: remote_id.clone(),
                        edge,
                        started_at: Instant::now(),
                    });
                    false
                }
            }
        };

        if ready {
            let (entry_norm_x, entry_norm_y) =
                layout::entry_normalized_xy(edge.opposite(), crossing.target_normalized);
            let anchor_percent = if layout::is_vertical_edge(edge) {
                (y / local_h.max(1.0) * 100.0).clamp(4.0, 96.0)
            } else {
                (x / local_w.max(1.0) * 100.0).clamp(4.0, 96.0)
            };
            state.edge_dwell = None;
            state.crossing_pending = Some(Instant::now());
            let _ = sig_tx.send(ControllerSignal::CrossToRemote {
                remote_id,
                edge,
                entry_norm_x,
                entry_norm_y,
                anchor_percent,
            });
        }
    }

    false
}

/// Coalesces consecutive `PointerDelta` events inside a single `InputBatch` to keep
/// high-polling-rate mice ultra-smooth with minimal QUIC overhead.
fn push_coalesced_input(batch: &mut Vec<KvmInputEvent>, event: KvmInputEvent) {
    if let KvmInputEvent::PointerDelta { dx, dy } = event {
        if let Some(KvmInputEvent::PointerDelta {
            dx: prev_dx,
            dy: prev_dy,
        }) = batch.last_mut()
        {
            *prev_dx += dx;
            *prev_dy += dy;
            return;
        }
    }
    batch.push(event);
}

fn should_disconnect_for_relay_policy(path: KvmTransportPath, allow_relay: bool) -> bool {
    path == KvmTransportPath::Relay && !allow_relay
}

fn should_refresh_session_link(
    current: &KvmActiveSessionStatus,
    next_path: KvmTransportPath,
    next_rtt: Option<f64>,
) -> bool {
    if current.transport != next_path {
        return true;
    }
    match (current.latency_ms, next_rtt) {
        (None, None) => false,
        (Some(a), Some(b)) => (a - b).abs() >= 1.5,
        _ => true,
    }
}

fn should_admit_inbound_controller(
    prefs: &KvmPreferences,
    controller_os: KvmOs,
) -> Result<(), &'static str> {
    if !prefs.enabled {
        return Err("Peer KVM is disabled");
    }
    if controller_os == KvmOs::Android {
        if prefs.allow_mobile_controller {
            return Ok(());
        }
        return Err("Peer has disabled mobile touchpad control");
    }
    if prefs.role != KvmRole::Controlled {
        return Err("Peer is not enabled in Controlled mode");
    }
    Ok(())
}

/// Validates that this device has the OS input-injection permission required to
/// receive KVM events as a Controlled host.
///
/// On macOS, `CGEventPost` requires Accessibility (`AXIsProcessTrusted`) but
/// does not require Input Monitoring (which is only needed for Controller
/// capture). On Windows, `supported` and `accessibility_granted` are both true.
fn should_admit_inbound_permissions(perms: &KvmPermissionStatus) -> Result<(), &'static str> {
    if !perms.supported {
        return Err("Controlled device platform does not support KVM input injection");
    }
    if !perms.accessibility_granted {
        return Err(
            "Controlled device is missing Accessibility permission. On macOS after upgrading, remove (-) and re-add DashBeam in System Settings → Privacy & Security → Accessibility, then restart DashBeam.",
        );
    }
    Ok(())
}

fn should_clear_controlled_session(
    active_session_id: Option<u64>,
    exiting_session_id: u64,
) -> bool {
    active_session_id == Some(exiting_session_id)
}

/// Writes a final KVM control frame (`HelloAck { accepted: false }` or
/// `Disconnect`), finishes the QUIC stream so all bytes are flushed cleanly,
/// and waits briefly for the peer to read and close the connection before
/// force-closing. This avoids racing `CONNECTION_CLOSE` ahead of in-flight
/// stream data (which otherwise surfaces as `connection lost`).
async fn send_final_message_and_close(
    send: &mut iroh::endpoint::SendStream,
    connection: &iroh::endpoint::Connection,
    msg: &KvmControlMessage,
    close_code: u32,
    close_reason: &[u8],
) {
    let _ = write_kvm_message(send, msg).await;
    let _ = send.finish();
    tokio::select! {
        _ = connection.closed() => {}
        _ = tokio::time::sleep(Duration::from_millis(QUIC_GRACEFUL_CLOSE_DRAIN_MS)) => {}
    }
    if connection.close_reason().is_none() {
        connection.close(close_code.into(), close_reason);
    }
}

/// Signals an active controlled session to send a final `Disconnect` frame and
/// drain cleanly, with an async fallback close if the peer does not close in
/// time.
fn cancel_controlled_handle_gracefully(
    mut handle: ControlledSessionHandle,
    close_code: u32,
    reason: String,
) {
    if let Some(cancel) = handle.cancel_tx.take() {
        let _ = cancel.send(reason.clone());
    }
    let conn = handle.connection.clone();
    tauri::async_runtime::spawn(async move {
        tokio::select! {
            _ = conn.closed() => {}
            _ = tokio::time::sleep(Duration::from_millis(QUIC_GRACEFUL_CLOSE_DRAIN_MS)) => {}
        }
        if conn.close_reason().is_none() {
            conn.close(close_code.into(), reason.as_bytes());
        }
    });
}

/// Applies Bug 1 Option A disconnect policy when the local host manually clicks
/// "Disconnect" while being controlled by a remote peer.
///
/// - In `Controlled` mode: pauses KVM receiving (`enabled = false`) so the remote
///   controller cannot silently auto-reconnect by brushing the edge again.
/// - In `Controller` mode receiving an Android touchpad: disables
///   `allow_mobile_controller` while keeping desktop controller mode enabled.
///
/// Returns `true` if `prefs` was modified.
fn apply_host_manual_disconnect_policy(
    prefs: &mut KvmPreferences,
    disconnected_peer_os: KvmOs,
) -> bool {
    if !prefs.enabled {
        return false;
    }
    if prefs.role == KvmRole::Controlled {
        prefs.enabled = false;
        return true;
    }
    if disconnected_peer_os == KvmOs::Android && prefs.allow_mobile_controller {
        prefs.allow_mobile_controller = false;
        return true;
    }
    false
}

/// Returns `true` when the active primary display resolution or HiDPI scale
/// meaningfully changed (e.g. MacBook clamshell lid-close switching to an
/// external monitor, or changing display scaling).
fn screen_metrics_changed(prev: KvmScreenMetrics, next: KvmScreenMetrics) -> bool {
    let a = prev.sanitized();
    let b = next.sanitized();
    a.width_px != b.width_px
        || a.height_px != b.height_px
        || (a.scale_factor - b.scale_factor).abs() > 0.005
}

/// Proportionally remaps an active remote virtual cursor into `new_rect` when
/// the controlled host changes resolution/display mid-session so edge-crossing
/// coordinates stay aligned with the real screen bounds.
fn remap_active_remote_for_rect(active: &mut ActiveRemoteTrack, new_rect: ScreenRect) {
    let old_w = (active.remote_rect.width as f64 - 1.0).max(1.0);
    let old_h = (active.remote_rect.height as f64 - 1.0).max(1.0);
    let norm_x = ((active.virtual_x - active.remote_rect.x as f64) / old_w).clamp(0.0, 1.0);
    let norm_y = ((active.virtual_y - active.remote_rect.y as f64) / old_h).clamp(0.0, 1.0);

    let new_min_x = new_rect.x as f64;
    let new_min_y = new_rect.y as f64;
    let new_max_x = (new_rect.x + new_rect.width) as f64 - 1.0;
    let new_max_y = (new_rect.y + new_rect.height) as f64 - 1.0;

    active.virtual_x = (new_min_x + norm_x * (new_max_x - new_min_x).max(0.0))
        .clamp(new_min_x, new_max_x.max(new_min_x));
    active.virtual_y = (new_min_y + norm_y * (new_max_y - new_min_y).max(0.0))
        .clamp(new_min_y, new_max_y.max(new_min_y));
    active.remote_rect = new_rect;
}

/// Remaps the controlled host's tracked injected cursor into the new display's
/// logical bounds after a display switch (e.g. MacBook lid close -> external monitor).
fn remap_held_pointer_for_metrics(
    held: &mut HeldInputState,
    old_metrics: KvmScreenMetrics,
    new_metrics: KvmScreenMetrics,
) {
    let old_w = (old_metrics.logical_width() - 1.0).max(1.0);
    let old_h = (old_metrics.logical_height() - 1.0).max(1.0);
    let new_w = (new_metrics.logical_width() - 1.0).max(1.0);
    let new_h = (new_metrics.logical_height() - 1.0).max(1.0);

    let norm_x = (held.last_pointer_x / old_w).clamp(0.0, 1.0);
    let norm_y = (held.last_pointer_y / old_h).clamp(0.0, 1.0);
    held.last_pointer_x = (norm_x * new_w).clamp(0.0, new_w);
    held.last_pointer_y = (norm_y * new_h).clamp(0.0, new_h);
}

fn parse_paired_kvm_os(raw: &str) -> Option<KvmOs> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "macos" | "darwin" | "mac" => Some(KvmOs::Macos),
        "windows" | "win32" | "win" => Some(KvmOs::Windows),
        // Android is Controller-Only (Phase A/B) and must never appear as a controlled desktop canvas tile.
        _ => None,
    }
}

fn default_screen_for_os(os: KvmOs) -> KvmScreenMetrics {
    match os {
        KvmOs::Macos => KvmScreenMetrics {
            width_px: 3024,
            height_px: 1964,
            scale_factor: 2.0,
        },
        KvmOs::Windows => KvmScreenMetrics {
            width_px: 2560,
            height_px: 1440,
            scale_factor: 1.5,
        },
        KvmOs::Android => KvmScreenMetrics {
            width_px: 1080,
            height_px: 2400,
            scale_factor: 3.0,
        },
    }
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coalesces_consecutive_pointer_moves_only() {
        let mut batch = Vec::new();
        push_coalesced_input(
            &mut batch,
            KvmInputEvent::PointerDelta { dx: 3.0, dy: -2.0 },
        );
        push_coalesced_input(&mut batch, KvmInputEvent::PointerDelta { dx: 5.0, dy: 4.0 });
        push_coalesced_input(
            &mut batch,
            KvmInputEvent::MouseButton {
                button: engine::KvmMouseButton::Left,
                pressed: true,
            },
        );
        push_coalesced_input(&mut batch, KvmInputEvent::PointerDelta { dx: 1.0, dy: 1.0 });

        assert_eq!(batch.len(), 3);
        assert_eq!(batch[0], KvmInputEvent::PointerDelta { dx: 8.0, dy: 2.0 });
        assert_eq!(batch[2], KvmInputEvent::PointerDelta { dx: 1.0, dy: 1.0 });
    }

    #[test]
    fn corner_dead_zone_blocks_edge_crossing_and_center_allows_it() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut cap = CaptureRuntimeState::new();
        cap.preferences.enabled = true;
        cap.preferences.role = KvmRole::Controller;
        cap.preferences.edge_dwell_ms = 0;
        cap.preferences.corner_dead_zone_px = 48;
        cap.local_rect = ScreenRect {
            id: "local".to_string(),
            x: 0,
            y: 0,
            width: 1512,
            height: 982,
        };
        cap.remotes.push(RemoteCanvasSnapshot {
            id: "win-1".to_string(),
            name: "Win Desktop".to_string(),
            os: KvmOs::Windows,
            edge: KvmEdge::Right,
            remote_rect: ScreenRect {
                id: "win-1".to_string(),
                x: 1512,
                y: 0,
                width: 1707,
                height: 960,
            },
            online: true,
            enabled: true,
        });
        let shared = Arc::new(StdMutex::new(cap));
        let suppression = backend::CaptureSuppressionState::new_for_test(false);

        // Corner dead-zone (y=18 < 48): must NOT trigger crossing
        let swallowed = handle_captured_event(
            &shared,
            &suppression,
            &tx,
            KvmCapturedEvent::PointerMove {
                x: 1511.5,
                y: 18.0,
                dx: 5.0,
                dy: 0.0,
            },
        );
        assert!(!swallowed);
        assert!(rx.try_recv().is_err());

        // Safe mid-seam (y=490): triggers CrossToRemote immediately with dwell=0
        let _ = handle_captured_event(
            &shared,
            &suppression,
            &tx,
            KvmCapturedEvent::PointerMove {
                x: 1511.5,
                y: 490.0,
                dx: 5.0,
                dy: 0.0,
            },
        );
        match rx.try_recv().expect("expected CrossToRemote") {
            ControllerSignal::CrossToRemote {
                remote_id, edge, ..
            } => {
                assert_eq!(remote_id, "win-1");
                assert_eq!(edge, KvmEdge::Right);
            }
            _ => panic!("expected CrossToRemote signal"),
        }
    }

    #[test]
    fn panic_hotkey_immediately_clears_active_remote_and_emits_release() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut cap = CaptureRuntimeState::new();
        cap.preferences.enabled = true;
        cap.preferences.role = KvmRole::Controller;
        cap.active_remote = Some(ActiveRemoteTrack {
            remote_id: "win-1".to_string(),
            remote_os: KvmOs::Windows,
            edge_on_local: KvmEdge::Right,
            remote_rect: ScreenRect {
                id: "win-1".to_string(),
                x: 1512,
                y: 0,
                width: 1707,
                height: 960,
            },
            virtual_x: 1900.0,
            virtual_y: 400.0,
        });
        cap.held_local_keys =
            HashSet::from([keymap::HID_LCTRL, keymap::HID_LALT, keymap::HID_LSHIFT]);
        let shared = Arc::new(StdMutex::new(cap));
        let suppression = backend::CaptureSuppressionState::new_for_test(true);

        let swallowed = handle_captured_event(
            &shared,
            &suppression,
            &tx,
            KvmCapturedEvent::Key {
                hid_usage: keymap::HID_ESCAPE,
                pressed: true,
                repeat: false,
            },
        );
        assert!(swallowed);
        assert!(!suppression.is_suppressed());
        assert!(shared.lock().unwrap().active_remote.is_none());
        assert!(matches!(
            rx.try_recv().expect("expected PanicRelease"),
            ControllerSignal::PanicRelease
        ));
    }

    #[test]
    fn return_to_local_synchronously_clears_suppression_and_active_remote() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut cap = CaptureRuntimeState::new();
        cap.preferences.enabled = true;
        cap.preferences.role = KvmRole::Controller;
        cap.preferences.corner_dead_zone_px = 48;
        cap.local_rect = ScreenRect {
            id: "local".to_string(),
            x: 0,
            y: 0,
            width: 1512,
            height: 982,
        };
        cap.active_remote = Some(ActiveRemoteTrack {
            remote_id: "win-1".to_string(),
            remote_os: KvmOs::Windows,
            edge_on_local: KvmEdge::Right,
            remote_rect: ScreenRect {
                id: "win-1".to_string(),
                x: 1512,
                y: 0,
                width: 1707,
                height: 960,
            },
            virtual_x: 1518.0,
            virtual_y: 400.0,
        });
        let shared = Arc::new(StdMutex::new(cap));
        let suppression = backend::CaptureSuppressionState::new_for_test(true);

        let swallowed = handle_captured_event(
            &shared,
            &suppression,
            &tx,
            KvmCapturedEvent::PointerMove {
                x: 756.0,
                y: 491.0,
                dx: -12.0,
                dy: 0.0,
            },
        );
        assert!(swallowed);
        assert!(!suppression.is_suppressed());
        assert!(shared.lock().unwrap().active_remote.is_none());
        match rx.try_recv().expect("expected ReturnToLocal") {
            ControllerSignal::ReturnToLocal {
                remote_id, edge, ..
            } => {
                assert_eq!(remote_id, "win-1");
                assert_eq!(edge, KvmEdge::Right);
            }
            _ => panic!("expected ReturnToLocal signal"),
        }
    }

    #[test]
    fn relay_policy_and_session_link_refresh_rules() {
        assert!(should_disconnect_for_relay_policy(
            KvmTransportPath::Relay,
            false
        ));
        assert!(!should_disconnect_for_relay_policy(
            KvmTransportPath::Relay,
            true
        ));
        assert!(!should_disconnect_for_relay_policy(
            KvmTransportPath::Direct,
            false
        ));
        assert!(!should_disconnect_for_relay_policy(
            KvmTransportPath::Offline,
            false
        ));

        let base = KvmActiveSessionStatus {
            phase: KvmSessionPhase::Controlling,
            peer_id: Some("peer-1".to_string()),
            peer_name: Some("Win".to_string()),
            peer_os: Some(KvmOs::Windows),
            transport: KvmTransportPath::Direct,
            latency_ms: Some(4.0),
            entry_edge: Some(KvmEdge::Right),
            detail: None,
        };
        assert!(!should_refresh_session_link(
            &base,
            KvmTransportPath::Direct,
            Some(5.0)
        ));
        assert!(should_refresh_session_link(
            &base,
            KvmTransportPath::Direct,
            Some(5.5)
        ));
        assert!(should_refresh_session_link(
            &base,
            KvmTransportPath::Relay,
            Some(4.0)
        ));
        assert!(should_refresh_session_link(
            &base,
            KvmTransportPath::Direct,
            None
        ));

        let mut no_rtt = base.clone();
        no_rtt.latency_ms = None;
        assert!(!should_refresh_session_link(
            &no_rtt,
            KvmTransportPath::Direct,
            None
        ));
        assert!(should_refresh_session_link(
            &no_rtt,
            KvmTransportPath::Direct,
            Some(2.0)
        ));
    }

    #[test]
    fn mobile_inbound_admission_respects_enabled_and_allow_mobile_toggle() {
        let mut prefs = KvmPreferences::default();
        assert!(prefs.allow_mobile_controller);

        // Disabled KVM rejects everyone.
        prefs.enabled = false;
        assert!(should_admit_inbound_controller(&prefs, KvmOs::Android).is_err());
        assert!(should_admit_inbound_controller(&prefs, KvmOs::Windows).is_err());

        // Enabled Controller mode: admits Android iff allow_mobile_controller, rejects desktop controllers.
        prefs.enabled = true;
        prefs.role = KvmRole::Controller;
        prefs.allow_mobile_controller = true;
        assert!(should_admit_inbound_controller(&prefs, KvmOs::Android).is_ok());
        assert!(should_admit_inbound_controller(&prefs, KvmOs::Windows).is_err());
        assert!(should_admit_inbound_controller(&prefs, KvmOs::Macos).is_err());

        prefs.allow_mobile_controller = false;
        assert!(should_admit_inbound_controller(&prefs, KvmOs::Android).is_err());

        // Enabled Controlled mode: admits desktop always, admits Android iff allow_mobile_controller.
        prefs.role = KvmRole::Controlled;
        assert!(should_admit_inbound_controller(&prefs, KvmOs::Windows).is_ok());
        assert!(should_admit_inbound_controller(&prefs, KvmOs::Android).is_err());

        prefs.allow_mobile_controller = true;
        assert!(should_admit_inbound_controller(&prefs, KvmOs::Android).is_ok());
        assert!(parse_paired_kvm_os("android").is_none());
        assert_eq!(default_screen_for_os(KvmOs::Android).scale_factor, 3.0);
    }

    #[test]
    fn host_manual_disconnect_pauses_controlled_mode() {
        // Controlled host manually disconnects Windows controller -> disables KVM receiving
        let mut prefs = KvmPreferences {
            enabled: true,
            role: KvmRole::Controlled,
            allow_mobile_controller: true,
            ..KvmPreferences::default()
        };
        assert!(apply_host_manual_disconnect_policy(
            &mut prefs,
            KvmOs::Windows
        ));
        assert!(!prefs.enabled);
        assert!(should_admit_inbound_controller(&prefs, KvmOs::Windows).is_err());
        // Already disabled -> idempotent false
        assert!(!apply_host_manual_disconnect_policy(
            &mut prefs,
            KvmOs::Windows
        ));

        // Controller host manually disconnects Android touchpad -> only disables mobile controller
        let mut controller_prefs = KvmPreferences {
            enabled: true,
            role: KvmRole::Controller,
            allow_mobile_controller: true,
            ..KvmPreferences::default()
        };
        assert!(apply_host_manual_disconnect_policy(
            &mut controller_prefs,
            KvmOs::Android
        ));
        assert!(controller_prefs.enabled);
        assert!(!controller_prefs.allow_mobile_controller);
        assert!(should_admit_inbound_controller(&controller_prefs, KvmOs::Android).is_err());
    }

    #[test]
    fn reentry_and_peer_cooldowns_block_immediate_edge_retrigger() {
        let mut cap = CaptureRuntimeState::new();
        cap.update_preferences(KvmPreferences {
            enabled: true,
            role: KvmRole::Controller,
            edge_dwell_ms: 0,
            corner_dead_zone_px: 0,
            ..KvmPreferences::default()
        });
        cap.local_rect = ScreenRect {
            id: "local".to_string(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let remote_rect = ScreenRect {
            id: "mac-peer".to_string(),
            x: 1920,
            y: 0,
            width: 1440,
            height: 900,
        };
        cap.remotes = vec![RemoteCanvasSnapshot {
            id: "mac-peer".to_string(),
            name: "MacBook".to_string(),
            os: KvmOs::Macos,
            edge: KvmEdge::Right,
            remote_rect: remote_rect.clone(),
            online: true,
            enabled: true,
        }];
        cap.active_remote = Some(ActiveRemoteTrack {
            remote_id: "mac-peer".to_string(),
            remote_os: KvmOs::Macos,
            edge_on_local: KvmEdge::Right,
            remote_rect,
            virtual_x: 1922.0,
            virtual_y: 450.0,
        });

        let state = Arc::new(std::sync::Mutex::new(cap));
        let suppression = Arc::new(backend::CaptureSuppressionState::new());
        suppression.set_suppressed(true, Some((960.0, 540.0)));
        let (sig_tx, mut sig_rx) = mpsc::unbounded_channel();

        // 1. Moving left across remote left seam returns to local and arms pending + anti-bounce.
        let swallowed = handle_captured_event(
            &state,
            &suppression,
            &sig_tx,
            KvmCapturedEvent::PointerMove {
                x: 960.0,
                y: 540.0,
                dx: -10.0,
                dy: 0.0,
            },
        );
        assert!(swallowed);
        assert!(!suppression.is_suppressed());
        assert!(matches!(
            sig_rx.try_recv(),
            Ok(ControllerSignal::ReturnToLocal { .. })
        ));
        {
            let guard = state.lock().unwrap();
            assert!(guard.active_remote.is_none());
            assert!(guard.crossing_pending.is_some());
            assert!(guard.reentry_cooldown_until.is_some());
        }

        // 2. While crossing_pending is active, touching the right edge must NOT re-trigger.
        let swallowed = handle_captured_event(
            &state,
            &suppression,
            &sig_tx,
            KvmCapturedEvent::PointerMove {
                x: 1919.0,
                y: 450.0,
                dx: 2.0,
                dy: 0.0,
            },
        );
        assert!(!swallowed);
        assert!(sig_rx.try_recv().is_err());

        // 3. Even after crossing_pending clears, reentry_cooldown_until blocks immediate oscillation.
        {
            let mut guard = state.lock().unwrap();
            guard.crossing_pending = None;
        }
        let _ = handle_captured_event(
            &state,
            &suppression,
            &sig_tx,
            KvmCapturedEvent::PointerMove {
                x: 1919.0,
                y: 450.0,
                dx: 2.0,
                dy: 0.0,
            },
        );
        assert!(sig_rx.try_recv().is_err());

        // 4. After anti-bounce expires, per-peer disconnect cooldown still blocks that peer.
        {
            let mut guard = state.lock().unwrap();
            guard.reentry_cooldown_until = None;
            guard.peer_reentry_cooldowns.insert(
                "mac-peer".to_string(),
                Instant::now() + Duration::from_secs(5),
            );
        }
        let _ = handle_captured_event(
            &state,
            &suppression,
            &sig_tx,
            KvmCapturedEvent::PointerMove {
                x: 1919.0,
                y: 450.0,
                dx: 2.0,
                dy: 0.0,
            },
        );
        assert!(sig_rx.try_recv().is_err());

        // 5. Once peer cooldown expires, edge crossing works normally again.
        {
            let mut guard = state.lock().unwrap();
            guard.peer_reentry_cooldowns.clear();
        }
        let _ = handle_captured_event(
            &state,
            &suppression,
            &sig_tx,
            KvmCapturedEvent::PointerMove {
                x: 1919.0,
                y: 450.0,
                dx: 2.0,
                dy: 0.0,
            },
        );
        assert!(matches!(
            sig_rx.try_recv(),
            Ok(ControllerSignal::CrossToRemote { .. })
        ));
    }

    #[test]
    fn screen_metrics_change_and_clamshell_pointer_remapping() {
        let builtin_retina = KvmScreenMetrics {
            width_px: 3024,
            height_px: 1964,
            scale_factor: 2.0,
        };
        let external_2k = KvmScreenMetrics {
            width_px: 2560,
            height_px: 1440,
            scale_factor: 1.0,
        };

        assert!(!screen_metrics_changed(builtin_retina, builtin_retina));
        assert!(screen_metrics_changed(builtin_retina, external_2k));
        assert!(screen_metrics_changed(
            external_2k,
            KvmScreenMetrics {
                scale_factor: 1.5,
                ..external_2k
            }
        ));

        // Controller active_remote remaps proportionally when Mac switches from built-in to external
        let mut active = ActiveRemoteTrack {
            remote_id: "mac-peer".to_string(),
            remote_os: KvmOs::Macos,
            edge_on_local: KvmEdge::Right,
            remote_rect: ScreenRect {
                id: "mac-peer".to_string(),
                x: 1920,
                y: 0,
                width: 1512,
                height: 982,
            },
            virtual_x: 1920.0 + 755.5,
            virtual_y: 490.5,
        };
        let new_rect = ScreenRect {
            id: "mac-peer".to_string(),
            x: 1920,
            y: 0,
            width: 2560,
            height: 1440,
        };
        remap_active_remote_for_rect(&mut active, new_rect.clone());
        assert_eq!(active.remote_rect, new_rect);
        assert!((active.virtual_x - (1920.0 + 1279.5)).abs() < 1.0);
        assert!((active.virtual_y - 719.5).abs() < 1.0);

        // Controlled host HeldInputState remaps cleanly when switching from larger external to smaller display
        let mut held = HeldInputState {
            last_pointer_x: 2559.0,
            last_pointer_y: 1439.0,
            ..HeldInputState::default()
        };
        remap_held_pointer_for_metrics(&mut held, external_2k, builtin_retina);
        assert!((held.last_pointer_x - 1511.0).abs() < 1.0);
        assert!((held.last_pointer_y - 981.0).abs() < 1.0);
    }

    #[test]
    fn inbound_permissions_require_accessibility_but_not_input_monitoring() {
        let mac_controlled_ok = KvmPermissionStatus {
            supported: true,
            platform: "macos".to_string(),
            accessibility_granted: true,
            input_monitoring_granted: false,
            needs_restart_hint: true,
            elevated: false,
            secure_input_enabled: false,
            secure_input_app: None,
        };
        assert!(should_admit_inbound_permissions(&mac_controlled_ok).is_ok());

        let mac_missing_ax = KvmPermissionStatus {
            accessibility_granted: false,
            input_monitoring_granted: true,
            ..mac_controlled_ok.clone()
        };
        let err = should_admit_inbound_permissions(&mac_missing_ax)
            .expect_err("missing Accessibility must be rejected");
        assert!(
            err.contains("Accessibility"),
            "rejection reason should mention Accessibility: {err}"
        );

        let unsupported = KvmPermissionStatus {
            supported: false,
            accessibility_granted: true,
            ..mac_controlled_ok
        };
        assert!(should_admit_inbound_permissions(&unsupported).is_err());
    }

    #[test]
    fn controlled_session_cleanup_does_not_clobber_newer_session_for_same_peer() {
        assert!(should_clear_controlled_session(Some(42), 42));
        assert!(!should_clear_controlled_session(Some(43), 42));
        assert!(!should_clear_controlled_session(None, 42));
    }

    #[test]
    fn controller_lock_screen_suppresses_edge_crossing_and_quick_switch() {
        let mut cap = CaptureRuntimeState::new();
        cap.preferences.enabled = true;
        cap.preferences.role = KvmRole::Controller;
        cap.local_rect = ScreenRect {
            id: "local".to_string(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        cap.remotes.push(RemoteCanvasSnapshot {
            id: "remote-1".to_string(),
            name: "Remote Mac".to_string(),
            os: KvmOs::Macos,
            edge: KvmEdge::Right,
            remote_rect: ScreenRect {
                id: "remote-1".to_string(),
                x: 1920,
                y: 0,
                width: 1920,
                height: 1080,
            },
            online: true,
            enabled: true,
        });
        cap.local_screen_locked = true;

        let cap_state = Arc::new(std::sync::Mutex::new(cap));
        let suppression = Arc::new(backend::CaptureSuppressionState::new_for_test(false));
        let (sig_tx, mut sig_rx) = mpsc::unbounded_channel();

        // Pushing to the right edge while locked must NOT cross into remote
        let swallowed = handle_captured_event(
            &cap_state,
            &suppression,
            &sig_tx,
            KvmCapturedEvent::PointerMove {
                x: 1919.0,
                y: 540.0,
                dx: 5.0,
                dy: 0.0,
            },
        );
        assert!(!swallowed);
        assert!(sig_rx.try_recv().is_err());

        // Pressing QuickSwitch (Ctrl+Alt+S) while locked and local must NOT switch to remote
        assert!(!handle_captured_event(
            &cap_state,
            &suppression,
            &sig_tx,
            KvmCapturedEvent::Key {
                hid_usage: keymap::HID_LCTRL,
                pressed: true,
                repeat: false,
            },
        ));
        assert!(!handle_captured_event(
            &cap_state,
            &suppression,
            &sig_tx,
            KvmCapturedEvent::Key {
                hid_usage: keymap::HID_LALT,
                pressed: true,
                repeat: false,
            },
        ));
        assert!(!handle_captured_event(
            &cap_state,
            &suppression,
            &sig_tx,
            KvmCapturedEvent::Key {
                hid_usage: 0x16, // 'S'
                pressed: true,
                repeat: false,
            },
        ));
        assert!(sig_rx.try_recv().is_err());

        // Unlocking resumes edge crossing immediately
        {
            let mut st = cap_state.lock().unwrap_or_else(|e| e.into_inner());
            st.local_screen_locked = false;
            st.held_local_keys.clear();
        }
        let _ = handle_captured_event(
            &cap_state,
            &suppression,
            &sig_tx,
            KvmCapturedEvent::PointerMove {
                x: 1919.0,
                y: 540.0,
                dx: 5.0,
                dy: 0.0,
            },
        );
        assert!(matches!(
            sig_rx.try_recv(),
            Ok(ControllerSignal::CrossToRemote { .. })
        ));
    }
}
