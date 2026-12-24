mod chat;
mod clipboard;
mod diagnostics;
mod history;
mod mail_watcher;
mod node_pairing;
mod persisted_settings;
mod transfer;
mod window;

#[allow(unused_imports)]
pub use engine::{
    build_relay_mode, relay_fallback_policy, DiscoveryConfigArg, RelayConfigArg,
    RelayFallbackPolicy, RelayStatusResponse, VerifyDiscoveryResponse, VerifyRelaysResponse,
};

pub use chat::*;
pub use clipboard::*;
pub use diagnostics::*;
pub use history::*;
pub use mail_watcher::*;
pub use node_pairing::*;
pub use persisted_settings::*;
pub use transfer::*;
pub use window::*;

use crate::history::{history_enabled, HistoryRecordingEmitter, TransferContext};
use crate::state::AppStateMutex;
use engine::{
    AppHandle, EventEmitter, NodeService, TransferDirection, TransferHistoryStore, TransferPeer,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::{Emitter, State};

pub(super) fn relay_fallback_event_payload(
    stage: &'static str,
    fell_back_to_public: bool,
) -> Option<&'static str> {
    fell_back_to_public.then_some(stage)
}

// Wrapper for Tauri AppHandle that implements EventEmitter
pub(super) struct TauriEventEmitter {
    pub(super) app_handle: tauri::AppHandle,
}

impl EventEmitter for TauriEventEmitter {
    fn emit_event(&self, event_name: &str) -> Result<(), String> {
        self.app_handle
            .emit(event_name, ())
            .map_err(|e| e.to_string())
    }

    fn emit_event_with_payload(&self, event_name: &str, payload: &str) -> Result<(), String> {
        self.app_handle
            .emit(event_name, payload)
            .map_err(|e| e.to_string())
    }
}

/// Builds the emitter the engine reports through, wrapping it in a history
/// recorder unless the user turned recording off.
///
/// Returns the recorder separately so cancel paths, which see no engine event,
/// can still close the row.
pub(super) fn build_emitter(
    app_handle: &tauri::AppHandle,
    history: &State<'_, Arc<TransferHistoryStore>>,
    direction: TransferDirection,
    context: TransferContext,
) -> (AppHandle, Option<Arc<HistoryRecordingEmitter>>) {
    let base: Arc<dyn engine::EventEmitter> = Arc::new(TauriEventEmitter {
        app_handle: app_handle.clone(),
    });

    let Ok(data_dir) = crate::app_paths::data_dir(app_handle) else {
        return (Some(base), None);
    };
    if !history_enabled(&data_dir) {
        return (Some(base), None);
    }

    let recorder = Arc::new(HistoryRecordingEmitter::new(
        base,
        history.inner().clone(),
        direction,
        context,
    ));
    (Some(recorder.clone()), Some(recorder))
}

/// The node service, if pairing came up. Its absence is not fatal — history
/// just records an endpoint id with no name.
#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
pub(super) async fn app_state_node(state: &State<'_, AppStateMutex>) -> Option<Arc<NodeService>> {
    state.lock().await.node.clone()
}

#[cfg(not(any(desktop, target_os = "android", target_os = "ios")))]
pub(super) async fn app_state_node(_state: &State<'_, AppStateMutex>) -> Option<Arc<NodeService>> {
    None
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
pub(super) fn require_node_arc(guard: &crate::state::AppState) -> Result<Arc<NodeService>, String> {
    guard.node.clone().ok_or_else(|| {
        guard
            .node_init_error
            .clone()
            .unwrap_or_else(|| "Device pairing is not available.".to_string())
    })
}

/// Names an endpoint id from the paired-device list. The snapshot is stored
/// alongside the id so a forgotten device keeps its name in past rows.
pub(super) fn name_peer(endpoint_id: String, node: &Option<Arc<NodeService>>) -> TransferPeer {
    let known = node
        .as_ref()
        .and_then(|node| node.list_paired().ok())
        .and_then(|devices| {
            devices
                .into_iter()
                .find(|d| d.endpoint_id.eq_ignore_ascii_case(&endpoint_id))
        });

    match known {
        Some(device) => TransferPeer {
            endpoint_id,
            display_name: Some(device.display_name),
            device_type: Some(device.device_type),
        },
        None => TransferPeer {
            endpoint_id,
            display_name: None,
            device_type: None,
        },
    }
}

/// The sender behind a ticket. Every ticket carries its origin endpoint id, so
/// this works for a pasted ticket as well as a paired invite.
pub(super) fn sender_peer_from_ticket(
    ticket: &str,
    node: &Option<Arc<NodeService>>,
) -> Option<TransferPeer> {
    use iroh_blobs::ticket::BlobTicket;
    use std::str::FromStr;

    let ticket = BlobTicket::from_str(ticket).ok()?;
    let endpoint_id = ticket.addr().id.to_string();
    Some(name_peer(endpoint_id, node))
}

/// Clones the active share's history recorder so peer attribution can happen
/// after `AppStateMutex` is released.
#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
pub(super) fn share_recorder(
    app_state: &crate::state::AppState,
) -> Option<Arc<HistoryRecordingEmitter>> {
    app_state
        .current_share
        .as_ref()
        .and_then(|share| share.recorder.clone())
}

/// Helper function to calculate total size of a file or directory
pub(super) fn get_total_size(path: &Path) -> Result<u64, String> {
    if path.is_file() {
        return std::fs::metadata(path)
            .map(|m| m.len())
            .map_err(|e| format!("Failed to read metadata for {}: {e}", path.display()));
    }

    if path.is_dir() {
        let mut total_size = 0u64;
        for entry in walkdir::WalkDir::new(path) {
            let entry = entry.map_err(|e| format!("Failed to traverse {}: {e}", path.display()))?;
            if entry.file_type().is_file() {
                let metadata = entry.metadata().map_err(|e| {
                    format!(
                        "Failed to read metadata for {}: {e}",
                        entry.path().display()
                    )
                })?;
                total_size = total_size.saturating_add(metadata.len());
            }
        }
        return Ok(total_size);
    }

    Err(format!(
        "Path is neither a file nor a directory: {}",
        path.display()
    ))
}

/// Where a row's files are now, or `None` when nothing it recorded is still
/// there. Resolved against the filesystem rather than trusted from the record:
/// a destination can be emptied, moved or deleted long after the transfer.
///
/// One surviving file is opened directly; several are shown in the deepest
/// folder that contains them, so a received directory opens itself instead of
/// everything around it.
pub(super) fn common_existing_target(
    existing: &[PathBuf],
    fallback: Option<&Path>,
) -> Option<PathBuf> {
    match existing {
        [] => None,
        [only] => Some(only.clone()),
        [first, rest @ ..] => {
            let mut common = first.parent()?.to_path_buf();
            for path in rest {
                let Some(parent) = path.parent() else {
                    return fallback.map(Path::to_path_buf);
                };
                while !parent.starts_with(&common) {
                    match common.parent() {
                        Some(up) => common = up.to_path_buf(),
                        None => return fallback.map(Path::to_path_buf),
                    }
                }
            }
            Some(common)
        }
    }
}
