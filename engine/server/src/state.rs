use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use native::{
    DeviceInfo, EventEmitter, NodeService, PairedDeviceInfo, ReceiveOptions, TransferDirection,
    TransferHistoryStore, TransferPeer, TransferRecord, TransferStatus,
};
use protocol::{sanitize_folder_name, DiscoveryModeOption, ProxyModeOption};
use serde::{Deserialize, Serialize};
use tokio::sync::{oneshot, Mutex};

use crate::config::ServerConfig;
use crate::qr;
use crate::sys::{disk_space, DiskInfo};

const MAX_RECENT_FILES: usize = 200;
const MAX_WALK_DEPTH: usize = 6;
const MAX_WALK_ENTRIES: usize = 5_000;
const MAX_PENDING_INVITES: usize = 50;

#[derive(Debug, Clone, Deserialize)]
struct PairedInviteEvent {
    blob_ticket: String,
    #[serde(default)]
    file_count: u32,
    #[serde(default)]
    total_size: u64,
    #[serde(default)]
    sender_name: String,
    remote_endpoint_id: String,
}

#[derive(Debug, Clone, Deserialize)]
struct DeviceUnpairedEvent {
    endpoint_id: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingInvite {
    pub id: String,
    pub remote_endpoint_id: String,
    pub sender_name: String,
    pub file_count: u32,
    pub total_size: u64,
    pub received_at: u64,
    #[serde(skip_serializing)]
    pub blob_ticket: String,
    #[serde(skip_serializing)]
    pub responding: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveTransfer {
    pub id: String,
    pub sender_name: String,
    pub remote_endpoint_id: String,
    pub file_count: u32,
    pub total_size: u64,
    pub started_at: u64,
    pub auto_accepted: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingState {
    pub open: bool,
    pub expires_at: Option<u64>,
    pub ticket: Option<String>,
    pub qr_svg: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusSnapshot {
    pub device: DeviceInfo,
    pub network_ready: bool,
    pub pairing: PairingState,
    pub data_dir: String,
    pub inbox_dir: String,
    pub disk: Option<DiskInfo>,
    pub auth_required: bool,
    pub paired_count: usize,
    pub online_count: usize,
    pub active_transfers: Vec<ActiveTransfer>,
    pub pending_invites: Vec<PendingInvite>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentFileEntry {
    pub name: String,
    pub rel_path: String,
    pub sender_folder: String,
    pub size: u64,
    pub modified_at: u64,
}

#[derive(Default)]
struct RuntimeState {
    pairing_open: bool,
    pairing_expires_at: Option<u64>,
    pairing_ticket: Option<String>,
    pairing_qr_svg: Option<String>,
    pending_invites: HashMap<String, PendingInvite>,
    active_transfers: HashMap<String, ActiveTransfer>,
}

pub struct ServerState {
    pub config: ServerConfig,
    pub node: Arc<NodeService>,
    pub history: Arc<TransferHistoryStore>,
    runtime: Mutex<RuntimeState>,
    receive_gate: Mutex<()>,
    next_pending_seq: AtomicU64,
}

impl ServerState {
    pub fn new(
        config: ServerConfig,
        node: Arc<NodeService>,
        history: Arc<TransferHistoryStore>,
    ) -> Self {
        Self {
            config,
            node,
            history,
            runtime: Mutex::new(RuntimeState::default()),
            receive_gate: Mutex::new(()),
            next_pending_seq: AtomicU64::new(1),
        }
    }

    pub async fn open_pairing(&self, ttl_secs: Option<u64>) -> anyhow::Result<PairingState> {
        let ttl = ttl_secs
            .unwrap_or(self.config.pair_ttl_secs)
            .clamp(30, 3600);
        let ticket = self.node.start_pairing_host(Some(ttl)).await?;
        let qr_svg = qr::encode_svg(&ticket);
        let expires_at = unix_now_ms().saturating_add(ttl.saturating_mul(1000));

        let mut rt = self.runtime.lock().await;
        rt.pairing_open = true;
        rt.pairing_expires_at = Some(expires_at);
        rt.pairing_ticket = Some(ticket.clone());
        rt.pairing_qr_svg = qr_svg.clone();

        tracing::info!(ttl_secs = ttl, "pairing window opened");
        Ok(PairingState {
            open: true,
            expires_at: Some(expires_at),
            ticket: Some(ticket),
            qr_svg,
        })
    }

    pub async fn close_pairing(&self) {
        self.node.stop_pairing_host().await;
        let mut rt = self.runtime.lock().await;
        rt.pairing_open = false;
        rt.pairing_expires_at = None;
        rt.pairing_ticket = None;
        rt.pairing_qr_svg = None;
        tracing::info!("pairing window closed");
    }

    pub async fn mark_pairing_expired(&self) {
        let mut rt = self.runtime.lock().await;
        rt.pairing_open = false;
        rt.pairing_expires_at = None;
        rt.pairing_ticket = None;
        rt.pairing_qr_svg = None;
        tracing::info!("pairing window expired");
    }

    pub async fn status(&self) -> anyhow::Result<StatusSnapshot> {
        let device = self.node.device_info();
        let (online_count, paired_count) = self.node.presence_summary().unwrap_or((0, 0));
        let now = unix_now_ms();
        let (pairing, active_transfers, pending_invites) = {
            let mut rt = self.runtime.lock().await;
            if rt.pairing_open && rt.pairing_expires_at.is_some_and(|exp| now >= exp) {
                rt.pairing_open = false;
                rt.pairing_expires_at = None;
                rt.pairing_ticket = None;
                rt.pairing_qr_svg = None;
            }
            let pairing = PairingState {
                open: rt.pairing_open,
                expires_at: rt.pairing_expires_at,
                ticket: rt.pairing_ticket.clone(),
                qr_svg: rt.pairing_qr_svg.clone(),
            };
            let mut active: Vec<ActiveTransfer> = rt.active_transfers.values().cloned().collect();
            active.sort_by(|a, b| b.started_at.cmp(&a.started_at));
            let mut pending: Vec<PendingInvite> = rt.pending_invites.values().cloned().collect();
            pending.sort_by(|a, b| b.received_at.cmp(&a.received_at));
            (pairing, active, pending)
        };

        Ok(StatusSnapshot {
            device,
            network_ready: self.node.is_network_ready(),
            pairing,
            data_dir: self.config.data_dir.to_string_lossy().to_string(),
            inbox_dir: self.config.inbox_dir.to_string_lossy().to_string(),
            disk: disk_space(&self.config.inbox_dir),
            auth_required: self.config.web_token.is_some(),
            paired_count,
            online_count,
            active_transfers,
            pending_invites,
        })
    }

    pub fn list_paired(&self) -> anyhow::Result<Vec<PairedDeviceInfo>> {
        self.node.list_paired()
    }

    pub fn list_history(&self, limit: usize) -> anyhow::Result<Vec<TransferRecord>> {
        let mut records = self.history.list()?;
        records.truncate(limit);
        Ok(records)
    }

    pub fn list_recent_files(&self) -> Vec<RecentFileEntry> {
        collect_recent_files(&self.config.inbox_dir, MAX_RECENT_FILES, MAX_WALK_DEPTH)
    }

    pub async fn handle_paired_invite(self: &Arc<Self>, payload: &str) {
        let invite: PairedInviteEvent = match serde_json::from_str(payload) {
            Ok(v) => v,
            Err(err) => {
                tracing::warn!("invalid paired-invite-received payload: {err}");
                return;
            }
        };

        let paired = match self.node.list_paired() {
            Ok(list) => list.into_iter().find(|d| {
                d.endpoint_id
                    .eq_ignore_ascii_case(&invite.remote_endpoint_id)
            }),
            Err(err) => {
                tracing::warn!("failed to query paired store: {err}");
                return;
            }
        };

        let Some(device) = paired.filter(|d| d.pairing_status.is_active()) else {
            tracing::warn!(
                remote = %invite.remote_endpoint_id,
                "ignoring invite from unpaired or inactive peer"
            );
            return;
        };

        let sender_name = if !device.effective_display_name().is_empty() {
            device.effective_display_name().to_string()
        } else if !invite.sender_name.trim().is_empty() {
            invite.sender_name.clone()
        } else {
            device.endpoint_id.chars().take(8).collect()
        };

        if device.trusted {
            tracing::info!(
                sender = %sender_name,
                files = invite.file_count,
                bytes = invite.total_size,
                "auto-accepting transfer from trusted device"
            );
            let this = Arc::clone(self);
            tokio::spawn(async move {
                if let Err(err) = this.check_receive_budget() {
                    tracing::warn!(sender = %sender_name, error = %err, "rejecting trusted transfer due to disk budget");
                    let _ = this
                        .node
                        .respond_paired_invite(&invite.remote_endpoint_id, false)
                        .await;
                    return;
                }
                if let Err(err) = this
                    .node
                    .respond_paired_invite(&invite.remote_endpoint_id, true)
                    .await
                {
                    tracing::warn!(
                        sender = %sender_name,
                        error = %err,
                        "failed to send invite acceptance"
                    );
                    return;
                }
                this.download_accepted(invite, sender_name, true).await;
            });
        } else {
            let seq = self.next_pending_seq.fetch_add(1, Ordering::Relaxed);
            let id = format!("inv-{}-{}", unix_now_ms(), seq);
            let mut rt = self.runtime.lock().await;
            if rt.pending_invites.len() >= MAX_PENDING_INVITES {
                tracing::warn!(
                    sender = %sender_name,
                    limit = MAX_PENDING_INVITES,
                    "pending invite queue is full; dropping new invite"
                );
                return;
            }
            tracing::info!(
                id = %id,
                sender = %sender_name,
                files = invite.file_count,
                bytes = invite.total_size,
                "queued transfer from untrusted paired device for approval"
            );
            enqueue_pending_invite(
                &mut rt.pending_invites,
                PendingInvite {
                    id,
                    remote_endpoint_id: invite.remote_endpoint_id,
                    sender_name,
                    file_count: invite.file_count,
                    total_size: invite.total_size,
                    received_at: unix_now_ms(),
                    blob_ticket: invite.blob_ticket,
                    responding: false,
                },
            );
        }
    }

    pub async fn respond_pending(
        self: &Arc<Self>,
        invite_id: &str,
        accepted: bool,
    ) -> anyhow::Result<bool> {
        let pending = {
            let mut rt = self.runtime.lock().await;
            let Some(entry) = rt.pending_invites.get_mut(invite_id) else {
                return Ok(false);
            };
            if entry.responding {
                anyhow::bail!("invite response already in progress");
            }
            entry.responding = true;
            entry.clone()
        };

        if accepted {
            if let Err(err) = self.check_receive_budget() {
                let mut rt = self.runtime.lock().await;
                if let Some(entry) = rt.pending_invites.get_mut(invite_id) {
                    entry.responding = false;
                }
                return Err(err);
            }
        }

        if let Err(err) = self
            .node
            .respond_paired_invite(&pending.remote_endpoint_id, accepted)
            .await
        {
            let mut rt = self.runtime.lock().await;
            if let Some(entry) = rt.pending_invites.get_mut(invite_id) {
                entry.responding = false;
            }
            return Err(err);
        }

        {
            let mut rt = self.runtime.lock().await;
            rt.pending_invites.remove(invite_id);
        }

        if !accepted {
            tracing::info!(id = %invite_id, sender = %pending.sender_name, "declined pending transfer");
            return Ok(true);
        }

        let invite = PairedInviteEvent {
            blob_ticket: pending.blob_ticket,
            file_count: pending.file_count,
            total_size: pending.total_size,
            sender_name: pending.sender_name.clone(),
            remote_endpoint_id: pending.remote_endpoint_id,
        };
        let this = Arc::clone(self);
        tokio::spawn(async move {
            this.download_accepted(invite, pending.sender_name, false)
                .await;
        });
        Ok(true)
    }

    pub async fn clear_pending_for(&self, endpoint_id: &str) {
        let mut rt = self.runtime.lock().await;
        clear_pending_by_endpoint(&mut rt.pending_invites, endpoint_id);
    }

    fn check_receive_budget(&self) -> anyhow::Result<u64> {
        compute_receive_budget(
            self.config.max_receive_bytes,
            self.config.min_free_bytes,
            disk_space(&self.config.inbox_dir),
        )
    }

    async fn download_accepted(
        self: Arc<Self>,
        invite: PairedInviteEvent,
        sender_name: String,
        auto_accepted: bool,
    ) {
        let fallback: String = invite.remote_endpoint_id.chars().take(8).collect();
        let folder = sanitize_folder_name(&sender_name, &fallback);
        let output_dir = self.config.inbox_dir.join(&folder);
        if let Err(err) = std::fs::create_dir_all(&output_dir) {
            tracing::error!(path = %output_dir.display(), error = %err, "failed to create sender inbox dir");
            return;
        }

        let mut record = TransferRecord::new(
            TransferDirection::Receive,
            sender_name.clone(),
            invite.total_size,
        );
        record.item_count = invite.file_count;
        record.save_path = Some(output_dir.to_string_lossy().to_string());
        record.peer = Some(TransferPeer {
            endpoint_id: invite.remote_endpoint_id.clone(),
            display_name: Some(sender_name.clone()),
            device_type: None,
        });
        let record_id = self.history.open(record).unwrap_or_else(|err| {
            tracing::warn!("failed to open history record: {err}");
            format!("mem-{}", unix_now_ms())
        });

        {
            let mut rt = self.runtime.lock().await;
            rt.active_transfers.insert(
                record_id.clone(),
                ActiveTransfer {
                    id: record_id.clone(),
                    sender_name: sender_name.clone(),
                    remote_endpoint_id: invite.remote_endpoint_id.clone(),
                    file_count: invite.file_count,
                    total_size: invite.total_size,
                    started_at: unix_now_ms(),
                    auto_accepted,
                },
            );
        }

        let relay_mode = match self.config.relay_mode_option() {
            Ok(mode) => mode,
            Err(err) => {
                self.finish_transfer(&record_id, Err(err)).await;
                return;
            }
        };

        let options = ReceiveOptions {
            output_dir: Some(output_dir),
            relay_mode,
            discovery_mode: DiscoveryModeOption::Default,
            proxy_mode: ProxyModeOption::System,
            magic_ipv4_addr: None,
            magic_ipv6_addr: None,
        };

        let _gate = self.receive_gate.lock().await;
        let max_payload_bytes = match self.check_receive_budget() {
            Ok(budget) => budget,
            Err(err) => {
                self.finish_transfer(&record_id, Err(err)).await;
                return;
            }
        };

        let (_cancel_tx, cancel_rx) = oneshot::channel::<()>();
        let started = std::time::Instant::now();
        let result = native::download_with_limit(
            invite.blob_ticket,
            options,
            None,
            cancel_rx,
            Some(max_payload_bytes),
        )
        .await;
        let elapsed_ms = started.elapsed().as_millis() as u64;

        match result {
            Ok(res) => {
                let saved_names: Vec<String> = res
                    .saved_paths
                    .iter()
                    .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
                    .collect();
                let actual_bytes: u64 = res
                    .saved_paths
                    .iter()
                    .filter_map(|p| std::fs::metadata(p).ok().map(|m| m.len()))
                    .sum();
                let root_name = saved_names
                    .first()
                    .cloned()
                    .unwrap_or_else(|| sender_name.clone());
                let save_path = res.file_path.to_string_lossy().to_string();
                tracing::info!(
                    sender = %sender_name,
                    saved = saved_names.len(),
                    bytes = actual_bytes,
                    elapsed_ms,
                    dir = %save_path,
                    "transfer received"
                );
                let _ = self.history.update(&record_id, |r| {
                    r.status = TransferStatus::Completed;
                    r.ended_at = Some(unix_now_ms());
                    r.duration_ms = Some(elapsed_ms);
                    r.bytes_transferred = actual_bytes;
                    r.root_name = root_name;
                    r.save_path = Some(save_path);
                    r.set_file_names(saved_names);
                });
                let mut rt = self.runtime.lock().await;
                rt.active_transfers.remove(&record_id);
            }
            Err(err) => {
                self.finish_transfer(&record_id, Err(err)).await;
            }
        }
    }

    async fn finish_transfer(&self, record_id: &str, result: anyhow::Result<()>) {
        if let Err(err) = result {
            tracing::error!(transfer_id = %record_id, error = %err, "transfer failed");
            let _ = self.history.update(record_id, |r| {
                r.status = TransferStatus::Failed;
                r.ended_at = Some(unix_now_ms());
                r.error = Some(err.to_string());
            });
        }
        let mut rt = self.runtime.lock().await;
        rt.active_transfers.remove(record_id);
    }
}

/// Event bridge registered with `NodeService`. Uses a `OnceLock` so `NodeService`
/// can hold the emitter before `ServerState` wraps `Arc<NodeService>`.
pub struct ServerEventEmitter {
    rt_handle: tokio::runtime::Handle,
    state: OnceLock<Arc<ServerState>>,
}

impl ServerEventEmitter {
    pub fn new(rt_handle: tokio::runtime::Handle) -> Self {
        Self {
            rt_handle,
            state: OnceLock::new(),
        }
    }

    pub fn bind_state(&self, state: Arc<ServerState>) {
        let _ = self.state.set(state);
    }
}

impl EventEmitter for ServerEventEmitter {
    fn emit_event(&self, event_name: &str) -> Result<(), String> {
        if event_name == "pairing-host-expired" {
            if let Some(state) = self.state.get().cloned() {
                self.rt_handle.spawn(async move {
                    state.mark_pairing_expired().await;
                });
            }
        }
        Ok(())
    }

    fn emit_event_with_payload(&self, event_name: &str, payload: &str) -> Result<(), String> {
        match event_name {
            "paired-invite-received" => {
                if let Some(state) = self.state.get().cloned() {
                    let payload = payload.to_string();
                    self.rt_handle.spawn(async move {
                        state.handle_paired_invite(&payload).await;
                    });
                }
            }
            "device-unpaired" => {
                if let (Some(state), Ok(ev)) = (
                    self.state.get().cloned(),
                    serde_json::from_str::<DeviceUnpairedEvent>(payload),
                ) {
                    self.rt_handle.spawn(async move {
                        state.clear_pending_for(&ev.endpoint_id).await;
                    });
                }
            }
            "device-paired" => {
                tracing::info!(payload = %payload, "device paired");
            }
            "paired-device-presence" => {
                tracing::debug!(payload = %payload, "presence changed");
            }
            _ => {}
        }
        Ok(())
    }
}

fn enqueue_pending_invite(map: &mut HashMap<String, PendingInvite>, invite: PendingInvite) -> bool {
    if map.len() >= MAX_PENDING_INVITES {
        return false;
    }
    map.insert(invite.id.clone(), invite);
    true
}

fn clear_pending_by_endpoint(map: &mut HashMap<String, PendingInvite>, endpoint_id: &str) {
    map.retain(|_, inv| !inv.remote_endpoint_id.eq_ignore_ascii_case(endpoint_id));
}

fn compute_receive_budget(
    max_receive_bytes: u64,
    min_free_bytes: u64,
    disk: Option<DiskInfo>,
) -> anyhow::Result<u64> {
    if let Some(d) = disk {
        let usable = d.available_bytes.saturating_sub(min_free_bytes);
        anyhow::ensure!(
            usable > 0,
            "insufficient disk space (available: {} bytes, min free: {} bytes)",
            d.available_bytes,
            min_free_bytes
        );
        return Ok(max_receive_bytes.min(usable));
    }
    Ok(max_receive_bytes)
}

fn collect_recent_files(root: &Path, limit: usize, max_depth: usize) -> Vec<RecentFileEntry> {
    collect_recent_files_bounded(root, limit, max_depth, MAX_WALK_ENTRIES)
}

fn collect_recent_files_bounded(
    root: &Path,
    limit: usize,
    max_depth: usize,
    max_entries: usize,
) -> Vec<RecentFileEntry> {
    let mut entries = Vec::new();
    let mut visited = 0usize;
    walk_inbox(
        root,
        root,
        0,
        max_depth,
        limit,
        max_entries,
        &mut visited,
        &mut entries,
    );
    entries.sort_by(|a, b| b.modified_at.cmp(&a.modified_at));
    entries.truncate(limit);
    entries
}

#[allow(clippy::too_many_arguments)]
fn walk_inbox(
    root: &Path,
    dir: &Path,
    depth: usize,
    max_depth: usize,
    limit: usize,
    max_entries: usize,
    visited: &mut usize,
    out: &mut Vec<RecentFileEntry>,
) {
    if depth > max_depth || *visited >= max_entries {
        return;
    }
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in read_dir.flatten() {
        if *visited >= max_entries {
            break;
        }
        *visited += 1;
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with(".dashbeam-") || name.starts_with(".sendme-") {
            continue;
        }
        if file_type.is_dir() {
            walk_inbox(
                root,
                &path,
                depth + 1,
                max_depth,
                limit,
                max_entries,
                visited,
                out,
            );
        } else if file_type.is_file() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let rel = path
                .strip_prefix(root)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|_| name.clone());
            let sender_folder = rel
                .split('/')
                .next()
                .filter(|seg| rel.contains('/') && !seg.is_empty())
                .unwrap_or("inbox")
                .to_string();
            let modified_at = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            out.push(RecentFileEntry {
                name,
                rel_path: rel,
                sender_folder,
                size: meta.len(),
                modified_at,
            });
            if limit > 0 && out.len() > limit.saturating_mul(2) {
                out.sort_by(|a, b| b.modified_at.cmp(&a.modified_at));
                out.truncate(limit);
            }
        }
    }
}

pub fn unix_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_millis() as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn sample_invite(id: &str, endpoint_id: &str) -> PendingInvite {
        PendingInvite {
            id: id.into(),
            remote_endpoint_id: endpoint_id.into(),
            sender_name: "Phone".into(),
            file_count: 1,
            total_size: 42,
            received_at: 1,
            blob_ticket: "ticket".into(),
            responding: false,
        }
    }

    #[test]
    fn recent_files_skips_hidden_partial_dirs_and_sorts_newest_first() {
        let dir = TempDir::new().unwrap();
        let phone = dir.path().join("My Phone");
        std::fs::create_dir_all(&phone).unwrap();
        std::fs::write(phone.join("photo.jpg"), b"12345").unwrap();

        let partial = dir.path().join(".dashbeam-partial-abc");
        std::fs::create_dir_all(&partial).unwrap();
        std::fs::write(partial.join("blob.bin"), b"ignored").unwrap();

        let files = collect_recent_files(dir.path(), 50, 4);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].name, "photo.jpg");
        assert_eq!(files[0].sender_folder, "My Phone");
        assert_eq!(files[0].size, 5);
    }

    #[test]
    fn recent_files_respects_max_walk_entries() {
        let dir = TempDir::new().unwrap();
        for i in 0..10 {
            std::fs::write(dir.path().join(format!("f{i}.bin")), b"x").unwrap();
        }
        let files = collect_recent_files_bounded(dir.path(), 50, 4, 3);
        assert_eq!(files.len(), 3);
    }

    #[test]
    fn pending_queue_allows_multiple_invites_per_sender_and_caps_total() {
        let mut map = HashMap::new();
        assert!(enqueue_pending_invite(
            &mut map,
            sample_invite("inv-1", "PEER_A")
        ));
        assert!(enqueue_pending_invite(
            &mut map,
            sample_invite("inv-2", "peer_a")
        ));
        assert!(enqueue_pending_invite(
            &mut map,
            sample_invite("inv-3", "peer_b")
        ));
        assert_eq!(map.len(), 3);

        clear_pending_by_endpoint(&mut map, "PEER_A");
        assert_eq!(map.len(), 1);
        assert!(map.contains_key("inv-3"));

        for i in 0..MAX_PENDING_INVITES {
            let _ = enqueue_pending_invite(&mut map, sample_invite(&format!("cap-{i}"), "peer_c"));
        }
        assert_eq!(map.len(), MAX_PENDING_INVITES);
        assert!(!enqueue_pending_invite(
            &mut map,
            sample_invite("overflow", "peer_c")
        ));
    }

    #[test]
    fn receive_budget_enforces_config_and_disk_reserve() {
        assert_eq!(compute_receive_budget(1000, 200, None).unwrap(), 1000);
        assert_eq!(
            compute_receive_budget(
                1000,
                200,
                Some(DiskInfo {
                    total_bytes: 5000,
                    free_bytes: 700,
                    available_bytes: 700,
                })
            )
            .unwrap(),
            500
        );
        assert_eq!(
            compute_receive_budget(
                1000,
                200,
                Some(DiskInfo {
                    total_bytes: 5000,
                    free_bytes: 4000,
                    available_bytes: 4000,
                })
            )
            .unwrap(),
            1000
        );
        assert!(compute_receive_budget(
            1000,
            200,
            Some(DiskInfo {
                total_bytes: 5000,
                free_bytes: 200,
                available_bytes: 200,
            })
        )
        .is_err());
    }
}
