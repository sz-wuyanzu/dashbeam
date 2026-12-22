use crate::features::thumbnail::generate_thumbnail;
use crate::history::{
    history_enabled, partial_store_path_for, CompletionFacts, HistoryRecordingEmitter,
    TransferContext,
};
use crate::state::{AppStateMutex, ShareHandle};
use engine::{
    build_discovery_mode, build_proxy_mode, detect_system_proxy,
    diagnose_network as engine_diagnose_network, download, fetch_metadata,
    format_proxy_mode_redacted, get_relay_status_with_proxy as engine_get_relay_status_with_proxy,
    redact_proxy_url, resolve_relay_mode_with_fallback_and_proxy, start_share_items,
    verify_discovery_with_proxy as engine_verify_discovery_with_proxy,
    verify_relays_with_proxy as engine_verify_relays_with_proxy, AddrInfoOptions, AppHandle,
    DeviceInfo, Discoverability, DiscoveryModeOption, EventEmitter, FileMetadata, FilePreviewItem,
    NearbyDevice, NetworkDiagnosticsResponse, NodeService, PairedDevice, PairedDeviceInfo,
    ProxyConfigArg, ProxyModeOption, ReceiveOptions, RelayModeOption, SendOptions, StagedStores,
    TransferDirection, TransferHistoryStore, TransferPathType, TransferPeer, TransferRecord,
    TransferStatus,
};
use std::collections::BTreeMap;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{Emitter, Manager, State};

#[allow(unused_imports)]
pub use engine::{
    build_relay_mode, relay_fallback_policy, DiscoveryConfigArg, RelayConfigArg,
    RelayFallbackPolicy, RelayStatusResponse, VerifyDiscoveryResponse, VerifyRelaysResponse,
};

fn relay_fallback_event_payload(
    stage: &'static str,
    fell_back_to_public: bool,
) -> Option<&'static str> {
    fell_back_to_public.then_some(stage)
}

/// Check which relay the app can reach, with public fallback only when selected.
#[tauri::command]
pub async fn get_relay_status(
    relay: Option<RelayConfigArg>,
    proxy: Option<ProxyConfigArg>,
) -> Result<RelayStatusResponse, String> {
    let proxy_mode = build_proxy_mode(proxy)?;
    engine_get_relay_status_with_proxy(relay, proxy_mode).await
}

/// Diagnose local proxy detection, Fake-IP TUN interference, and relay connectivity.
#[tauri::command]
pub async fn diagnose_network(
    relay: Option<RelayConfigArg>,
    discovery: Option<DiscoveryConfigArg>,
    proxy: Option<ProxyConfigArg>,
) -> Result<NetworkDiagnosticsResponse, String> {
    engine_diagnose_network(relay, discovery, proxy).await
}

// Wrapper for Tauri AppHandle that implements EventEmitter
struct TauriEventEmitter {
    app_handle: tauri::AppHandle,
}

/// Builds the emitter the engine reports through, wrapping it in a history
/// recorder unless the user turned recording off.
///
/// Returns the recorder separately so cancel paths, which see no engine event,
/// can still close the row.
fn build_emitter(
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
async fn app_state_node(state: &State<'_, AppStateMutex>) -> Option<Arc<NodeService>> {
    state.lock().await.node.clone()
}

#[cfg(not(any(desktop, target_os = "android", target_os = "ios")))]
async fn app_state_node(_state: &State<'_, AppStateMutex>) -> Option<Arc<NodeService>> {
    None
}

/// Names an endpoint id from the paired-device list. The snapshot is stored
/// alongside the id so a forgotten device keeps its name in past rows.
fn name_peer(endpoint_id: String, node: &Option<Arc<NodeService>>) -> TransferPeer {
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
fn sender_peer_from_ticket(ticket: &str, node: &Option<Arc<NodeService>>) -> Option<TransferPeer> {
    use iroh_blobs::ticket::BlobTicket;
    use std::str::FromStr;

    let ticket = BlobTicket::from_str(ticket).ok()?;
    let endpoint_id = ticket.addr().id.to_string();
    Some(name_peer(endpoint_id, node))
}

/// Attributes the active share to a device, when the UI targeted one.
fn note_share_peer(app_state: &crate::state::AppState, peer: TransferPeer) {
    if let Some(recorder) = app_state
        .current_share
        .as_ref()
        .and_then(|share| share.recorder.as_ref())
    {
        recorder.note_invited_peer(peer);
    }
}

fn path_type_from_mime(mime: Option<&str>) -> Option<TransferPathType> {
    match mime {
        Some("inode/directory") => Some(TransferPathType::Directory),
        Some(_) => Some(TransferPathType::File),
        None => None,
    }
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

/// Get file or directory size
#[tauri::command]
pub async fn get_file_size(path: String) -> Result<u64, String> {
    let path = PathBuf::from(path);

    if !path.exists() {
        return Err("Path does not exist".to_string());
    }

    tokio::task::spawn_blocking(move || get_total_size(&path))
        .await
        .map_err(|e| format!("Task join error: {}", e))?
}

#[tauri::command]
#[cfg(desktop)]
pub async fn focus_main_window(app_handle: tauri::AppHandle) -> Result<(), String> {
    if let Some(window) = app_handle.get_webview_window("main") {
        window.show().map_err(|e| e.to_string())?;
        if window.is_minimized().map_err(|e| e.to_string())? {
            window.unminimize().map_err(|e| e.to_string())?;
        }
        window.set_focus().map_err(|e| e.to_string())?;
        return Ok(());
    }

    Err("No window available to focus".to_string())
}

#[tauri::command]
pub async fn start_sharing(
    path: String,
    relay: Option<RelayConfigArg>,
    discovery: Option<DiscoveryConfigArg>,
    state: State<'_, AppStateMutex>,
    history: State<'_, Arc<TransferHistoryStore>>,
    app_handle: tauri::AppHandle,
) -> Result<String, String> {
    send_items(
        vec![path],
        relay,
        discovery,
        None,
        state,
        history,
        app_handle,
    )
    .await
}

/// New interface to start_sharing multiple items at once
#[tauri::command]
pub async fn send_items(
    paths: Vec<String>,
    relay: Option<RelayConfigArg>,
    discovery: Option<DiscoveryConfigArg>,
    proxy: Option<ProxyConfigArg>,
    state: State<'_, AppStateMutex>,
    history: State<'_, Arc<TransferHistoryStore>>,
    app_handle: tauri::AppHandle,
) -> Result<String, String> {
    // Validate input before doing any work.
    if paths.is_empty() {
        return Err("No paths provided".to_string());
    }

    let path_bufs: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();

    // Reserve slot before expensive setup to avoid concurrent start_sharing races.
    {
        let mut app_state = state.lock().await;
        if app_state.current_share.is_some() || app_state.is_share_starting {
            return Err("Already sharing a file. Please stop current share first.".to_string());
        }
        app_state.is_share_starting = true;
    }

    let start_result = async {
        // Prepare metadata outside the state mutex.
        let metadata = build_send_metadata(&path_bufs).await?;
        tracing::info!(
            first_path_stem = ?path_bufs[0].file_stem(),
            total_size = metadata.size,
            has_thumbnail = metadata.thumbnail.is_some(),
            "share metadata prepared for multiple items"
        );

        // Create send options from relay and proxy settings.
        let proxy_mode = build_proxy_mode(proxy)?;
        let (relay_mode, fell_back_to_public) =
            resolve_relay_mode_with_fallback_and_proxy(relay, proxy_mode.clone()).await?;
        let discovery_mode = build_discovery_mode(discovery)?;
        let options = SendOptions {
            relay_mode,
            discovery_mode,
            proxy_mode,
            ticket_type: AddrInfoOptions::RelayAndAddresses,
            magic_ipv4_addr: None,
            magic_ipv6_addr: None,
        };

        // Known before the first byte moves; the row opens on first pull.
        let (boxed_handle, recorder) = build_emitter(
            &app_handle,
            &history,
            TransferDirection::Send,
            TransferContext {
                root_name: metadata.file_name.clone(),
                payload_bytes: metadata.size,
                item_count: metadata.item_count,
                path_type: path_type_from_mime(metadata.mime_type.as_deref()),
                ..Default::default()
            },
        );

        // Ephemeral share — relay settings apply per session (all platforms including Android).
        let result = start_share_items(path_bufs.clone(), options, &boxed_handle, Some(metadata))
            .await
            .map_err(|error| {
                // Without this, sender-side bug reports end at connection setup.
                tracing::error!(
                    target: "dashbeam::_events::transfer::send_failed",
                    item_count = path_bufs.len(),
                    %error,
                );
                format!("Failed to start sharing: {}", error)
            })?;
        if let Some(payload) = relay_fallback_event_payload("send", fell_back_to_public) {
            // Surface the selected custom->public fallback once the share has
            // actually started with the resolved relay mode.
            let _ = app_handle.emit("relay-fell-back", payload);
        }
        if let Some(recorder) = recorder.as_ref() {
            let hash = result.hash.clone();
            recorder.update_context(|context| context.blob_hash = Some(hash));
        }
        Ok((result.ticket.clone(), path_bufs, result, recorder))
    }
    .await;

    match start_result {
        Ok((ticket, paths, result, recorder)) => {
            let mut app_state = state.lock().await;
            app_state.is_share_starting = false;

            if app_state.current_share.is_some() {
                return Err("Already sharing a file. Please stop current share first.".to_string());
            }

            // Keep full send result alive to preserve router/temp_tag lifecycle.
            let primary = paths.first().cloned().unwrap_or_else(|| PathBuf::from("."));
            app_state.current_share =
                Some(ShareHandle::new(ticket.clone(), primary, result, recorder));
            Ok(ticket)
        }
        Err(e) => {
            let mut app_state = state.lock().await;
            app_state.is_share_starting = false;
            Err(e)
        }
    }
}

async fn build_send_metadata(paths: &[PathBuf]) -> Result<FileMetadata, String> {
    if paths.is_empty() {
        return Err("No paths provided".to_string());
    }

    let total_size = {
        let paths_for_size = paths.to_vec();
        tokio::task::spawn_blocking(move || {
            let mut total = 0u64;
            for path in &paths_for_size {
                total = total.saturating_add(get_total_size(path)?);
            }
            Ok::<u64, String>(total)
        })
        .await
        .map_err(|e| format!("Task join error: {}", e))??
    };

    if paths.len() == 1 {
        let path = &paths[0];
        let file_name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();

        let thumbnail = generate_thumbnail(path).await;
        let mime_type = if path.is_file() {
            Some(
                mime_guess::from_path(path)
                    .first_or_octet_stream()
                    .essence_str()
                    .to_string(),
            )
        } else {
            Some("inode/directory".to_string())
        };

        return Ok(FileMetadata {
            file_name,
            item_count: 1,
            size: total_size,
            thumbnail,
            mime_type,
            items: None,
        });
    }

    // For multiple items
    let first_name = paths[0]
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let preview_items = collect_preview_items(paths).await?;
    let thumbnail = preview_items.iter().find_map(|item| item.thumbnail.clone());

    Ok(FileMetadata {
        file_name: first_name,
        item_count: paths.len() as u32,
        size: total_size,
        thumbnail,
        mime_type: Some("application/x-iroh-collection".to_string()),
        items: Some(preview_items),
    })
}

/// Fetch metadata from sender by ticket, without starting file download.
#[tauri::command]
pub async fn fetch_ticket_metadata(
    ticket: String,
    relay: Option<RelayConfigArg>,
    discovery: Option<DiscoveryConfigArg>,
    proxy: Option<ProxyConfigArg>,
) -> Result<FileMetadata, String> {
    let ticket_len = ticket.len();
    tracing::info!(ticket_len, "fetch_ticket_metadata called");

    let proxy_mode = build_proxy_mode(proxy)?;
    let (relay_mode, _) =
        resolve_relay_mode_with_fallback_and_proxy(relay, proxy_mode.clone()).await?;
    let discovery_mode = build_discovery_mode(discovery)?;
    let options = ReceiveOptions {
        output_dir: None,
        relay_mode,
        discovery_mode,
        proxy_mode,
        magic_ipv4_addr: None,
        magic_ipv6_addr: None,
    };

    match fetch_metadata(ticket, options).await {
        Ok(metadata) => {
            tracing::info!(
                file_name_len = metadata.file_name.len(),
                size = metadata.size,
                has_thumbnail = metadata.thumbnail.is_some(),
                "fetch_ticket_metadata succeeded"
            );
            Ok(metadata)
        }
        Err(e) => Err(format!("Failed to fetch metadata: {}", e)),
    }
}

/// Stop the current sharing session
#[tauri::command]
pub async fn stop_sharing(state: State<'_, AppStateMutex>) -> Result<(), String> {
    let mut app_state = state.lock().await;

    if let Some(mut share) = app_state.current_share.take() {
        if let Some(recorder) = share.recorder.as_ref() {
            // No-op if a terminal event already closed the row.
            recorder.finalize(TransferStatus::Cancelled, CompletionFacts::default(), None);
        }
        share.stop().await?;

        #[cfg(target_os = "android")]
        let _ = std::fs::remove_dir_all(&share._path);
    }

    Ok(())
}

/// Metadata passed from `useReceiver` when receiving a paired chat attachment invite.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReceiveChatSync {
    pub peer_endpoint_id: String,
    pub message_id: String,
    pub kind: engine::ChatMessageKind,
    pub name: String,
    #[serde(default)]
    pub item_count: u32,
    #[serde(default)]
    pub total_bytes: u64,
    #[serde(default)]
    pub thumbnail_data_url: Option<String>,
    #[serde(default)]
    pub mark_read: bool,
    #[serde(default)]
    pub group_id: Option<String>,
    #[serde(default)]
    pub group_name: Option<String>,
}

/// Receive a file using a ticket
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn receive_file(
    ticket: String,
    output_path: String,
    tree_uri: Option<String>,
    tree_display_path: Option<String>,
    sub_folder: Option<String>,
    chat_sync: Option<ReceiveChatSync>,
    relay: Option<RelayConfigArg>,
    discovery: Option<DiscoveryConfigArg>,
    proxy: Option<ProxyConfigArg>,
    state: State<'_, AppStateMutex>,
    history: State<'_, Arc<TransferHistoryStore>>,
    staged: State<'_, Arc<StagedStores>>,
    chat_store: State<'_, Arc<engine::ChatStore>>,
    app_handle: tauri::AppHandle,
) -> Result<String, String> {
    use iroh_blobs::ticket::BlobTicket;
    use std::str::FromStr;

    // Derive the content hash so we can manage partial store lifecycle. Parsed
    // up front because the folder sanitizer also needs a per-peer fallback, and
    // the sender's endpoint id rides in the same ticket.
    let incoming_hash = BlobTicket::from_str(&ticket)
        .ok()
        .map(|t| t.hash().to_hex().to_string());
    let folder_fallback = BlobTicket::from_str(&ticket)
        .ok()
        .map(|t| t.addr().id.to_string().chars().take(12).collect::<String>())
        .unwrap_or_else(|| "Device".to_string());

    // Auto-accepted transfers file themselves under the sender's name. The name
    // is chosen by the peer, so it must be sanitized before it becomes a path
    // component — see `sanitize_folder_name`.
    let sanitized_sub_folder = sub_folder
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| engine::sanitize_folder_name(name, &folder_fallback));

    #[cfg(target_os = "android")]
    let (output_dir, export_root) = {
        let _ = &output_path;
        resolve_android_receive_dirs(&app_handle, sanitized_sub_folder.as_deref())?
    };
    #[cfg(not(target_os = "android"))]
    let output_dir =
        resolve_receive_output_dir(&app_handle, output_path, sanitized_sub_folder.as_deref())?;
    let proxy_mode = build_proxy_mode(proxy)?;
    let (relay_mode, fell_back_to_public) =
        resolve_relay_mode_with_fallback_and_proxy(relay, proxy_mode.clone()).await?;
    let discovery_mode = build_discovery_mode(discovery)?;
    let options = ReceiveOptions {
        output_dir: Some(output_dir.clone()),
        relay_mode,
        discovery_mode,
        proxy_mode,
        magic_ipv4_addr: None,
        magic_ipv6_addr: None,
    };

    // Where this receive stages its partial store: inside the destination
    // folder on desktop, the temp dir on Android.
    let store_path = incoming_hash
        .as_deref()
        .map(|hash| partial_store_path_for(hash, &output_dir));

    // If a previous cancel left a partial store this receive will not reuse
    // (a different hash, or the same one bound for another folder), delete it
    // now. Only act when we know the new hash; if the ticket is unparseable,
    // leave the stale entry intact so the next valid attempt can still clean it up.
    if let (Some(new_hash), Some(new_store)) = (incoming_hash.as_deref(), store_path.as_deref()) {
        let stale = state.lock().await.last_cancelled_recv.take();
        if let Some((stale_hash, stale_output_dir)) = stale {
            let mut stale_dirs = vec![partial_store_path_for(&stale_hash, &stale_output_dir)];
            // The temp dir holds it instead when the destination could not
            // host a store; a retry of the same hash falls back there again.
            if stale_hash != new_hash {
                stale_dirs.push(engine::storage::temp_recv_store_dir(&stale_hash));
            }
            for stale_dir in stale_dirs {
                if stale_dir == new_store || !stale_dir.exists() {
                    continue;
                }
                if let Err(e) = tokio::fs::remove_dir_all(&stale_dir).await {
                    tracing::warn!("Failed to remove stale partial recv store: {}", e);
                } else {
                    tracing::info!("Removed stale partial recv store for hash {}", stale_hash);
                    let _ = staged.forget(&stale_dir);
                }
            }
        }
    }

    // Recorded before the download writes anything, so a crash still leaves
    // the launch sweep a pointer to a store outside the temp dir.
    if let Some(store) = store_path.as_deref() {
        if let Err(e) = staged.remember(store, &engine::storage::temp_dir()) {
            tracing::warn!("could not record staged recv store: {e:#}");
        }
    }

    // The sender's endpoint id rides in the ticket, so the peer is known before
    // the connection exists. `resumable_store_path` is set at open, not finalize
    // — a crash never reaches finalize, stranding the partial store.
    let node_arc = app_state_node(&state).await;
    let sender_peer = sender_peer_from_ticket(&ticket, &node_arc);
    let chat_sender_name = chat_sync
        .as_ref()
        .and_then(|sync| name_peer(sync.peer_endpoint_id.clone(), &node_arc).display_name)
        .unwrap_or_default();
    // Android receives into app-private staging and only learns where the files
    // really land when the export finishes, so the row stays silent until
    // `note_destination` fills it in. Recording staging here would leave every
    // failed export pointing at a path no file manager can reach.
    #[cfg(target_os = "android")]
    let recorded_save_path: Option<String> = None;
    #[cfg(not(target_os = "android"))]
    let recorded_save_path = Some(output_dir.to_string_lossy().to_string());
    let (boxed_handle, recorder) = build_emitter(
        &app_handle,
        &history,
        TransferDirection::Receive,
        TransferContext {
            blob_hash: incoming_hash.clone(),
            save_path: recorded_save_path,
            resumable_store_path: store_path
                .as_deref()
                .map(|path| path.to_string_lossy().to_string()),
            peer: sender_peer,
            ..Default::default()
        },
    );

    if let Some(payload) = relay_fallback_event_payload("receive", fell_back_to_public) {
        let _ = app_handle.emit("relay-fell-back", payload);
    }

    // Create a cancel channel and generation-checked slot guard so `cancel_receive`
    // can wait for unwinding and a late cleanup never clears a newer receive.
    let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();
    let (done_tx, done_rx) = tokio::sync::watch::channel(false);
    let receive_id = {
        let mut app_state = state.lock().await;
        if app_state.current_receive_id.is_some() {
            return Err(
                "Already receiving a file. Wait for the current download to finish.".to_string(),
            );
        }
        app_state.receive_seq = app_state.receive_seq.wrapping_add(1).max(1);
        let id = app_state.receive_seq;
        app_state.current_receive_id = Some(id);
        app_state.current_receive_cancel = Some(cancel_tx);
        app_state.current_receive_done = Some(done_rx);
        app_state.current_receive_hash = incoming_hash.clone();
        id
    };
    let receive_guard = ReceiveSlotGuard::new(state.inner().clone(), receive_id, done_tx);

    if let Some(sync) = chat_sync.as_ref() {
        sync_received_chat_attachment(
            &app_handle,
            &chat_store,
            node_arc.as_deref(),
            &chat_sender_name,
            sync,
            engine::ChatDeliveryStatus::Sending,
            None,
            Vec::new(),
            sync.total_bytes,
            sync.thumbnail_data_url.clone(),
            false,
        );
    }

    let result = download(ticket, options, boxed_handle, cancel_rx).await;

    // Update state based on outcome.
    if result.is_err() {
        let mut app_state = state.lock().await;
        // Success deletes the store automatically (armed guard). A cancel or
        // a network error keeps the partial for same-session retry, so record
        // it for the next receive to decide whether to delete it.
        app_state.last_cancelled_recv = incoming_hash.map(|hash| (hash, output_dir.clone()));
    }
    receive_guard.finish().await;
    if result.is_ok() {
        if let Some(store) = store_path.as_deref() {
            let _ = staged.forget(store);
        }
    }

    if let Some(recorder) = recorder.as_ref() {
        match &result {
            // Success already closed the row from `receive-completed`.
            Ok(_) => {}
            Err(e) if e.to_string() == "cancelled" => {
                recorder.finalize(TransferStatus::Cancelled, CompletionFacts::default(), None)
            }
            Err(e) => recorder.finalize(
                TransferStatus::Failed,
                CompletionFacts::default(),
                Some(e.to_string()),
            ),
        }
    }

    match result {
        Ok(r) => {
            // Generate a thumbnail from the staged/saved image before Android moves it out of staging.
            let pre_export_thumb = if chat_sync.as_ref().is_some_and(|sync| {
                sync.kind == engine::ChatMessageKind::Image
                    && sync.thumbnail_data_url.is_none()
                    && r.saved_paths.len() == 1
            }) {
                generate_chat_image_data_url(&r.saved_paths[0])
            } else {
                None
            };
            let local_bytes: u64 = r
                .saved_paths
                .iter()
                .map(|p| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0))
                .sum();

            #[cfg(target_os = "android")]
            let android_saved_paths: Vec<String> = {
                let destination = match finalize_android_receive(
                    &app_handle,
                    AndroidExport {
                        root: &export_root,
                        files_dir: &output_dir,
                        tree_uri: tree_uri.as_deref(),
                        tree_display_path: tree_display_path.as_deref(),
                    },
                ) {
                    Ok(dest) => dest,
                    Err(err) => {
                        if let Some(sync) = chat_sync.as_ref() {
                            sync_received_chat_attachment(
                                &app_handle,
                                &chat_store,
                                node_arc.as_deref(),
                                &chat_sender_name,
                                sync,
                                engine::ChatDeliveryStatus::Failed,
                                Some(err.clone()),
                                Vec::new(),
                                sync.total_bytes,
                                sync.thumbnail_data_url.clone().or(pre_export_thumb),
                                true,
                            );
                        }
                        return Err(err);
                    }
                };
                // History opened the row against staging, which the export just
                // emptied. The subfolder is part of the answer: the exporter
                // recreates the staging tree under the destination.
                if let (Some(recorder), Some(destination)) =
                    (recorder.as_ref(), destination.as_ref())
                {
                    if !destination.display.is_empty() {
                        let display = match sanitized_sub_folder.as_deref() {
                            Some(name) => format!("{}/{name}", destination.display),
                            None => destination.display.clone(),
                        };
                        recorder.note_destination(display, destination.uri.clone());
                    }
                }
                match destination {
                    Some(dest) => {
                        if let Some(tree_uri) = dest.uri {
                            vec![tree_uri]
                        } else if dest.media_store_uris.len() == 1 {
                            let mut paths = vec![dest.media_store_uris.into_iter().next().unwrap()];
                            if !dest.display.is_empty() {
                                paths.push(dest.display);
                            }
                            paths
                        } else if !dest.display.is_empty() {
                            vec![dest.display]
                        } else {
                            dest.media_store_uris
                        }
                    }
                    None => r
                        .saved_paths
                        .iter()
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect(),
                }
            };
            #[cfg(not(target_os = "android"))]
            let _ = (tree_uri, tree_display_path);

            if let Some(sync) = chat_sync.as_ref() {
                #[cfg(target_os = "android")]
                let saved_paths = android_saved_paths;
                #[cfg(not(target_os = "android"))]
                let saved_paths: Vec<String> = r
                    .saved_paths
                    .iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect();
                let resolved_bytes = if sync.total_bytes > 0 {
                    sync.total_bytes
                } else {
                    local_bytes
                };
                let resolved_thumb = sync.thumbnail_data_url.clone().or(pre_export_thumb);
                sync_received_chat_attachment(
                    &app_handle,
                    &chat_store,
                    node_arc.as_deref(),
                    &chat_sender_name,
                    sync,
                    engine::ChatDeliveryStatus::Delivered,
                    None,
                    saved_paths,
                    resolved_bytes,
                    resolved_thumb,
                    true,
                );
            }
            Ok(r.message)
        }
        Err(e) if e.to_string() == "cancelled" => {
            if let Some(sync) = chat_sync.as_ref() {
                sync_received_chat_attachment(
                    &app_handle,
                    &chat_store,
                    node_arc.as_deref(),
                    &chat_sender_name,
                    sync,
                    engine::ChatDeliveryStatus::Failed,
                    Some("cancelled".to_string()),
                    Vec::new(),
                    sync.total_bytes,
                    sync.thumbnail_data_url.clone(),
                    true,
                );
            }
            // User-initiated cancellation — not an error from the UI's perspective.
            Err("cancelled".to_string())
        }
        Err(e) => {
            let err_str = e.to_string();
            if let Some(sync) = chat_sync.as_ref() {
                sync_received_chat_attachment(
                    &app_handle,
                    &chat_store,
                    node_arc.as_deref(),
                    &chat_sender_name,
                    sync,
                    engine::ChatDeliveryStatus::Failed,
                    Some(err_str.clone()),
                    Vec::new(),
                    sync.total_bytes,
                    sync.thumbnail_data_url.clone(),
                    true,
                );
            }
            tracing::error!("Failed to receive file: {}", err_str);
            Err(format!("Failed to receive file: {}", err_str))
        }
    }
}

/// Where an export put the files: `display` is what history shows, `uri` is the
/// SAF tree Open reopens. MediaStore has no tree — its relative path is enough
/// to raise a folder intent.
#[cfg(target_os = "android")]
struct ExportDestination {
    display: String,
    uri: Option<String>,
    media_store_uris: Vec<String>,
}

/// What an Android export needs to know. `root` and `files_dir` differ only when
/// an auto-accepted transfer filed itself under a per-device subfolder: the copy
/// walks the root so that subfolder is recreated at the destination, while a
/// failed copy leaves the files sitting in `files_dir`.
#[cfg(target_os = "android")]
struct AndroidExport<'a> {
    root: &'a Path,
    files_dir: &'a Path,
    tree_uri: Option<&'a str>,
    tree_display_path: Option<&'a str>,
}

/// Move a finished receive out of staging, bracketed by a completion event.
///
/// `receive-completed` fires before this re-copies the bytes out, so the
/// success screen is up while the destination doesn't exist yet. Emitting on
/// the way out gives the UI one signal for "the files are where they belong".
///
/// Returns the human-readable destination, or `None` when the files stayed in
/// staging — then the path recorded at open is already the truthful one.
#[cfg(target_os = "android")]
fn finalize_android_receive(
    app_handle: &tauri::AppHandle,
    export: AndroidExport<'_>,
) -> Result<Option<ExportDestination>, String> {
    let result = export_android_receive(app_handle, export);
    let _ = app_handle.emit("receive-export-finished", ());
    result
}

#[cfg(target_os = "android")]
fn export_android_receive(
    app_handle: &tauri::AppHandle,
    export: AndroidExport<'_>,
) -> Result<Option<ExportDestination>, String> {
    use tauri_plugin_native_utils::{ExportToTreeArgs, NativeUtilsExt};

    let staging_dir = export.root;
    let tree_uri = export.tree_uri.map(str::trim).filter(|uri| !uri.is_empty());

    let Some(tree_uri) = tree_uri else {
        return finalize_android_media_store_receive(app_handle, staging_dir, export.files_dir);
    };

    let export_result = app_handle.native_utils().export_to_tree(ExportToTreeArgs {
        tree_uri: tree_uri.to_string(),
        source_dir: staging_dir.to_string_lossy().into_owned(),
    });

    match export_result {
        Ok(result) => {
            tracing::info!(
                exported = result.exported_count,
                conflicts = result.conflicts.len(),
                "Exported received files to SAF tree"
            );
            if let Err(e) = std::fs::remove_dir_all(staging_dir) {
                tracing::warn!(
                    "Failed to clean staging dir after SAF export ({}): {}",
                    staging_dir.display(),
                    e
                );
            }
            let display = export
                .tree_display_path
                .map(str::trim)
                .filter(|path| !path.is_empty())
                .unwrap_or_default()
                .to_string();
            Ok(Some(ExportDestination {
                display,
                uri: Some(tree_uri.to_string()),
                media_store_uris: Vec::new(),
            }))
        }
        Err(e) => {
            tracing::warn!("SAF export failed, keeping app-private files: {e}");
            emit_receive_download_fallback(app_handle, export.files_dir, "saf");
            // Transfer itself succeeded — files remain in staging.
            Ok(None)
        }
    }
}

/// Export a finished receive into the public `Download/DashBeam` collection —
/// the zero-configuration path, no folder picked or permission prompted. Files
/// left in app-private staging can't be opened, so a failed export falls back
/// and tells the user where they ended up.
#[cfg(target_os = "android")]
fn finalize_android_media_store_receive(
    app_handle: &tauri::AppHandle,
    staging_dir: &Path,
    files_dir: &Path,
) -> Result<Option<ExportDestination>, String> {
    use tauri_plugin_native_utils::{
        ExportToMediaStoreArgs, NativeUtilsExt, MEDIA_STORE_UNSUPPORTED,
    };

    let export_result = app_handle
        .native_utils()
        .export_to_media_store(ExportToMediaStoreArgs {
            source_dir: staging_dir.to_string_lossy().into_owned(),
        });

    match export_result {
        Ok(result) => {
            tracing::info!(
                exported = result.exported_count,
                conflicts = result.conflicts.len(),
                path = %result.display_path,
                "Exported received files to the Downloads collection"
            );
            if let Err(e) = std::fs::remove_dir_all(staging_dir) {
                tracing::warn!(
                    "Failed to clean staging dir after MediaStore export ({}): {}",
                    staging_dir.display(),
                    e
                );
            }
            let payload = serde_json::json!({
                "path": result.display_path,
                "uris": result.uris,
            });
            let _ = app_handle.emit("receive-download-mediastore", payload);
            Ok(Some(ExportDestination {
                display: result.display_path,
                uri: None,
                media_store_uris: result.uris,
            }))
        }
        Err(e) => {
            let message = e.to_string();
            if message.contains(MEDIA_STORE_UNSUPPORTED) {
                tracing::info!("MediaStore unavailable on this device; keeping app-private files");
            } else {
                tracing::warn!("MediaStore export failed, keeping app-private files: {message}");
            }
            // Transfer itself succeeded — files remain in staging.
            emit_receive_download_fallback(app_handle, files_dir, "private");
            Ok(None)
        }
    }
}

#[cfg(target_os = "android")]
fn emit_receive_download_fallback(app_handle: &tauri::AppHandle, staging_dir: &Path, reason: &str) {
    let payload = serde_json::json!({
        "path": staging_dir.to_string_lossy(),
        "reason": reason,
    });
    let _ = app_handle.emit("receive-download-fallback", payload);
}

/// Android writes a receive into app-private staging and copies it out once the
/// transfer finishes. Both exporters recreate each file's path *relative to the
/// directory they are handed*, so the staging root is returned alongside the
/// write dir: exporting from the root is what lets a per-device subfolder
/// survive the copy instead of collapsing into the destination.
#[cfg(target_os = "android")]
fn resolve_android_receive_dirs(
    app_handle: &tauri::AppHandle,
    sub_folder: Option<&str>,
) -> Result<(PathBuf, PathBuf), String> {
    let root = android_staging_receive_dir(app_handle)?;
    let output_dir = match sub_folder {
        Some(name) => root.join(name),
        None => root.clone(),
    };
    Ok((output_dir, root))
}

#[cfg(not(target_os = "android"))]
fn resolve_receive_output_dir(
    app_handle: &tauri::AppHandle,
    output_path: String,
    sub_folder: Option<&str>,
) -> Result<PathBuf, String> {
    let base = PathBuf::from(output_path.trim());
    let base = if base.as_os_str().is_empty() {
        fallback_receive_dir(app_handle)?
    } else {
        base
    };
    // `ensure_dir_writable` calls `create_dir_all`, so the per-device folder
    // is created here on first use.
    let output_dir = match sub_folder {
        Some(name) => base.join(name),
        None => base,
    };

    match ensure_dir_writable(&output_dir) {
        Ok(()) => Ok(output_dir),
        Err(error) => {
            tracing::warn!(
                "Receive output dir not writable ({}): {}",
                output_dir.display(),
                error
            );
            Err("Selected download folder is not writable".to_string())
        }
    }
}

#[cfg(target_os = "android")]
fn android_staging_receive_dir(app_handle: &tauri::AppHandle) -> Result<PathBuf, String> {
    let transfer_id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let staging = crate::app_paths::data_dir(app_handle)?
        .join("downloads")
        .join(format!("recv-{transfer_id}"));
    ensure_dir_writable(&staging)
        .map_err(|e| format!("Failed to prepare staging download dir: {e}"))?;
    Ok(staging)
}

#[cfg(not(target_os = "android"))]
fn fallback_receive_dir(app_handle: &tauri::AppHandle) -> Result<PathBuf, String> {
    let fallback = crate::app_paths::data_dir(app_handle)?.join("downloads");
    ensure_dir_writable(&fallback)
        .map_err(|e| format!("Failed to prepare fallback download dir: {e}"))?;
    Ok(fallback)
}

fn ensure_dir_writable(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let probe_name = format!(
        ".sendme_write_test_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    );
    let probe_path = dir.join(probe_name);
    std::fs::write(&probe_path, b"probe")?;
    std::fs::remove_file(probe_path)?;
    Ok(())
}

/// Generation-checked guard for the active receive slot in `AppState`.
/// Clears only its own `receive_id` and signals `done_tx` on both normal
/// completion (`finish().await`) and unexpected unwind (`Drop`).
struct ReceiveSlotGuard {
    state: AppStateMutex,
    receive_id: u64,
    done_tx: Option<tokio::sync::watch::Sender<bool>>,
}

impl ReceiveSlotGuard {
    fn new(
        state: AppStateMutex,
        receive_id: u64,
        done_tx: tokio::sync::watch::Sender<bool>,
    ) -> Self {
        Self {
            state,
            receive_id,
            done_tx: Some(done_tx),
        }
    }

    fn clear_slot_if_current(app_state: &mut crate::state::AppState, receive_id: u64) {
        if app_state.current_receive_id == Some(receive_id) {
            app_state.current_receive_id = None;
            app_state.current_receive_cancel = None;
            app_state.current_receive_done = None;
            app_state.current_receive_hash = None;
        }
    }

    async fn finish(mut self) {
        {
            let mut app_state = self.state.lock().await;
            Self::clear_slot_if_current(&mut app_state, self.receive_id);
        }
        if let Some(tx) = self.done_tx.take() {
            let _ = tx.send(true);
        }
    }
}

impl Drop for ReceiveSlotGuard {
    fn drop(&mut self) {
        if let Some(tx) = self.done_tx.take() {
            let state = self.state.clone();
            let receive_id = self.receive_id;
            let cleared_sync = match state.try_lock() {
                Ok(mut app_state) => {
                    Self::clear_slot_if_current(&mut app_state, receive_id);
                    true
                }
                Err(_) => false,
            };
            if cleared_sync {
                let _ = tx.send(true);
            } else if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    let mut app_state = state.lock().await;
                    Self::clear_slot_if_current(&mut app_state, receive_id);
                    let _ = tx.send(true);
                });
            } else {
                let _ = tx.send(true);
            }
        }
    }
}

/// Pre-validate that a desktop receive destination (and optional per-sender
/// subfolder) can be created and written to before accepting an invite.
#[cfg(not(target_os = "android"))]
#[tauri::command]
pub async fn validate_receive_dir(
    app_handle: tauri::AppHandle,
    output_path: String,
    sub_folder: Option<String>,
) -> Result<String, String> {
    let sanitized_sub_folder = sub_folder
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| engine::sanitize_folder_name(name, "Device"));
    let dir =
        resolve_receive_output_dir(&app_handle, output_path, sanitized_sub_folder.as_deref())?;
    Ok(dir.to_string_lossy().to_string())
}

/// Restart the desktop app cleanly through Tauri's built-in `request_restart`,
/// triggering `RunEvent::Exit` shutdown hooks without `tauri-plugin-process`.
#[cfg(desktop)]
#[tauri::command]
pub fn relaunch_app(app_handle: tauri::AppHandle) {
    app_handle.request_restart();
}

/// Cancel the currently active receive, if any, and wait briefly for its
/// cleanup to finish so an immediate next receive does not collide with it.
/// Partial data is preserved on disk so the transfer can be resumed.
#[tauri::command]
pub async fn cancel_receive(state: State<'_, AppStateMutex>) -> Result<(), String> {
    let mut done_rx = {
        let mut app_state = state.lock().await;
        if let Some(tx) = app_state.current_receive_cancel.take() {
            // Sending () signals the download future to stop. If the receiver is
            // already gone (download finished first) this is a harmless no-op.
            let _ = tx.send(());
        }
        app_state.current_receive_done.clone()
    };
    if let Some(rx) = done_rx.as_mut() {
        let _ = tokio::time::timeout(std::time::Duration::from_secs(3), rx.wait_for(|&done| done))
            .await;
    }
    Ok(())
}

/// Get the current sharing status
#[tauri::command]
pub async fn get_sharing_status(state: State<'_, AppStateMutex>) -> Result<Option<String>, String> {
    let app_state = state.lock().await;
    Ok(app_state
        .current_share
        .as_ref()
        .map(|share| share.ticket.clone()))
}

/// Check if a path is a file or directory
#[tauri::command]
pub async fn check_path_type(path: String) -> Result<String, String> {
    let path = PathBuf::from(path);

    if !path.exists() {
        return Err("Path does not exist".to_string());
    }

    if path.is_dir() {
        Ok("directory".to_string())
    } else if path.is_file() {
        Ok("file".to_string())
    } else {
        Err("Path is neither a file nor a directory".to_string())
    }
}

#[tauri::command]
pub async fn get_paths_mime_types(paths: Vec<String>) -> Result<Vec<Option<String>>, String> {
    let result = paths
        .into_iter()
        .map(|path| {
            let path_buf = PathBuf::from(path);
            if path_buf.is_dir() {
                return Some("inode/directory".to_string());
            }
            if path_buf.is_file() {
                return Some(
                    mime_guess::from_path(path_buf)
                        .first_or_octet_stream()
                        .essence_str()
                        .to_string(),
                );
            }
            None
        })
        .collect();

    Ok(result)
}

/// Get the current transport status (whether bytes are actively being transferred)
#[tauri::command]
pub async fn get_transport_status(state: State<'_, AppStateMutex>) -> Result<bool, String> {
    let app_state = state.lock().await;
    Ok(app_state.is_transporting)
}

/// Check if there was a launch intent (file path passed via CLI)
/// Returns the path if present and clears it from state
#[tauri::command]
pub async fn check_launch_intent(
    state: State<'_, AppStateMutex>,
) -> Result<Option<String>, String> {
    let mut app_state = state.lock().await;
    Ok(app_state.launch_intent.take())
}

#[tauri::command]
pub async fn toggle_context_menu(
    enable: bool,
    #[allow(unused_variables)] allow_elevation: Option<bool>,
) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        if enable {
            crate::platform::windows::context_menu::register_context_menu()
                .map_err(|e| e.to_string())
        } else {
            crate::platform::windows::context_menu::unregister_context_menu(
                allow_elevation.unwrap_or(true),
            )
            .map_err(|e| e.to_string())
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = enable;
        Ok(())
    }
}

/// True when running the Windows no-install ZIP layout (`.portable` marker).
#[tauri::command]
pub fn is_windows_portable() -> bool {
    crate::platform::windows::portable::is_portable()
}

/// State of the debug-logging toggle. `enabled` is persisted;
/// `active_this_session` is whether the file sink was installed at launch —
/// they disagree between toggling and restarting, which drives the UI hint.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DebugLoggingState {
    pub enabled: bool,
    pub active_this_session: bool,
    pub log_dir: Option<String>,
}

fn app_config_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    crate::app_paths::config_dir(app)
}

fn app_log_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    crate::app_paths::log_dir(app)
}

#[tauri::command]
pub fn get_app_data_dir_info(
    app: tauri::AppHandle,
) -> Result<crate::app_paths::AppDataDirInfo, String> {
    if let Some(paths) = app.try_state::<Arc<crate::app_paths::AppPaths>>() {
        return paths.info();
    }
    crate::app_paths::AppPaths::resolve(&app).info()
}

#[cfg(desktop)]
#[tauri::command]
pub fn open_app_data_dir(app: tauri::AppHandle) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt as _;
    let dir = crate::app_paths::data_dir(&app)?;
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("Failed to prepare app data dir {}: {e}", dir.display()))?;
    app.opener()
        .open_path(dir.to_string_lossy().into_owned(), None::<&str>)
        .map_err(|e| format!("Failed to open app data dir {}: {e}", dir.display()))
}

#[tauri::command]
pub fn get_debug_logging(app: tauri::AppHandle) -> Result<DebugLoggingState, String> {
    let config_dir = app_config_dir(&app)?;
    Ok(DebugLoggingState {
        enabled: crate::logging::is_enabled(&config_dir),
        active_this_session: crate::logging::is_active(),
        log_dir: app_log_dir(&app)
            .ok()
            .map(|p| p.to_string_lossy().into_owned()),
    })
}

/// Takes effect next launch; the subscriber is never reconfigured while
/// running. Turning it off purges immediately, so "off" means the logs are gone
/// even if the app is never reopened.
#[tauri::command]
pub fn set_debug_logging(app: tauri::AppHandle, enabled: bool) -> Result<(), String> {
    let config_dir = app_config_dir(&app)?;
    crate::logging::set_enabled(&config_dir, enabled)
        .map_err(|e| format!("Failed to update debug logging: {e}"))?;

    if !enabled {
        if let Ok(log_dir) = app_log_dir(&app) {
            // Best-effort: the current session's file may still be open on
            // Windows, and startup pruning finishes the job.
            let _ = crate::logging::clear(&log_dir);
        }
    }

    Ok(())
}

#[tauri::command]
pub fn clear_debug_logs(app: tauri::AppHandle) -> Result<(), String> {
    let log_dir = app_log_dir(&app)?;
    crate::logging::clear(&log_dir).map_err(|e| format!("Failed to clear logs: {e}"))
}

/// Largest bundle we will write. Comfortably under GitHub's attachment limit.
const MAX_BUNDLE_BYTES: usize = 5 * 1024 * 1024;

/// Write a metadata header plus captured logs to `dest_path`. Assembled here
/// rather than in the frontend so a partly broken UI still produces a full file.
#[tauri::command]
pub async fn export_debug_bundle(
    app: tauri::AppHandle,
    dest_path: String,
    relay: Option<RelayConfigArg>,
    proxy: Option<ProxyConfigArg>,
    #[allow(unused_variables)] state: State<'_, AppStateMutex>,
) -> Result<(), String> {
    let log_dir = app_log_dir(&app)?;

    let mut out = String::new();
    out.push_str("DashBeam diagnostics\n");
    out.push_str("====================\n\n");
    out.push_str(&format!(
        "App version: {}\n",
        crate::version::get_app_version()
    ));
    // `std::env::consts::OS` gives "macos" with no version.
    out.push_str(&format!(
        "OS: {} {} ({})\n",
        tauri_plugin_os::platform(),
        tauri_plugin_os::version(),
        std::env::consts::ARCH
    ));
    out.push_str(&format!(
        "Debug logging active this session: {}\n",
        crate::logging::is_active()
    ));

    // Only the frontend knows which relay the user selected.
    match relay.as_ref() {
        Some(config) => {
            out.push_str(&format!("Relay mode: {}\n", config.mode));
            if !config.urls.iter().all(|u| u.trim().is_empty()) {
                out.push_str(&format!("Relay URLs: {}\n", config.urls.join(", ")));
            }
            if let Some(fallback) = config.fallback.as_ref() {
                out.push_str(&format!("Relay fallback: {fallback}\n"));
            }
            out.push_str(&format!(
                "Relay auth token configured: {}\n",
                config.auth_token.as_ref().is_some_and(|t| !t.is_empty())
            ));
        }
        None => out.push_str("Relay mode: unknown (not reported by the UI)\n"),
    }

    let proxy_mode = build_proxy_mode(proxy).unwrap_or_default();
    let sys_proxy = detect_system_proxy();
    out.push_str(&format!(
        "Proxy config: {} (system_http={}, system_socks={})\n",
        format_proxy_mode_redacted(&proxy_mode),
        sys_proxy
            .http_proxy_url
            .as_deref()
            .map(redact_proxy_url)
            .unwrap_or_else(|| "-".to_string()),
        sys_proxy
            .socks_only_proxy
            .as_deref()
            .map(redact_proxy_url)
            .unwrap_or_else(|| "-".to_string()),
    ));

    match engine_get_relay_status_with_proxy(relay, proxy_mode).await {
        Ok(status) => out.push_str(&format!(
            "Relay reachable: {} (kind={}, url={}, fell_back_to_public={})\n",
            status.connected,
            status.kind,
            status.url.unwrap_or_else(|| "-".to_string()),
            status.fell_back_to_public
        )),
        Err(error) => out.push_str(&format!("Relay status check failed: {error}\n")),
    }

    for (label, key) in [
        ("Session type", "XDG_SESSION_TYPE"),
        ("Wayland display", "WAYLAND_DISPLAY"),
        ("AppImage", "APPIMAGE"),
        ("Flatpak", "FLATPAK_ID"),
    ] {
        if let Ok(value) = std::env::var(key) {
            out.push_str(&format!("{label}: {value}\n"));
        }
    }

    #[cfg(any(desktop, target_os = "android", target_os = "ios"))]
    {
        let guard = state.lock().await;
        match guard.node.as_ref() {
            Some(node) => {
                let info = node.device_info();
                out.push_str(&format!("Device name: {}\n", info.display_name));
                out.push_str(&format!("Device type: {}\n", info.device_type));
                out.push_str(&format!("Device OS: {}\n", info.os));
                out.push_str(&format!("Endpoint ID: {}\n", info.endpoint_id));
            }
            None => {
                out.push_str("Device node: unavailable\n");
                if let Some(error) = guard.node_init_error.as_ref() {
                    out.push_str(&format!("Device node error: {error}\n"));
                }
            }
        }
    }

    out.push_str("\n--- logs ---\n\n");
    let remaining = MAX_BUNDLE_BYTES.saturating_sub(out.len());
    match crate::logging::read_logs(&log_dir, remaining) {
        Ok(logs) if logs.is_empty() => {
            out.push_str("(no logs captured — enable debug mode and restart)\n");
        }
        Ok(logs) => out.push_str(&logs),
        Err(error) => out.push_str(&format!("(failed to read logs: {error})\n")),
    }

    write_bundle(&app, dest_path, out)
}

/// Android's save dialog runs `ACTION_CREATE_DOCUMENT`, which creates the file
/// and hands back a `content://` URI — not a path. Writing it with `std::fs`
/// fails and leaves the 0-byte document the dialog just created.
#[allow(unused_variables)]
fn write_bundle(app: &tauri::AppHandle, dest_path: String, contents: String) -> Result<(), String> {
    #[cfg(target_os = "android")]
    if dest_path.starts_with("content://") {
        use tauri_plugin_native_utils::{NativeUtilsExt, WriteTextToUriArgs};

        return app
            .native_utils()
            .write_text_to_uri(WriteTextToUriArgs {
                uri: dest_path,
                contents,
            })
            .map_err(|e| format!("Failed to write diagnostics: {e}"));
    }

    std::fs::write(&dest_path, contents).map_err(|e| format!("Failed to write {dest_path}: {e}"))
}

/// Android cannot use the desktop updater plugin (it is `#[cfg(desktop)]`, and
/// a Play build may not update itself), so this only reports a newer release
/// and the UI hands the user to the release page.
///
/// The fetch goes through the Android plugin rather than `reqwest`: rustls
/// verifies certificates via `rustls-platform-verifier`, which needs a JVM
/// handshake this app never performs.
#[cfg(target_os = "android")]
#[tauri::command]
pub async fn check_android_update(
    app: tauri::AppHandle,
) -> Result<Option<crate::android_update::AndroidUpdate>, String> {
    use tauri_plugin_native_utils::NativeUtilsExt;

    let body = app
        .native_utils()
        .fetch_update_manifest()
        .map_err(|e| format!("Could not reach the update server: {e}"))?;

    crate::android_update::parse_manifest(&body, &crate::version::get_app_version())
}

/// Helper function to calculate total size of a file or directory
fn get_total_size(path: &Path) -> Result<u64, String> {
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

fn dedup_name(name: &str, seen: &mut BTreeMap<String, usize>) -> String {
    match seen.get_mut(name) {
        Some(count) => {
            *count += 1;
            format!("{} ({})", name, count)
        }
        None => {
            seen.insert(name.to_string(), 1);
            name.to_string()
        }
    }
}

async fn collect_preview_items(paths: &[PathBuf]) -> Result<Vec<FilePreviewItem>, String> {
    let mut items = Vec::with_capacity(paths.len());
    let mut seen_names = BTreeMap::new();

    for path in paths {
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .unwrap_or("item")
            .to_string();
        let final_name = dedup_name(&file_name, &mut seen_names);
        let size = get_total_size(path)?;
        let mime_type = if path.is_dir() {
            Some("inode/directory".to_string())
        } else {
            Some(
                mime_guess::from_path(path)
                    .first_or_octet_stream()
                    .essence_str()
                    .to_string(),
            )
        };
        let thumbnail = if path.is_file() {
            generate_thumbnail(path).await
        } else {
            None
        };
        items.push(FilePreviewItem {
            file_name: final_name,
            size,
            thumbnail,
            mime_type,
        });
    }

    items.sort_by(|a, b| a.file_name.cmp(&b.file_name));

    Ok(items)
}

/// Verify connectivity to configured relay servers.
#[tauri::command]
pub async fn verify_relays(
    relay: RelayConfigArg,
    proxy: Option<ProxyConfigArg>,
) -> Result<VerifyRelaysResponse, String> {
    let proxy_mode = build_proxy_mode(proxy)?;
    engine_verify_relays_with_proxy(relay, proxy_mode).await
}

/// Verify reachability of a custom self-hosted discovery (pkarr) server.
#[tauri::command]
pub async fn verify_discovery(
    discovery: DiscoveryConfigArg,
    proxy: Option<ProxyConfigArg>,
) -> Result<VerifyDiscoveryResponse, String> {
    let proxy_mode = build_proxy_mode(proxy)?;
    engine_verify_discovery_with_proxy(discovery, proxy_mode).await
}

/// Reads `discoverability` out of the raw `settings.json` the frontend's
/// `useAppSettingStore` writes (zustand `persist` envelope under
/// `app_settings`). `None` when missing or malformed — callers default.
#[cfg(any(desktop, target_os = "android", target_os = "ios", test))]
fn parse_persisted_discoverability(raw: &str) -> Option<Discoverability> {
    let file: serde_json::Value = serde_json::from_str(raw).ok()?;
    let envelope: serde_json::Value =
        serde_json::from_str(file.get("app_settings")?.as_str()?).ok()?;
    serde_json::from_value(envelope.get("state")?.get("discoverability")?.clone()).ok()
}

/// iOS drops the raw multicast socket mDNS uses unless the app holds the
/// Apple-approved com.apple.developer.networking.multicast entitlement, so
/// Nearby stays off there whatever was persisted or requested. The frontend
/// hides it to match (`IS_NEARBY_CAPABLE`).
#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
fn effective_discoverability(setting: Discoverability) -> Discoverability {
    if cfg!(target_os = "ios") {
        Discoverability::Off
    } else {
        setting
    }
}

/// Reads the persisted discoverability choice before `NodeService::start`, so
/// an `Off` install never registers mDNS even briefly (`DeviceNodeSync`
/// re-applies it once the webview loads).
///
/// A raw file read, not `StoreExt::store`: loading the store Rust-side would
/// register it without the frontend's `LazyStore` options, and the plugin
/// reuses whichever instance registered first.
#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
fn load_persisted_discoverability(app_handle: &tauri::AppHandle) -> Discoverability {
    let Ok(data_dir) = crate::app_paths::data_dir(app_handle) else {
        return Discoverability::default();
    };
    let Ok(raw) = std::fs::read_to_string(data_dir.join("settings.json")) else {
        return Discoverability::default();
    };
    parse_persisted_discoverability(&raw).unwrap_or_default()
}

/// Reads `minimizeToTray` out of `settings.json` — same envelope and same
/// raw-read reasoning as `parse_persisted_discoverability`.
#[cfg(any(desktop, test))]
fn parse_persisted_minimize_to_tray(raw: &str) -> Option<bool> {
    let file: serde_json::Value = serde_json::from_str(raw).ok()?;
    let envelope: serde_json::Value =
        serde_json::from_str(file.get("app_settings")?.as_str()?).ok()?;
    envelope.get("state")?.get("minimizeToTray")?.as_bool()
}

/// The "keep running in the background" choice, read before the first window
/// close. Defaults to `true` — every existing install already closes to tray.
#[cfg(desktop)]
pub fn load_persisted_minimize_to_tray(app_handle: &tauri::AppHandle) -> bool {
    let Ok(data_dir) = crate::app_paths::data_dir(app_handle) else {
        return true;
    };
    let Ok(raw) = std::fs::read_to_string(data_dir.join("settings.json")) else {
        return true;
    };
    parse_persisted_minimize_to_tray(&raw).unwrap_or(true)
}

/// Reads `floatingBallEnabled`, `floatingBallMode`, and `floatingBallPrivacy`
/// out of `settings.json` before WebView hydration so the desktop floating ball
/// launches immediately in its persisted configuration without flashing.
#[cfg(desktop)]
fn parse_persisted_floating_ball_config(
    raw: &str,
) -> Option<crate::floating_ball::FloatingBallConfigInput> {
    let file: serde_json::Value = serde_json::from_str(raw).ok()?;
    let envelope: serde_json::Value =
        serde_json::from_str(file.get("app_settings")?.as_str()?).ok()?;
    let state = envelope.get("state")?.as_object()?;
    let defaults = crate::floating_ball::FloatingBallConfigInput::default();
    let enabled = state
        .get("floatingBallEnabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(defaults.enabled);
    let mode = state
        .get("floatingBallMode")
        .and_then(|v| v.as_str())
        .and_then(crate::floating_ball::FloatingBallMode::from_setting_str)
        .unwrap_or(defaults.mode);
    let privacy = state
        .get("floatingBallPrivacy")
        .and_then(|v| v.as_bool())
        .unwrap_or(defaults.privacy);
    Some(crate::floating_ball::FloatingBallConfigInput {
        enabled,
        mode,
        privacy,
    })
}

#[cfg(desktop)]
pub fn load_persisted_floating_ball_config(
    app_handle: &tauri::AppHandle,
) -> crate::floating_ball::FloatingBallConfigInput {
    let Ok(data_dir) = crate::app_paths::data_dir(app_handle) else {
        return Default::default();
    };
    let Ok(raw) = std::fs::read_to_string(data_dir.join("settings.json")) else {
        return Default::default();
    };
    parse_persisted_floating_ball_config(&raw).unwrap_or_default()
}

/// Reads `proxyMode` and `proxyUrl` out of `settings.json` — same envelope
/// as `parse_persisted_discoverability`.
#[cfg(any(desktop, target_os = "android", target_os = "ios", test))]
fn parse_persisted_proxy(raw: &str) -> Option<ProxyConfigArg> {
    let file: serde_json::Value = serde_json::from_str(raw).ok()?;
    let envelope: serde_json::Value =
        serde_json::from_str(file.get("app_settings")?.as_str()?).ok()?;
    let state = envelope.get("state")?;
    let mode = state.get("proxyMode")?.as_str()?.to_string();
    let url = state
        .get("proxyUrl")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    Some(ProxyConfigArg { mode, url })
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
fn load_persisted_proxy(app_handle: &tauri::AppHandle) -> ProxyModeOption {
    let Ok(data_dir) = crate::app_paths::data_dir(app_handle) else {
        return ProxyModeOption::System;
    };
    let Ok(raw) = std::fs::read_to_string(data_dir.join("settings.json")) else {
        return ProxyModeOption::System;
    };
    parse_persisted_proxy(&raw)
        .and_then(|arg| build_proxy_mode(Some(arg)).ok())
        .unwrap_or(ProxyModeOption::System)
}

/// Reads `relayMode`, `relayUrls`, `relayAuthToken`, and `relayFallback` out of
/// `settings.json` so `init_node_service` respects custom/disabled relays before
/// ever opening a connection to the public relay pool.
#[cfg(any(desktop, target_os = "android", target_os = "ios", test))]
fn parse_persisted_relay(raw: &str) -> Option<RelayConfigArg> {
    let file: serde_json::Value = serde_json::from_str(raw).ok()?;
    let envelope: serde_json::Value =
        serde_json::from_str(file.get("app_settings")?.as_str()?).ok()?;
    let state = envelope.get("state")?;
    let mode = state
        .get("relayMode")?
        .as_str()?
        .trim()
        .to_ascii_lowercase();
    let fallback = state
        .get("relayFallback")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    match mode.as_str() {
        "default" | "disabled" => Some(RelayConfigArg {
            mode,
            urls: Vec::new(),
            auth_token: None,
            fallback,
        }),
        "custom" => {
            let urls: Vec<String> = state
                .get("relayUrls")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let auth_token = state
                .get("relayAuthToken")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            Some(RelayConfigArg {
                mode,
                urls,
                auth_token,
                fallback,
            })
        }
        _ => None,
    }
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
fn load_persisted_relay(app_handle: &tauri::AppHandle) -> Option<RelayConfigArg> {
    let data_dir = crate::app_paths::data_dir(app_handle).ok()?;
    let raw = std::fs::read_to_string(data_dir.join("settings.json")).ok()?;
    parse_persisted_relay(&raw)
}

/// Resolves the relay mode for cold-start `init_node_service`:
/// - `disabled` and `default` apply directly without touching the network.
/// - `custom` + `strict` binds directly to the custom relay (never falls back to
///   public relays and never blocks startup or bricks `NodeService` if the custom
///   relay is transiently offline).
/// - `custom` + `public` probes the custom relay and falls back to public when
///   unreachable.
#[cfg(any(desktop, target_os = "android", target_os = "ios", test))]
async fn resolve_startup_relay_mode(
    persisted: Option<RelayConfigArg>,
    proxy_mode: &ProxyModeOption,
) -> RelayModeOption {
    let Some(arg) = persisted else {
        return RelayModeOption::Default;
    };

    match arg.mode.as_str() {
        "disabled" => RelayModeOption::Disabled,
        "default" => RelayModeOption::Default,
        "custom" => {
            if arg.urls.is_empty() {
                return RelayModeOption::Default;
            }
            let fallback = relay_fallback_policy(&arg).unwrap_or(RelayFallbackPolicy::Strict);
            match fallback {
                RelayFallbackPolicy::Public => {
                    match resolve_relay_mode_with_fallback_and_proxy(Some(arg), proxy_mode.clone())
                        .await
                    {
                        Ok((mode, _)) => mode,
                        Err(error) => {
                            tracing::warn!(
                                %error,
                                "persisted custom relay (public fallback) invalid at startup; using default"
                            );
                            RelayModeOption::Default
                        }
                    }
                }
                RelayFallbackPolicy::Strict => match build_relay_mode(Some(arg)) {
                    Ok(mode) => mode,
                    Err(error) => {
                        tracing::warn!(
                            %error,
                            "persisted strict custom relay invalid at startup; disabling relay instead of using public"
                        );
                        RelayModeOption::Disabled
                    }
                },
            }
        }
        _ => RelayModeOption::Default,
    }
}

/// Reads `discoveryMode`, `pkarrRelayUrl`, and `dnsOrigin` out of `settings.json`
/// so `init_node_service` respects custom discovery before binding the node.
#[cfg(any(desktop, target_os = "android", target_os = "ios", test))]
fn parse_persisted_discovery(raw: &str) -> Option<DiscoveryConfigArg> {
    let file: serde_json::Value = serde_json::from_str(raw).ok()?;
    let envelope: serde_json::Value =
        serde_json::from_str(file.get("app_settings")?.as_str()?).ok()?;
    let state = envelope.get("state")?;
    let mode = state
        .get("discoveryMode")?
        .as_str()?
        .trim()
        .to_ascii_lowercase();

    match mode.as_str() {
        "default" => Some(DiscoveryConfigArg {
            mode,
            pkarr_relay_url: None,
            dns_origin: None,
        }),
        "custom" => {
            let pkarr_relay_url = state
                .get("pkarrRelayUrl")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)?;
            let dns_origin = state
                .get("dnsOrigin")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            Some(DiscoveryConfigArg {
                mode,
                pkarr_relay_url: Some(pkarr_relay_url),
                dns_origin,
            })
        }
        _ => None,
    }
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
fn load_persisted_discovery(app_handle: &tauri::AppHandle) -> Option<DiscoveryConfigArg> {
    let data_dir = crate::app_paths::data_dir(app_handle).ok()?;
    let raw = std::fs::read_to_string(data_dir.join("settings.json")).ok()?;
    parse_persisted_discovery(&raw)
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
pub async fn init_node_service(app_handle: tauri::AppHandle) -> Result<(), String> {
    let data_dir = crate::app_paths::data_dir(&app_handle)?;

    let proxy_mode = load_persisted_proxy(&app_handle);
    let relay_mode =
        resolve_startup_relay_mode(load_persisted_relay(&app_handle), &proxy_mode).await;
    let relay_mode: iroh::endpoint::RelayMode = relay_mode.into();
    let discovery_mode = match build_discovery_mode(load_persisted_discovery(&app_handle)) {
        Ok(mode) => mode,
        Err(error) => {
            tracing::warn!(
                %error,
                "persisted discovery config invalid at startup; using default"
            );
            DiscoveryModeOption::Default
        }
    };
    let discoverability = effective_discoverability(load_persisted_discoverability(&app_handle));

    let emitter = Arc::new(TauriEventEmitter {
        app_handle: app_handle.clone(),
    });
    let boxed_handle: AppHandle = Some(emitter);
    let chat_store = app_handle
        .try_state::<Arc<engine::ChatStore>>()
        .map(|s| s.inner().clone())
        .unwrap_or_else(|| Arc::new(engine::ChatStore::new(&data_dir)));
    let node = NodeService::start_with_proxy_and_chat_store(
        &data_dir,
        relay_mode,
        discovery_mode,
        proxy_mode,
        discoverability,
        boxed_handle,
        chat_store,
    )
    .await
    .map_err(|e| format!("Failed to start device node: {e}"))?;
    let state = app_handle.state::<AppStateMutex>();
    {
        let mut guard = state.lock().await;
        guard.node = Some(Arc::new(node));
        guard.node_init_error = None;
    }

    // Scoped above so the lock is released first: `refresh` takes it again.
    #[cfg(target_os = "android")]
    {
        let state = state.inner().clone();
        crate::presence_service::refresh(&app_handle, &state).await;
    }

    Ok(())
}

#[derive(serde::Serialize)]
pub struct NodeStatusResponse {
    pub status: String,
    pub reason: Option<String>,
    /// When status is ready: whether the home relay / network path is warmed up.
    #[serde(default)]
    pub network_ready: bool,
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
fn node_status_from_state(guard: &crate::state::AppState) -> NodeStatusResponse {
    if let Some(node) = &guard.node {
        return NodeStatusResponse {
            status: "ready".to_string(),
            reason: None,
            network_ready: node.is_network_ready(),
        };
    }
    // Init still in flight: distinguish from a hard failure so the UI keeps waiting.
    if guard.node_init_error.is_none() {
        return NodeStatusResponse {
            status: "starting".to_string(),
            reason: None,
            network_ready: false,
        };
    }
    NodeStatusResponse {
        status: "unavailable".to_string(),
        reason: guard.node_init_error.clone(),
        network_ready: false,
    }
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn get_node_status(
    state: State<'_, AppStateMutex>,
) -> Result<NodeStatusResponse, String> {
    let guard = state.lock().await;
    let status = node_status_from_state(&guard);

    Ok(status)
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn reconfigure_node_relay(
    relay: Option<RelayConfigArg>,
    discovery: Option<DiscoveryConfigArg>,
    proxy: Option<ProxyConfigArg>,
    state: State<'_, AppStateMutex>,
) -> Result<(), String> {
    // Captured before `relay` is consumed, so the log can say what was asked for.
    let relay_mode_label = relay
        .as_ref()
        .map(|r| r.mode.clone())
        .unwrap_or_else(|| "default".to_string());
    let relay_urls_label = relay
        .as_ref()
        .map(|r| r.urls.join(", "))
        .unwrap_or_default();

    let proxy_mode = build_proxy_mode(proxy)?;
    let (relay_mode, _) =
        resolve_relay_mode_with_fallback_and_proxy(relay, proxy_mode.clone()).await?;
    let relay_mode: iroh::endpoint::RelayMode = relay_mode.into();
    let discovery_mode = build_discovery_mode(discovery)?;

    let node = {
        let guard = state.lock().await;
        if guard.current_share.is_some() || guard.is_share_starting {
            return Err(
                "Stop sharing before changing network settings for paired devices.".to_string(),
            );
        }
        guard
            .node
            .clone()
            .ok_or_else(|| "Device pairing is not available on this device.".to_string())?
    };

    // Without this the log shows the endpoint suddenly re-homing with no explanation.
    tracing::debug!(
        target: "dashbeam::_events::relay::reconfigure",
        mode = %relay_mode_label,
        urls = %relay_urls_label,
        "relay/discovery/proxy settings changed"
    );

    node.reconfigure_network_with_proxy(relay_mode, discovery_mode, proxy_mode)
        .await
        .map_err(|error| {
            tracing::error!(
                target: "dashbeam::_events::relay::reconfigure_failed",
                mode = %relay_mode_label,
                %error,
            );
            format!("Failed to update device network settings: {error}")
        })?;

    Ok(())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn get_device_info(state: State<'_, AppStateMutex>) -> Result<DeviceInfo, String> {
    let guard = state.lock().await;
    let node = guard.node.as_ref().ok_or_else(|| {
        guard
            .node_init_error
            .clone()
            .unwrap_or_else(|| "Device pairing is not available.".to_string())
    })?;
    let info = node.device_info();

    Ok(info)
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn set_device_display_name(
    display_name: String,
    state: State<'_, AppStateMutex>,
) -> Result<DeviceInfo, String> {
    let guard = state.lock().await;
    let node = require_node(&guard)?;
    let info = node
        .set_device_display_name(&display_name)
        .map_err(|e| e.to_string())?;

    Ok(info)
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn set_device_avatar(
    image_base64: String,
    state: State<'_, AppStateMutex>,
) -> Result<DeviceInfo, String> {
    let bytes = engine::decode_avatar_base64(&image_base64).map_err(|e| e.to_string())?;
    let guard = state.lock().await;
    let node = require_node(&guard)?;
    let info = node.set_device_avatar(&bytes).map_err(|e| e.to_string())?;

    Ok(info)
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn clear_device_avatar(state: State<'_, AppStateMutex>) -> Result<DeviceInfo, String> {
    let guard = state.lock().await;
    let node = require_node(&guard)?;
    let info = node.clear_device_avatar().map_err(|e| e.to_string())?;

    Ok(info)
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn get_avatar_data_url(
    endpoint_id: String,
    state: State<'_, AppStateMutex>,
) -> Result<Option<String>, String> {
    let guard = state.lock().await;
    let node = require_node(&guard)?;
    node.get_avatar_data_url(&endpoint_id)
        .map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn get_all_avatars(
    state: State<'_, AppStateMutex>,
) -> Result<std::collections::HashMap<String, String>, String> {
    let guard = state.lock().await;
    let node = require_node(&guard)?;
    node.get_all_avatar_data_urls().map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn rename_paired_device(
    endpoint_id: String,
    display_name: String,
    state: State<'_, AppStateMutex>,
) -> Result<PairedDevice, String> {
    let guard = state.lock().await;
    let node = require_node(&guard)?;
    let device = node
        .rename_paired(&endpoint_id, &display_name)
        .map_err(|e| e.to_string())?;

    Ok(device)
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn clear_paired_device_alias(
    endpoint_id: String,
    state: State<'_, AppStateMutex>,
) -> Result<PairedDeviceInfo, String> {
    let guard = state.lock().await;
    let node = require_node(&guard)?;
    let device = node
        .clear_paired_alias(&endpoint_id)
        .map_err(|e| e.to_string())?;

    Ok(device)
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn trust_paired_device(
    endpoint_id: String,
    trust: bool,
    state: State<'_, AppStateMutex>,
) -> Result<PairedDeviceInfo, String> {
    let guard = state.lock().await;
    let node = require_node(&guard)?;
    let device = node
        .trust_paired(&endpoint_id, trust)
        .map_err(|e| e.to_string())?;

    Ok(device)
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
fn require_node(guard: &crate::state::AppState) -> Result<&NodeService, String> {
    guard.node.as_deref().ok_or_else(|| {
        guard
            .node_init_error
            .clone()
            .unwrap_or_else(|| "Device pairing is not available.".to_string())
    })
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
fn require_node_arc(guard: &crate::state::AppState) -> Result<Arc<NodeService>, String> {
    guard.node.clone().ok_or_else(|| {
        guard
            .node_init_error
            .clone()
            .unwrap_or_else(|| "Device pairing is not available.".to_string())
    })
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn get_pairing_ticket(state: State<'_, AppStateMutex>) -> Result<String, String> {
    let node = {
        let guard = state.lock().await;
        require_node_arc(&guard)?
    };
    node.pairing_ticket().map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn start_pairing_host(
    ttl_secs: Option<u64>,
    state: State<'_, AppStateMutex>,
) -> Result<String, String> {
    let node = {
        let guard = state.lock().await;
        require_node_arc(&guard)?
    };
    let ticket = node
        .start_pairing_host(ttl_secs)
        .await
        .map_err(|e| e.to_string())?;

    Ok(ticket)
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn stop_pairing_host(state: State<'_, AppStateMutex>) -> Result<(), String> {
    let node = {
        let guard = state.lock().await;
        guard.node.clone()
    };
    if let Some(node) = node {
        node.stop_pairing_host().await;
    }

    Ok(())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn join_pairing(ticket: String, state: State<'_, AppStateMutex>) -> Result<(), String> {
    let node = {
        let guard = state.lock().await;
        require_node_arc(&guard)?
    };
    node.join_pairing(&ticket)
        .await
        .map_err(|e| e.to_string())?;

    Ok(())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn list_paired_devices(
    state: State<'_, AppStateMutex>,
) -> Result<Vec<PairedDeviceInfo>, String> {
    let node = {
        let guard = state.lock().await;
        require_node_arc(&guard)?
    };
    let devices = node.list_paired().map_err(|e| e.to_string())?;

    Ok(devices)
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn forget_paired_device(
    endpoint_id: String,
    state: State<'_, AppStateMutex>,
    #[allow(unused_variables)] app_handle: tauri::AppHandle,
) -> Result<(), String> {
    let node = {
        let guard = state.lock().await;
        require_node_arc(&guard)?
    };
    node.forget_paired(&endpoint_id)
        .await
        .map_err(|e| e.to_string())?;

    // A local forget emits no `device-unpaired` (only a remote one does), so
    // the listener in `lib.rs` would not see this — refresh explicitly.
    #[cfg(target_os = "android")]
    {
        let state = state.inner().clone();
        crate::presence_service::refresh(&app_handle, &state).await;
    }

    Ok(())
}

#[derive(serde::Serialize)]
pub struct InviteDelivered {
    pub delivered: bool,
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn invite_paired_device(
    endpoint_id: String,
    blob_ticket: String,
    file_count: u32,
    total_size: u64,
    chat_attachment: Option<engine::ChatInviteAttachment>,
    state: State<'_, AppStateMutex>,
) -> Result<InviteDelivered, String> {
    let node = {
        let guard = state.lock().await;
        // The recipient is known here; `share-peer-connected` carries only an id.
        note_share_peer(&guard, name_peer(endpoint_id.clone(), &guard.node));
        require_node_arc(&guard)?
    };
    let delivered = node
        .invite_paired_device(
            &endpoint_id,
            &blob_ticket,
            file_count,
            total_size,
            chat_attachment,
        )
        .await
        .map_err(|e| e.to_string())?;

    Ok(InviteDelivered { delivered })
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn respond_paired_invite(
    endpoint_id: String,
    accepted: bool,
    state: State<'_, AppStateMutex>,
) -> Result<(), String> {
    let node = {
        let guard = state.lock().await;
        require_node_arc(&guard)?
    };
    node.respond_paired_invite(&endpoint_id, accepted)
        .await
        .map_err(|e| e.to_string())?;

    Ok(())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn list_nearby(state: State<'_, AppStateMutex>) -> Result<Vec<NearbyDevice>, String> {
    let node = {
        let guard = state.lock().await;
        require_node_arc(&guard)?
    };
    Ok(node.list_nearby().await)
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn get_discoverability(
    state: State<'_, AppStateMutex>,
) -> Result<Discoverability, String> {
    let node = {
        let guard = state.lock().await;
        require_node_arc(&guard)?
    };
    Ok(node.discoverability().await)
}

/// The frontend seam is `setDiscoverability` in
/// `frontend/src/lib/pairing-api.ts` — its invoke payload key must match this
/// command's `setting` parameter name.
#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn set_discoverability(
    setting: Discoverability,
    state: State<'_, AppStateMutex>,
    #[allow(unused_variables)] app_handle: tauri::AppHandle,
) -> Result<(), String> {
    let node = {
        let guard = state.lock().await;
        require_node_arc(&guard)?
    };
    let setting = effective_discoverability(setting);
    node.set_discoverability(setting).await.map_err(|error| {
        tracing::error!(
            target: "dashbeam::_events::nearby::set_discoverability_failed",
            ?setting,
            %error,
        );
        format!("Failed to update discoverability: {error}")
    })?;

    // Turning discovery off can retire the background service, but only when
    // no paired device still needs presence held open.
    #[cfg(target_os = "android")]
    {
        let state = state.inner().clone();
        crate::presence_service::refresh(&app_handle, &state).await;
    }

    Ok(())
}

#[derive(serde::Serialize)]
pub struct NearbyStatusResponse {
    /// Why LAN discovery is unavailable (mDNS pump failed to start), or
    /// `None` when it's running or deliberately off. Queryable because the
    /// `nearby-unavailable` event can fire during node init, before the
    /// frontend has any listener registered.
    pub reason: Option<String>,
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn nearby_status(
    state: State<'_, AppStateMutex>,
) -> Result<NearbyStatusResponse, String> {
    let node = {
        let guard = state.lock().await;
        require_node_arc(&guard)?
    };
    Ok(NearbyStatusResponse {
        reason: node.nearby_unavailable_reason(),
    })
}

/// Delivers the caller's active share ticket to a Nearby device over the
/// control ALPN — same path as `invite_paired_device`. The receiver's
/// fingerprint confirmation is what promotes the peer to paired.
#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn invite_nearby_device(
    endpoint_id: String,
    blob_ticket: String,
    file_count: u32,
    total_size: u64,
    state: State<'_, AppStateMutex>,
) -> Result<InviteDelivered, String> {
    let node = {
        let guard = state.lock().await;
        require_node_arc(&guard)?
    };

    // A Nearby device's name lives only in the discovery cache, and
    // `list_nearby` is async — out of reach of the synchronous emitter path.
    let nearby_peer = node
        .list_nearby()
        .await
        .into_iter()
        .find(|d| d.endpoint_id.eq_ignore_ascii_case(&endpoint_id))
        .map(|d| TransferPeer {
            endpoint_id: d.endpoint_id,
            display_name: d.display_name,
            device_type: d.device_type,
        })
        .unwrap_or_else(|| TransferPeer {
            endpoint_id: endpoint_id.clone(),
            display_name: None,
            device_type: None,
        });
    note_share_peer(&*state.lock().await, nearby_peer);
    let delivered = node
        .invite_nearby_device(&endpoint_id, &blob_ticket, file_count, total_size)
        .await
        .map_err(|e| e.to_string())?;

    Ok(InviteDelivered { delivered })
}

/// Asks a Nearby device to pair (no file share). Receiver confirms on name /
/// device type; accept reuses `respond_nearby_invite`.
#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn request_nearby_pair(
    endpoint_id: String,
    state: State<'_, AppStateMutex>,
) -> Result<InviteDelivered, String> {
    let node = {
        let guard = state.lock().await;
        require_node_arc(&guard)?
    };
    let delivered = node
        .request_nearby_pair(&endpoint_id)
        .await
        .map_err(|e| e.to_string())?;

    Ok(InviteDelivered { delivered })
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn respond_nearby_invite(
    endpoint_id: String,
    accept: bool,
    block: bool,
    state: State<'_, AppStateMutex>,
) -> Result<(), String> {
    let node = {
        let guard = state.lock().await;
        require_node_arc(&guard)?
    };
    let result = if accept {
        node.accept_nearby_invite(&endpoint_id).await
    } else {
        node.decline_nearby_invite(&endpoint_id, block).await
    };
    result.map_err(|e| e.to_string())
}

/// Show a desktop notification that stays as long as the OS allows. The Tauri
/// notification plugin exposes no timeout API and defaults to a couple of
/// seconds, so invite toasts go through notify-rust with `Timeout::Never`.
#[cfg(desktop)]
#[tauri::command]
pub fn show_system_notification(
    app: tauri::AppHandle,
    title: String,
    body: Option<String>,
    icon: Option<String>,
) -> Result<(), String> {
    let mut notification = notify_rust::Notification::new();
    let app_name = app
        .config()
        .product_name
        .clone()
        .unwrap_or_else(|| "DashBeam".into());
    notification.appname(&app_name);
    notification.summary(&title);
    if let Some(body) = body.as_deref() {
        notification.body(body);
    }
    if let Some(icon) = icon.as_deref() {
        notification.icon(icon);
    } else {
        notification.auto_icon();
    }
    notification.timeout(notify_rust::Timeout::Never);

    #[cfg(windows)]
    {
        let exe = tauri::utils::platform::current_exe().map_err(|e| e.to_string())?;
        let exe_dir = exe
            .parent()
            .ok_or_else(|| "failed to get exe directory".to_string())?;
        let curr_dir = exe_dir.display().to_string();
        let sep = std::path::MAIN_SEPARATOR;
        // AppUserModelID only when installed — matching tauri-plugin-notification.
        if !(curr_dir.ends_with(&format!("{sep}target{sep}debug"))
            || curr_dir.ends_with(&format!("{sep}target{sep}release")))
        {
            notification.app_id(&app.config().identifier);
        }
    }

    #[cfg(target_os = "macos")]
    {
        let identifier = app.config().identifier.clone();
        let _ = notify_rust::set_application(if tauri::is_dev() {
            "com.apple.Terminal"
        } else {
            &identifier
        });
    }

    notification.show().map_err(|e| e.to_string())?;
    Ok(())
}

/// Mirror the frontend's "keep running in the background" switch into the
/// process-wide flag the window-close handler reads.
#[cfg(desktop)]
#[tauri::command]
pub fn set_background_on_close(enabled: bool) {
    crate::tray::set_background_on_close(enabled);
}

/// Push translated tray strings from the frontend. Best-effort: a missing
/// tray (build failed, or not yet created) is a no-op.
#[cfg(desktop)]
#[tauri::command]
pub fn set_tray_labels(app_handle: tauri::AppHandle, labels: crate::tray::TrayLabels) {
    crate::tray::apply_labels(&app_handle, labels);
}

/// Whether the OS currently launches DashBeam at sign-in. The OS is the
/// source of truth — a user who removed the login item outside the app must
/// see the toggle turn itself off.
/// `null` means the platform cannot be asked (Flatpak) — the caller keeps
/// its cached value rather than prompting the user.
#[cfg(desktop)]
#[tauri::command]
pub fn autostart_is_enabled(app_handle: tauri::AppHandle) -> Result<Option<bool>, String> {
    crate::autostart::is_enabled(&app_handle)
}

/// Request an autostart change. Returns the state the OS ended up in, which may
/// differ from `enabled` when the platform or the user refuses.
///
/// `async` on purpose: the Flatpak path blocks on a portal consent dialog, and
/// Tauri runs synchronous commands on the main thread.
#[cfg(desktop)]
#[tauri::command]
pub async fn autostart_set(app_handle: tauri::AppHandle, enabled: bool) -> Result<bool, String> {
    crate::autostart::set(&app_handle, enabled).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::{start_share, RelayModeOption};
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_file(name_prefix: &str) -> PathBuf {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock should be after unix epoch")
            .as_nanos();
        engine::storage::temp_dir().join(format!(
            "{}-{}-{}.txt",
            name_prefix,
            std::process::id(),
            ts
        ))
    }

    #[test]
    fn a_single_received_file_opens_the_file_itself() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        fs::write(dir.path().join("photo.jpg"), b"x").expect("write");

        assert_eq!(
            resolve_open_target(&dir.path().to_string_lossy(), &["photo.jpg".to_string()],),
            Some(dir.path().join("photo.jpg"))
        );
    }

    #[test]
    fn a_received_folder_opens_the_folder_not_the_download_dir() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        fs::create_dir(dir.path().join("Photos")).expect("mkdir");
        fs::write(dir.path().join("Photos/a.jpg"), b"x").expect("write");
        fs::write(dir.path().join("Photos/b.jpg"), b"x").expect("write");

        assert_eq!(
            resolve_open_target(
                &dir.path().to_string_lossy(),
                &["Photos/a.jpg".to_string(), "Photos/b.jpg".to_string()],
            ),
            Some(dir.path().join("Photos")),
            "the transfer's own folder is a better answer than everything around it"
        );
    }

    #[test]
    fn loose_files_open_the_directory_that_holds_them() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        fs::write(dir.path().join("a.txt"), b"x").expect("write");
        fs::write(dir.path().join("b.txt"), b"x").expect("write");

        assert_eq!(
            resolve_open_target(
                &dir.path().to_string_lossy(),
                &["a.txt".to_string(), "b.txt".to_string()],
            ),
            Some(dir.path().to_path_buf())
        );
    }

    #[test]
    fn a_file_deleted_after_the_transfer_has_nothing_to_open() {
        let dir = tempfile::TempDir::new().expect("tempdir");

        assert_eq!(
            resolve_open_target(&dir.path().to_string_lossy(), &["gone.jpg".to_string()],),
            None,
            "the folder surviving is not the same as the files surviving"
        );
    }

    #[test]
    fn a_partly_deleted_transfer_still_opens_what_is_left() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        fs::write(dir.path().join("kept.txt"), b"x").expect("write");

        assert_eq!(
            resolve_open_target(
                &dir.path().to_string_lossy(),
                &["kept.txt".to_string(), "gone.txt".to_string()],
            ),
            Some(dir.path().join("kept.txt"))
        );
    }

    #[test]
    fn a_row_without_file_names_falls_back_to_its_folder() {
        let dir = tempfile::TempDir::new().expect("tempdir");

        assert_eq!(
            resolve_open_target(&dir.path().to_string_lossy(), &[]),
            Some(dir.path().to_path_buf())
        );
    }

    fn partial_store_path(root: &Path, hash: &str) -> PathBuf {
        root.join(format!("{}{hash}", engine::storage::RECV_DIR_PREFIX))
    }

    #[test]
    fn a_partial_store_the_launch_sweep_removed_has_nothing_to_free() {
        let temp = tempfile::TempDir::new().expect("tempdir");
        let gone = partial_store_path(temp.path(), &"a".repeat(64));

        let staged = StagedStores::new(temp.path());

        let stats = stat_partial_store(Some(&gone.to_string_lossy()), temp.path(), &staged);

        assert!(!stats.exists, "a store that is gone cannot be freed");
        assert_eq!(stats.size_bytes, 0);
    }

    #[test]
    fn an_empty_partial_store_has_nothing_to_free() {
        let temp = tempfile::TempDir::new().expect("tempdir");
        let empty = partial_store_path(temp.path(), &"b".repeat(64));
        fs::create_dir_all(&empty).expect("mkdir");

        let staged = StagedStores::new(temp.path());

        let stats = stat_partial_store(Some(&empty.to_string_lossy()), temp.path(), &staged);

        assert!(!stats.exists, "0 bytes is never worth offering to free");
    }

    #[test]
    fn a_partial_store_holding_bytes_reports_what_it_would_free() {
        let temp = tempfile::TempDir::new().expect("tempdir");
        let store = partial_store_path(temp.path(), &"c".repeat(64));
        fs::create_dir_all(store.join("data")).expect("mkdir");
        fs::write(store.join("data").join("blob"), b"1234").expect("write");

        let staged = StagedStores::new(temp.path());

        let stats = stat_partial_store(Some(&store.to_string_lossy()), temp.path(), &staged);

        assert!(stats.exists);
        assert_eq!(stats.size_bytes, 4);
    }

    #[test]
    fn a_name_that_escapes_the_destination_is_not_followed() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let outside = dir.path().join("outside");
        let dest = dir.path().join("dest");
        fs::create_dir_all(&outside).expect("mkdir");
        fs::create_dir_all(&dest).expect("mkdir");
        fs::write(outside.join("secret.txt"), b"x").expect("write");
        fs::write(dest.join("kept.txt"), b"x").expect("write");

        assert_eq!(
            resolve_open_target(
                &dest.to_string_lossy(),
                &["kept.txt".to_string(), "../outside/secret.txt".to_string()],
            ),
            Some(dest.join("kept.txt")),
            "only the name that stays under the destination counts"
        );
    }

    #[test]
    fn a_destination_that_is_gone_opens_nothing() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let missing = dir.path().join("removed");

        assert_eq!(resolve_open_target(&missing.to_string_lossy(), &[]), None);
        assert_eq!(resolve_open_target("", &["a.txt".to_string()]), None);
    }

    /// Locks the seam with the frontend's `useAppSettingStore`, which writes
    /// this `settings.json` layout.
    #[test]
    fn parse_persisted_discoverability_reads_the_zustand_envelope() {
        let envelope = serde_json::json!({ "state": { "discoverability": "off", "darkMode": true }, "version": 0 });
        let file = serde_json::json!({ "app_settings": envelope.to_string() }).to_string();
        assert_eq!(
            parse_persisted_discoverability(&file),
            Some(Discoverability::Off)
        );

        let envelope = serde_json::json!({ "state": { "discoverability": "paired-only" } });
        let file = serde_json::json!({ "app_settings": envelope.to_string() }).to_string();
        assert_eq!(
            parse_persisted_discoverability(&file),
            Some(Discoverability::PairedOnly)
        );
    }

    #[test]
    fn parse_persisted_discoverability_tolerates_missing_or_malformed_data() {
        assert_eq!(parse_persisted_discoverability("not json"), None);
        assert_eq!(parse_persisted_discoverability("{}"), None);
        let file = serde_json::json!({ "app_settings": "{\"state\":{}}" }).to_string();
        assert_eq!(parse_persisted_discoverability(&file), None);
        let envelope = serde_json::json!({ "state": { "discoverability": "bogus" } });
        let file = serde_json::json!({ "app_settings": envelope.to_string() }).to_string();
        assert_eq!(parse_persisted_discoverability(&file), None);
    }

    #[test]
    fn parse_persisted_minimize_to_tray_reads_the_zustand_envelope() {
        let envelope = serde_json::json!({ "state": { "minimizeToTray": false, "darkMode": true }, "version": 0 });
        let file = serde_json::json!({ "app_settings": envelope.to_string() }).to_string();
        assert_eq!(parse_persisted_minimize_to_tray(&file), Some(false));

        let envelope = serde_json::json!({ "state": { "minimizeToTray": true } });
        let file = serde_json::json!({ "app_settings": envelope.to_string() }).to_string();
        assert_eq!(parse_persisted_minimize_to_tray(&file), Some(true));
    }

    #[test]
    fn parse_persisted_minimize_to_tray_tolerates_missing_or_malformed_data() {
        assert_eq!(parse_persisted_minimize_to_tray("not json"), None);
        assert_eq!(parse_persisted_minimize_to_tray("{}"), None);
        let file = serde_json::json!({ "app_settings": "{\"state\":{}}" }).to_string();
        assert_eq!(parse_persisted_minimize_to_tray(&file), None);
        // Wrong type must not panic or coerce.
        let envelope = serde_json::json!({ "state": { "minimizeToTray": "yes" } });
        let file = serde_json::json!({ "app_settings": envelope.to_string() }).to_string();
        assert_eq!(parse_persisted_minimize_to_tray(&file), None);
    }

    #[cfg(desktop)]
    #[test]
    fn parse_persisted_floating_ball_config_reads_envelope_and_defaults_partial_fields() {
        let envelope = serde_json::json!({
            "state": {
                "floatingBallEnabled": false,
                "floatingBallMode": "strip",
                "floatingBallPrivacy": true
            }
        });
        let file = serde_json::json!({ "app_settings": envelope.to_string() }).to_string();
        let parsed = parse_persisted_floating_ball_config(&file).expect("valid config");
        assert!(!parsed.enabled);
        assert_eq!(parsed.mode, crate::floating_ball::FloatingBallMode::Strip);
        assert!(parsed.privacy);

        // Existing install upgrading with no floatingBall* keys falls back to defaults.
        let legacy = serde_json::json!({ "state": { "minimizeToTray": true } });
        let legacy_file = serde_json::json!({ "app_settings": legacy.to_string() }).to_string();
        let defaults = parse_persisted_floating_ball_config(&legacy_file).expect("legacy defaults");
        assert!(defaults.enabled);
        assert_eq!(defaults.mode, crate::floating_ball::FloatingBallMode::Orb);
        assert!(!defaults.privacy);

        assert!(parse_persisted_floating_ball_config("not json").is_none());
        assert!(parse_persisted_floating_ball_config("{}").is_none());
    }

    #[test]
    fn parse_persisted_proxy_reads_the_zustand_envelope() {
        let envelope = serde_json::json!({
            "state": {
                "proxyMode": "custom",
                "proxyUrl": "http://127.0.0.1:7890"
            }
        });
        let file = serde_json::json!({ "app_settings": envelope.to_string() }).to_string();
        assert_eq!(
            parse_persisted_proxy(&file),
            Some(ProxyConfigArg {
                mode: "custom".to_string(),
                url: Some("http://127.0.0.1:7890".to_string()),
            })
        );
    }

    #[tokio::test]
    async fn fetch_ticket_metadata_command_e2e() {
        let temp_path = unique_temp_file("sendme-tauri-meta");
        fs::write(&temp_path, b"tauri metadata preview test payload")
            .expect("should create temp payload file");

        let expected_metadata = FileMetadata {
            file_name: "preview-source.txt".to_string(),
            item_count: 1,
            size: 123,
            thumbnail: Some("data:image/jpeg;base64,ZmFrZS10aHVtYg==".to_string()),
            mime_type: Some("text/plain".to_string()),
            items: None,
        };

        let options = SendOptions {
            relay_mode: RelayModeOption::Default,
            discovery_mode: Default::default(),
            proxy_mode: Default::default(),
            ticket_type: AddrInfoOptions::RelayAndAddresses,
            magic_ipv4_addr: None,
            magic_ipv6_addr: None,
        };

        let share = start_share(
            temp_path.clone(),
            options,
            None,
            Some(expected_metadata.clone()),
        )
        .await
        .expect("start_share should succeed");

        let fetched = fetch_ticket_metadata(share.ticket.clone(), None, None, None)
            .await
            .expect("fetch_ticket_metadata command should succeed");

        assert_eq!(fetched.file_name, expected_metadata.file_name);
        assert_eq!(fetched.size, expected_metadata.size);
        assert_eq!(fetched.thumbnail, expected_metadata.thumbnail);
        assert_eq!(fetched.mime_type, expected_metadata.mime_type);

        drop(share);
        let _ = fs::remove_file(temp_path);
    }
}

// ---------------------------------------------------------------------------
// Transfer history
// ---------------------------------------------------------------------------

/// Live report on a record's partial-receive store.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferTempData {
    pub exists: bool,
    pub size_bytes: u64,
}

#[tauri::command]
pub async fn list_transfer_history(
    history: State<'_, Arc<TransferHistoryStore>>,
) -> Result<Vec<TransferRecord>, String> {
    history.list().map_err(|e| e.to_string())
}

fn is_active_receive_record(record: &TransferRecord, active_hash: Option<&str>) -> bool {
    match (record.blob_hash.as_deref(), active_hash) {
        (Some(record_hash), Some(active)) => record_hash == active,
        _ => false,
    }
}

/// Removes one row and the partial store it pointed at — the row is the only
/// pointer to that disk space, so dropping it alone strands the bytes. Skips
/// reclaiming if that hash is actively downloading right now.
#[tauri::command]
pub async fn delete_transfer_record(
    id: String,
    history: State<'_, Arc<TransferHistoryStore>>,
    staged: State<'_, Arc<StagedStores>>,
    state: State<'_, AppStateMutex>,
) -> Result<(), String> {
    let active_hash = state.lock().await.current_receive_hash.clone();
    let removed = history.delete(&id).map_err(|e| e.to_string())?;
    if let Some(record) = removed {
        if !is_active_receive_record(&record, active_hash.as_deref()) {
            engine::reclaim_partial(&record, &engine::storage::temp_dir(), &staged);
        }
    }
    Ok(())
}

/// Where a row's files are now, or `None` when nothing it recorded is still
/// there. Resolved against the filesystem rather than trusted from the record:
/// a destination can be emptied, moved or deleted long after the transfer.
///
/// One surviving file is opened directly; several are shown in the deepest
/// folder that contains them, so a received directory opens itself instead of
/// everything around it.
fn common_existing_target(existing: &[PathBuf], fallback: Option<&Path>) -> Option<PathBuf> {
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

fn resolve_open_target(save_path: &str, file_names: &[String]) -> Option<PathBuf> {
    let base = PathBuf::from(save_path.trim());
    if base.as_os_str().is_empty() {
        return None;
    }

    let existing: Vec<PathBuf> = file_names
        .iter()
        // A recorded name is a relative path under the destination. Anything
        // absolute or climbing out of it did not come from this transfer, and
        // would drag the common ancestor below `base`.
        .filter(|name| {
            let name = Path::new(name.as_str());
            name.is_relative()
                && name
                    .components()
                    .all(|part| !matches!(part, std::path::Component::ParentDir))
        })
        .map(|name| base.join(name))
        .filter(|path| path.exists())
        .collect();

    if existing.is_empty() && file_names.is_empty() {
        return base.exists().then_some(base);
    }
    common_existing_target(&existing, Some(&base))
}

/// Resolves what a history row's "Open" should reveal. `None` means the files
/// are gone — the UI says so rather than opening an empty folder.
#[tauri::command]
pub async fn transfer_open_target(
    id: String,
    history: State<'_, Arc<TransferHistoryStore>>,
) -> Result<Option<String>, String> {
    let record = history
        .list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|record| record.id == id);

    let Some(record) = record else {
        return Ok(None);
    };
    let Some(save_path) = record.save_path.as_deref() else {
        return Ok(None);
    };

    Ok(resolve_open_target(save_path, &record.file_names)
        .map(|path| path.to_string_lossy().to_string()))
}

#[tauri::command]
pub async fn clear_transfer_history(
    history: State<'_, Arc<TransferHistoryStore>>,
    staged: State<'_, Arc<StagedStores>>,
    state: State<'_, AppStateMutex>,
) -> Result<(), String> {
    let active_hash = state.lock().await.current_receive_hash.clone();
    let removed = history.clear().map_err(|e| e.to_string())?;
    let temp_dir = engine::storage::temp_dir();
    for record in &removed {
        if !is_active_receive_record(record, active_hash.as_deref()) {
            engine::reclaim_partial(record, &temp_dir, &staged);
        }
    }
    Ok(())
}

/// Walks the record's partial store rather than trusting the record: the
/// directory can be removed by the OS, by the launch sweep, or by hand. Only a
/// store still on disk with bytes in it is worth offering to free.
fn stat_partial_store(
    raw_path: Option<&str>,
    temp_dir: &Path,
    staged: &StagedStores,
) -> TransferTempData {
    let nothing = TransferTempData {
        exists: false,
        size_bytes: 0,
    };
    let Some(path) = raw_path.map(PathBuf::from) else {
        return nothing;
    };
    if !path.is_dir() || !engine::is_reclaimable_partial(&path, temp_dir, staged) {
        return nothing;
    }
    let size_bytes = get_total_size(&path).unwrap_or(0);

    TransferTempData {
        exists: size_bytes > 0,
        size_bytes,
    }
}

#[tauri::command]
pub async fn get_transfer_temp_data(
    id: String,
    history: State<'_, Arc<TransferHistoryStore>>,
    staged: State<'_, Arc<StagedStores>>,
) -> Result<TransferTempData, String> {
    let raw_path = history
        .list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|r| r.id == id)
        .and_then(|r| r.resumable_store_path);

    let staged = staged.inner().clone();
    tokio::task::spawn_blocking(move || {
        stat_partial_store(raw_path.as_deref(), &engine::storage::temp_dir(), &staged)
    })
    .await
    .map_err(|e| format!("Task join error: {}", e))
}

/// Frees a record's partial store without removing the row.
#[tauri::command]
pub async fn clear_transfer_temp_data(
    id: String,
    history: State<'_, Arc<TransferHistoryStore>>,
    staged: State<'_, Arc<StagedStores>>,
    state: State<'_, AppStateMutex>,
) -> Result<(), String> {
    let record = history
        .list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|r| r.id == id)
        .ok_or_else(|| "Transfer not found".to_string())?;

    // Deleting the store a running download is writing into would corrupt it.
    if let Some(active) = state.lock().await.current_receive_hash.as_deref() {
        if record.blob_hash.as_deref() == Some(active) {
            return Err("That transfer is downloading right now.".to_string());
        }
    }

    engine::reclaim_partial(&record, &engine::storage::temp_dir(), &staged);
    history
        .update(&id, |r| r.resumable_store_path = None)
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn mail_watcher_list_accounts(
    watcher: State<'_, Arc<crate::mail_watcher::MailWatcherManager>>,
) -> Result<Vec<crate::mail_watcher::config::MailAccountView>, String> {
    Ok(watcher.list_accounts())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn mail_watcher_upsert_account(
    input: crate::mail_watcher::config::MailAccountInput,
    watcher: State<'_, Arc<crate::mail_watcher::MailWatcherManager>>,
    #[allow(unused_variables)] state: State<'_, AppStateMutex>,
    app_handle: tauri::AppHandle,
) -> Result<crate::mail_watcher::config::MailAccountView, String> {
    let view = watcher.upsert_account(input, app_handle.clone()).await?;
    #[cfg(target_os = "android")]
    crate::presence_service::refresh(&app_handle, state.inner()).await;
    Ok(view)
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn mail_watcher_delete_account(
    account_id: String,
    watcher: State<'_, Arc<crate::mail_watcher::MailWatcherManager>>,
    #[allow(unused_variables)] state: State<'_, AppStateMutex>,
    app_handle: tauri::AppHandle,
) -> Result<(), String> {
    watcher
        .delete_account(&account_id, app_handle.clone())
        .await?;
    #[cfg(target_os = "android")]
    crate::presence_service::refresh(&app_handle, state.inner()).await;
    Ok(())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn mail_watcher_set_enabled(
    account_id: String,
    enabled: bool,
    watcher: State<'_, Arc<crate::mail_watcher::MailWatcherManager>>,
    #[allow(unused_variables)] state: State<'_, AppStateMutex>,
    app_handle: tauri::AppHandle,
) -> Result<(), String> {
    watcher
        .set_account_enabled(&account_id, enabled, app_handle.clone())
        .await?;
    #[cfg(target_os = "android")]
    crate::presence_service::refresh(&app_handle, state.inner()).await;
    Ok(())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn mail_watcher_test_account(
    input: crate::mail_watcher::config::MailAccountInput,
    watcher: State<'_, Arc<crate::mail_watcher::MailWatcherManager>>,
) -> Result<crate::mail_watcher::config::TestConnectionResult, String> {
    watcher.test_account(input).await
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn mail_watcher_get_rules(
    watcher: State<'_, Arc<crate::mail_watcher::MailWatcherManager>>,
) -> Result<crate::mail_watcher::config::OtpFilterRules, String> {
    Ok(watcher.get_rules())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn mail_watcher_save_rules(
    rules: crate::mail_watcher::config::OtpFilterRules,
    watcher: State<'_, Arc<crate::mail_watcher::MailWatcherManager>>,
) -> Result<crate::mail_watcher::config::OtpFilterRules, String> {
    watcher.save_rules(rules)
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn mail_watcher_test_sandbox(
    sender: String,
    body: String,
    rules: Option<crate::mail_watcher::config::OtpFilterRules>,
    watcher: State<'_, Arc<crate::mail_watcher::MailWatcherManager>>,
) -> Result<crate::mail_watcher::config::SandboxTestResult, String> {
    watcher.test_rules_sandbox(&sender, &body, rules)
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn mail_watcher_list_statuses(
    watcher: State<'_, Arc<crate::mail_watcher::MailWatcherManager>>,
) -> Result<Vec<crate::mail_watcher::config::MailAccountStatus>, String> {
    Ok(watcher.list_statuses())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn chat_list_summaries(
    chat_store: State<'_, Arc<engine::ChatStore>>,
) -> Result<Vec<engine::ChatConversationSummary>, String> {
    chat_store.list_summaries().map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn chat_list_messages(
    peer_endpoint_id: String,
    chat_store: State<'_, Arc<engine::ChatStore>>,
) -> Result<Vec<engine::ChatMessageRecord>, String> {
    chat_store
        .list_messages(&peer_endpoint_id)
        .map_err(|e| e.to_string())
}

#[cfg(desktop)]
#[tauri::command]
pub async fn chat_list_queued_attachments(
    chat_store: State<'_, Arc<engine::ChatStore>>,
) -> Result<Vec<engine::ChatMessageRecord>, String> {
    chat_store.queued_attachments().map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn chat_send_message(
    peer_endpoint_id: String,
    text: String,
    retry_message_id: Option<String>,
    state: State<'_, AppStateMutex>,
) -> Result<engine::ChatMessageRecord, String> {
    let node = {
        let guard = state.lock().await;
        require_node_arc(&guard)?
    };
    node.send_text_message(&peer_endpoint_id, &text, retry_message_id)
        .await
        .map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn chat_mark_read(
    peer_endpoint_id: String,
    chat_store: State<'_, Arc<engine::ChatStore>>,
) -> Result<usize, String> {
    chat_store
        .mark_conversation_read(&peer_endpoint_id)
        .map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn chat_delete_message(
    peer_endpoint_id: String,
    message_id: String,
    direction: Option<engine::ChatDirection>,
    chat_store: State<'_, Arc<engine::ChatStore>>,
) -> Result<bool, String> {
    chat_store
        .delete_message(&peer_endpoint_id, &message_id, direction)
        .map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn chat_clear_conversation(
    peer_endpoint_id: String,
    chat_store: State<'_, Arc<engine::ChatStore>>,
) -> Result<usize, String> {
    chat_store
        .clear_conversation(&peer_endpoint_id)
        .map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn chat_list_groups(
    chat_store: State<'_, Arc<engine::ChatStore>>,
) -> Result<Vec<engine::ChatGroupSummary>, String> {
    chat_store.list_group_summaries().map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn chat_create_group(
    name: String,
    member_endpoint_ids: Vec<String>,
    state: State<'_, AppStateMutex>,
) -> Result<engine::ChatGroupRecord, String> {
    let node = {
        let guard = state.lock().await;
        require_node_arc(&guard)?
    };
    node.create_chat_group(&name, member_endpoint_ids)
        .await
        .map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn chat_rename_group(
    group_id: String,
    name: String,
    state: State<'_, AppStateMutex>,
) -> Result<engine::ChatGroupRecord, String> {
    let node = {
        let guard = state.lock().await;
        require_node_arc(&guard)?
    };
    node.rename_chat_group(&group_id, &name)
        .await
        .map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn chat_add_group_members(
    group_id: String,
    member_endpoint_ids: Vec<String>,
    state: State<'_, AppStateMutex>,
) -> Result<engine::ChatGroupRecord, String> {
    let node = {
        let guard = state.lock().await;
        require_node_arc(&guard)?
    };
    node.add_chat_group_members(&group_id, member_endpoint_ids)
        .await
        .map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn chat_leave_group(
    group_id: String,
    state: State<'_, AppStateMutex>,
) -> Result<engine::ChatGroupRecord, String> {
    let node = {
        let guard = state.lock().await;
        require_node_arc(&guard)?
    };
    node.leave_chat_group(&group_id)
        .await
        .map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn chat_delete_group(
    group_id: String,
    state: State<'_, AppStateMutex>,
) -> Result<bool, String> {
    let node = {
        let guard = state.lock().await;
        require_node_arc(&guard)?
    };
    node.delete_chat_group(&group_id)
        .await
        .map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn chat_list_group_messages(
    group_id: String,
    chat_store: State<'_, Arc<engine::ChatStore>>,
) -> Result<Vec<engine::ChatGroupMessageRecord>, String> {
    chat_store
        .list_group_messages(&group_id)
        .map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn chat_send_group_message(
    group_id: String,
    text: String,
    retry_message_id: Option<String>,
    state: State<'_, AppStateMutex>,
) -> Result<engine::ChatGroupMessageRecord, String> {
    let node = {
        let guard = state.lock().await;
        require_node_arc(&guard)?
    };
    node.send_group_text_message(&group_id, &text, retry_message_id)
        .await
        .map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn chat_mark_group_read(
    group_id: String,
    chat_store: State<'_, Arc<engine::ChatStore>>,
) -> Result<usize, String> {
    chat_store
        .mark_group_read(&group_id)
        .map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn chat_delete_group_message(
    group_id: String,
    message_id: String,
    direction: Option<engine::ChatDirection>,
    chat_store: State<'_, Arc<engine::ChatStore>>,
) -> Result<bool, String> {
    chat_store
        .delete_group_message(&group_id, &message_id, direction)
        .map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn chat_clear_group_conversation(
    group_id: String,
    chat_store: State<'_, Arc<engine::ChatStore>>,
) -> Result<usize, String> {
    chat_store
        .clear_group_conversation(&group_id)
        .map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
fn clipboard_image_extension(mime_type: Option<&str>) -> &'static str {
    match mime_type.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("image/jpeg" | "image/jpg") => "jpg",
        Some("image/webp") => "webp",
        Some("image/gif") => "gif",
        _ => "png",
    }
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
pub(crate) fn write_staged_clipboard_image(
    base_temp_dir: &std::path::Path,
    bytes: &[u8],
    mime_type: Option<&str>,
) -> Result<std::path::PathBuf, String> {
    const MAX_CLIPBOARD_IMAGE_BYTES: usize = 20 * 1024 * 1024;
    if bytes.is_empty() {
        return Err("Clipboard image is empty".to_string());
    }
    if bytes.len() > MAX_CLIPBOARD_IMAGE_BYTES {
        return Err("Clipboard image exceeds 20 MB limit".to_string());
    }
    let ext = clipboard_image_extension(mime_type);
    let dir = base_temp_dir.join(format!(
        "{}clip-{}",
        engine::storage::SEND_DIR_PREFIX,
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file_path = dir.join(format!("clipboard-image.{ext}"));
    std::fs::write(&file_path, bytes).map_err(|e| e.to_string())?;
    Ok(file_path)
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
fn is_previewable_image_path(path: &std::path::Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp")
    )
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
fn generate_chat_image_data_url(file_path: &std::path::Path) -> Option<String> {
    use base64::{engine::general_purpose, Engine as _};
    use image::codecs::jpeg::JpegEncoder;
    use std::io::Cursor;

    if !file_path.is_file() {
        return None;
    }
    let img = image::open(file_path).ok()?;
    let thumb = img.thumbnail(640, 640);
    let mut buf = Cursor::new(Vec::new());
    let mut encoder = JpegEncoder::new_with_quality(&mut buf, 78);
    encoder.encode_image(&thumb).ok()?;
    let b64 = general_purpose::STANDARD.encode(buf.into_inner());
    Some(format!("data:image/jpeg;base64,{b64}"))
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
fn attachment_summary_text(kind: engine::ChatMessageKind, name: &str, item_count: u32) -> String {
    match kind {
        engine::ChatMessageKind::Image => format!("[Image] {name}"),
        _ if item_count > 1 => format!("[File] {name} (+{})", item_count - 1),
        _ => format!("[File] {name}"),
    }
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[allow(clippy::too_many_arguments)]
fn sync_received_chat_attachment(
    app_handle: &tauri::AppHandle,
    chat_store: &engine::ChatStore,
    node: Option<&engine::NodeService>,
    sender_name: &str,
    sync: &ReceiveChatSync,
    status: engine::ChatDeliveryStatus,
    error: Option<String>,
    paths: Vec<String>,
    total_bytes: u64,
    thumbnail_data_url: Option<String>,
    is_update: bool,
) {
    let kind = match sync.kind {
        engine::ChatMessageKind::Image => engine::ChatMessageKind::Image,
        _ => engine::ChatMessageKind::File,
    };
    let name = if sync.name.trim().is_empty() {
        paths
            .first()
            .and_then(|p| Path::new(p).file_name().and_then(|n| n.to_str()))
            .unwrap_or("file")
            .to_string()
    } else {
        sync.name.trim().to_string()
    };
    let item_count = sync.item_count.max(1);
    let sanitized_thumb =
        thumbnail_data_url.filter(|url| engine::ChatInviteAttachment::is_safe_thumbnail_url(url));
    let summary_text = attachment_summary_text(kind, &name, item_count);
    let attachment = engine::ChatAttachment {
        name,
        item_count,
        total_bytes,
        paths,
        thumbnail_data_url: sanitized_thumb,
    };
    let peer_id = sync.peer_endpoint_id.trim().to_lowercase();

    if let Some(group_id) = sync
        .group_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let self_info = node.map(|n| n.device_info());
        let self_member = engine::ChatGroupMember {
            endpoint_id: self_info
                .as_ref()
                .map(|i| i.endpoint_id.to_lowercase())
                .unwrap_or_default(),
            display_name: self_info
                .as_ref()
                .map(|i| i.display_name.clone())
                .unwrap_or_else(|| "Me".to_string()),
            device_type: self_info
                .as_ref()
                .map(|i| i.device_type.clone())
                .unwrap_or_default(),
        };
        let remote_device_type = node
            .and_then(|n| n.list_paired().ok())
            .and_then(|list| {
                list.into_iter()
                    .find(|d| d.endpoint_id.eq_ignore_ascii_case(&peer_id))
                    .map(|d| d.device_type)
            })
            .unwrap_or_default();
        let remote_member = engine::ChatGroupMember {
            endpoint_id: peer_id.clone(),
            display_name: if sender_name.trim().is_empty() {
                peer_id.chars().take(8).collect()
            } else {
                sender_name.trim().to_string()
            },
            device_type: remote_device_type,
        };
        let existed = chat_store.get_group(group_id).ok().flatten().is_some();
        if let Ok(Some(group)) = chat_store.ensure_placeholder_group(
            group_id,
            sync.group_name.as_deref(),
            self_member,
            remote_member,
        ) {
            if !existed {
                let payload = serde_json::json!({
                    "group": group,
                    "action": "upsert",
                    "actor_name": sender_name,
                });
                let _ = app_handle.emit("chat-group-updated", payload.to_string());
            }
            let record = engine::ChatGroupMessageRecord {
                id: sync.message_id.clone(),
                group_id: group.id.clone(),
                sender_endpoint_id: peer_id,
                sender_name: sender_name.trim().to_string(),
                direction: engine::ChatDirection::Receive,
                text: summary_text,
                created_at: engine::unix_now_ms(),
                status,
                error,
                unread: !sync.mark_read,
                kind,
                attachment: Some(attachment),
                deliveries: Vec::new(),
            };
            if let Ok((saved, inserted)) = chat_store.upsert_group_message(record) {
                let payload = serde_json::json!({
                    "message": saved,
                    "group_name": group.name,
                    "sender_name": sender_name,
                    "is_update": is_update && !inserted,
                });
                let _ = app_handle.emit("chat-group-message-received", payload.to_string());
            }
            return;
        }
    }

    let record = engine::ChatMessageRecord {
        id: sync.message_id.clone(),
        peer_endpoint_id: peer_id,
        direction: engine::ChatDirection::Receive,
        text: summary_text,
        created_at: engine::unix_now_ms(),
        status,
        error,
        unread: !sync.mark_read,
        kind,
        attachment: Some(attachment),
    };
    if let Ok((saved, inserted)) = chat_store.upsert_message(record) {
        let payload = serde_json::json!({
            "message": saved,
            "sender_name": sender_name,
            "is_update": is_update && !inserted,
        });
        let _ = app_handle.emit("chat-message-received", payload.to_string());
    }
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
fn build_chat_attachment_parts(
    paths: Vec<String>,
) -> Result<(engine::ChatMessageKind, String, engine::ChatAttachment), String> {
    if paths.is_empty() {
        return Err("No attachment paths provided".to_string());
    }
    let first_path = std::path::Path::new(&paths[0]);
    let name = first_path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("file")
        .to_string();
    let item_count = paths.len() as u32;
    let total_bytes: u64 = paths
        .iter()
        .map(|p| {
            std::fs::metadata(p)
                .map(|m| if m.is_file() { m.len() } else { 0 })
                .unwrap_or(0)
        })
        .sum();

    let is_single_image = paths.len() == 1 && is_previewable_image_path(first_path);
    let (kind, thumbnail_data_url) = if is_single_image {
        let thumb = generate_chat_image_data_url(first_path);
        (engine::ChatMessageKind::Image, thumb)
    } else {
        (engine::ChatMessageKind::File, None)
    };
    let text = attachment_summary_text(kind, &name, item_count);

    Ok((
        kind,
        text,
        engine::ChatAttachment {
            name,
            item_count,
            total_bytes,
            paths,
            thumbnail_data_url,
        },
    ))
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
fn build_chat_attachment_record(
    peer_endpoint_id: &str,
    paths: Vec<String>,
    status: engine::ChatDeliveryStatus,
    error: Option<String>,
) -> Result<engine::ChatMessageRecord, String> {
    let (kind, text, attachment) = build_chat_attachment_parts(paths)?;

    Ok(engine::ChatMessageRecord {
        id: uuid::Uuid::new_v4().simple().to_string(),
        peer_endpoint_id: peer_endpoint_id.trim().to_lowercase(),
        direction: engine::ChatDirection::Send,
        text,
        created_at: engine::unix_now_ms(),
        status,
        error,
        unread: false,
        kind,
        attachment: Some(attachment),
    })
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
fn build_chat_group_attachment_record(
    group_id: &str,
    self_endpoint_id: &str,
    self_display_name: &str,
    paths: Vec<String>,
    deliveries: Vec<engine::GroupMemberDelivery>,
) -> Result<engine::ChatGroupMessageRecord, String> {
    let (kind, text, attachment) = build_chat_attachment_parts(paths)?;
    let (status, error) = engine::chat::aggregate_group_status(&deliveries);
    Ok(engine::ChatGroupMessageRecord {
        id: uuid::Uuid::new_v4().simple().to_string(),
        group_id: group_id.trim().to_string(),
        sender_endpoint_id: self_endpoint_id.trim().to_lowercase(),
        sender_name: self_display_name.trim().to_string(),
        direction: engine::ChatDirection::Send,
        text,
        created_at: engine::unix_now_ms(),
        status,
        error,
        unread: false,
        kind,
        attachment: Some(attachment),
        deliveries,
    })
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn chat_record_attachment_message(
    peer_endpoint_id: String,
    paths: Vec<String>,
    status: Option<engine::ChatDeliveryStatus>,
    error: Option<String>,
    chat_store: State<'_, Arc<engine::ChatStore>>,
) -> Result<engine::ChatMessageRecord, String> {
    let record = build_chat_attachment_record(
        &peer_endpoint_id,
        paths,
        status.unwrap_or(engine::ChatDeliveryStatus::Sending),
        error,
    )?;
    chat_store
        .append_message(record)
        .map(|(saved, _)| saved)
        .map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn chat_record_group_attachment_message(
    group_id: String,
    paths: Vec<String>,
    deliveries: Option<Vec<engine::GroupMemberDelivery>>,
    state: State<'_, AppStateMutex>,
    chat_store: State<'_, Arc<engine::ChatStore>>,
) -> Result<engine::ChatGroupMessageRecord, String> {
    let group = chat_store
        .get_group(&group_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Group not found".to_string())?;
    if group.left {
        return Err("You have left this group".to_string());
    }

    let node = app_state_node(&state).await;
    let self_info = node.as_ref().map(|n| n.device_info());
    let self_id = self_info
        .as_ref()
        .map(|i| i.endpoint_id.to_lowercase())
        .unwrap_or_default();
    let self_name = self_info
        .as_ref()
        .map(|i| i.display_name.clone())
        .unwrap_or_else(|| "Me".to_string());

    let resolved_deliveries = if let Some(list) = deliveries {
        list
    } else {
        let paired_map: std::collections::HashMap<String, engine::PairedDeviceInfo> = node
            .as_ref()
            .and_then(|n| n.list_paired().ok())
            .unwrap_or_default()
            .into_iter()
            .filter(|d| d.pairing_status.is_active())
            .map(|d| (d.endpoint_id.to_lowercase(), d))
            .collect();
        group
            .members
            .iter()
            .filter(|m| m.endpoint_id.to_lowercase() != self_id)
            .map(|m| {
                let mid = m.endpoint_id.to_lowercase();
                match paired_map.get(&mid) {
                    Some(peer) if peer.online => engine::GroupMemberDelivery {
                        endpoint_id: mid,
                        status: engine::GroupMemberDeliveryStatus::Sending,
                        error: None,
                    },
                    Some(_) => engine::GroupMemberDelivery {
                        endpoint_id: mid,
                        status: engine::GroupMemberDeliveryStatus::Failed,
                        error: Some("Device is offline".to_string()),
                    },
                    None => engine::GroupMemberDelivery {
                        endpoint_id: mid,
                        status: engine::GroupMemberDeliveryStatus::Unpaired,
                        error: Some("Peer is not paired with this device".to_string()),
                    },
                }
            })
            .collect()
    };

    let record = build_chat_group_attachment_record(
        &group.id,
        &self_id,
        &self_name,
        paths,
        resolved_deliveries,
    )?;
    chat_store
        .append_group_message(record)
        .map(|(saved, _)| saved)
        .map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn chat_update_group_message_status(
    group_id: String,
    message_id: String,
    status: engine::ChatDeliveryStatus,
    error: Option<String>,
    direction: Option<engine::ChatDirection>,
    expected_status: Option<engine::ChatDeliveryStatus>,
    chat_store: State<'_, Arc<engine::ChatStore>>,
) -> Result<Option<engine::ChatGroupMessageRecord>, String> {
    chat_store
        .update_group_message_status_if(
            &group_id,
            &message_id,
            direction.unwrap_or(engine::ChatDirection::Send),
            status,
            error,
            expected_status,
        )
        .map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn chat_update_group_member_status(
    group_id: String,
    message_id: String,
    member_endpoint_id: String,
    status: engine::GroupMemberDeliveryStatus,
    error: Option<String>,
    expected_status: Option<engine::GroupMemberDeliveryStatus>,
    chat_store: State<'_, Arc<engine::ChatStore>>,
) -> Result<Option<engine::ChatGroupMessageRecord>, String> {
    chat_store
        .update_group_member_status(
            &group_id,
            &message_id,
            &member_endpoint_id,
            status,
            error,
            expected_status,
        )
        .map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn chat_update_message_status(
    peer_endpoint_id: String,
    message_id: String,
    status: engine::ChatDeliveryStatus,
    error: Option<String>,
    direction: Option<engine::ChatDirection>,
    expected_status: Option<engine::ChatDeliveryStatus>,
    chat_store: State<'_, Arc<engine::ChatStore>>,
) -> Result<Option<engine::ChatMessageRecord>, String> {
    chat_store
        .update_status_if(
            &peer_endpoint_id,
            &message_id,
            direction.unwrap_or(engine::ChatDirection::Send),
            status,
            error,
            expected_status,
        )
        .map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn chat_resolve_attachment_target(paths: Vec<String>) -> Result<Option<String>, String> {
    if let Some(uri) = paths
        .iter()
        .find(|p| p.starts_with("content://"))
        .map(|s| s.to_string())
    {
        return Ok(Some(uri));
    }
    let existing: Vec<PathBuf> = paths
        .iter()
        .map(PathBuf::from)
        .filter(|path| path.exists())
        .collect();
    if let Some(target) = common_existing_target(&existing, None) {
        return Ok(Some(target.to_string_lossy().into_owned()));
    }
    #[cfg(target_os = "android")]
    if let Some(rel) = paths
        .iter()
        .map(|p| p.trim())
        .find(|p| !p.is_empty() && !Path::new(p).is_absolute() && !p.starts_with("content://"))
    {
        return Ok(Some(rel.to_string()));
    }
    Ok(None)
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn stage_clipboard_image(
    bytes: Vec<u8>,
    mime_type: Option<String>,
) -> Result<String, String> {
    let file_path =
        write_staged_clipboard_image(&engine::storage::temp_dir(), &bytes, mime_type.as_deref())?;
    Ok(file_path.to_string_lossy().into_owned())
}

#[cfg(all(test, any(desktop, target_os = "android", target_os = "ios")))]
mod chat_store_tests {
    use engine::{
        ChatDeliveryStatus, ChatDirection, ChatMessageKind, ChatMessageRecord, ChatStore,
        CHAT_MAX_TEXT_BYTES, MAX_MESSAGES_PER_PEER,
    };

    fn unique_temp_dir(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "dashbeam-chat-test-{label}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn validates_and_persists_chat_lifecycle() {
        let dir = unique_temp_dir("lifecycle");
        let store = ChatStore::new(&dir);
        let peer = "AA".repeat(32);

        let (saved, inserted) = store
            .append_message(ChatMessageRecord {
                id: "m1".to_string(),
                peer_endpoint_id: peer.clone(),
                direction: ChatDirection::Receive,
                text: "https://example.com".to_string(),
                created_at: 100,
                status: ChatDeliveryStatus::Delivered,
                error: None,
                unread: true,
                kind: ChatMessageKind::Text,
                attachment: None,
            })
            .unwrap();
        assert!(inserted);
        assert_eq!(saved.peer_endpoint_id, "aa".repeat(32));

        let summaries = store.list_summaries().unwrap();
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].unread_count, 1);

        assert_eq!(store.mark_conversation_read(&peer).unwrap(), 1);
        assert_eq!(store.list_summaries().unwrap()[0].unread_count, 0);

        for idx in 0..(MAX_MESSAGES_PER_PEER + 5) {
            store
                .append_message(ChatMessageRecord {
                    id: format!("cap-{idx}"),
                    peer_endpoint_id: peer.clone(),
                    direction: ChatDirection::Send,
                    text: format!("msg {idx}"),
                    created_at: 200 + idx as u64,
                    status: ChatDeliveryStatus::Delivered,
                    error: None,
                    unread: false,
                    kind: ChatMessageKind::Text,
                    attachment: None,
                })
                .unwrap();
        }
        assert_eq!(
            store.list_messages(&peer).unwrap().len(),
            MAX_MESSAGES_PER_PEER
        );

        assert!(engine::chat::validate_chat_text("ok").is_ok());
        assert!(engine::chat::validate_chat_text("   ").is_err());
        assert!(engine::chat::validate_chat_text(&"x".repeat(CHAT_MAX_TEXT_BYTES + 1)).is_err());

        let staged =
            super::write_staged_clipboard_image(&dir, b"pngbytes", Some("image/webp")).unwrap();
        assert!(staged.exists());
        assert_eq!(staged.extension().and_then(|e| e.to_str()), Some("webp"));
        assert!(staged
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with(engine::storage::SEND_DIR_PREFIX)));
        assert!(super::write_staged_clipboard_image(&dir, &[], Some("image/png")).is_err());

        let img_record = super::build_chat_attachment_record(
            &peer,
            vec![staged.to_string_lossy().into_owned()],
            ChatDeliveryStatus::Delivered,
            None,
        )
        .unwrap();
        assert_eq!(img_record.kind, ChatMessageKind::Image);
        assert_eq!(img_record.attachment.as_ref().unwrap().item_count, 1);
        assert!(img_record.text.starts_with("[Image] "));

        // Direction-scoped upsert, status update, and delete should never collide across Send/Receive.
        store
            .upsert_message(ChatMessageRecord {
                id: "shared-id".to_string(),
                peer_endpoint_id: peer.clone(),
                direction: ChatDirection::Send,
                text: "out".to_string(),
                created_at: 1_000,
                status: ChatDeliveryStatus::Sending,
                error: None,
                unread: false,
                kind: ChatMessageKind::Text,
                attachment: None,
            })
            .unwrap();
        store
            .upsert_message(ChatMessageRecord {
                id: "shared-id".to_string(),
                peer_endpoint_id: peer.clone(),
                direction: ChatDirection::Receive,
                text: "in".to_string(),
                created_at: 1_001,
                status: ChatDeliveryStatus::Sending,
                error: None,
                unread: true,
                kind: ChatMessageKind::File,
                attachment: None,
            })
            .unwrap();
        let updated_recv = store
            .update_status_for_direction(
                &peer,
                "shared-id",
                ChatDirection::Receive,
                ChatDeliveryStatus::Delivered,
                None,
            )
            .unwrap()
            .unwrap();
        assert_eq!(updated_recv.direction, ChatDirection::Receive);
        assert_eq!(updated_recv.status, ChatDeliveryStatus::Delivered);
        assert!(store
            .delete_message(&peer, "shared-id", Some(ChatDirection::Send))
            .unwrap());
        let msgs = store.list_messages(&peer).unwrap();
        assert!(msgs
            .iter()
            .any(|m| m.id == "shared-id" && m.direction == ChatDirection::Receive));
        assert!(!msgs
            .iter()
            .any(|m| m.id == "shared-id" && m.direction == ChatDirection::Send));

        // Common target resolution for single file vs sibling files.
        let sibling = dir.join("sibling.txt");
        std::fs::write(&sibling, b"ok").unwrap();
        assert_eq!(
            super::common_existing_target(std::slice::from_ref(&staged), None),
            Some(staged.clone())
        );
        assert_eq!(
            super::common_existing_target(&[dir.join("a"), sibling.clone()], None),
            Some(dir.clone())
        );

        // Real PNG generates an inline JPEG thumbnail data URL; multiple files collapse to File.
        let real_png = dir.join("real.png");
        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255]));
        img.save(&real_png).unwrap();
        let real_img_record = super::build_chat_attachment_record(
            &peer,
            vec![real_png.to_string_lossy().into_owned()],
            ChatDeliveryStatus::Sending,
            None,
        )
        .unwrap();
        assert_eq!(real_img_record.kind, ChatMessageKind::Image);
        let thumb = real_img_record
            .attachment
            .as_ref()
            .and_then(|a| a.thumbnail_data_url.as_deref())
            .expect("real png should generate thumbnail");
        assert!(thumb.starts_with("data:image/jpeg;base64,"));
        assert!(engine::ChatInviteAttachment::is_safe_thumbnail_url(thumb));

        let multi_record = super::build_chat_attachment_record(
            &peer,
            vec![
                real_png.to_string_lossy().into_owned(),
                sibling.to_string_lossy().into_owned(),
            ],
            ChatDeliveryStatus::Sending,
            None,
        )
        .unwrap();
        assert_eq!(multi_record.kind, ChatMessageKind::File);
        assert_eq!(multi_record.attachment.as_ref().unwrap().item_count, 2);
        assert!(multi_record
            .attachment
            .as_ref()
            .unwrap()
            .thumbnail_data_url
            .is_none());

        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            assert_eq!(
                super::chat_resolve_attachment_target(vec![
                    "content://media/external/downloads/42".to_string(),
                    "Download/DashBeam".to_string(),
                ])
                .await
                .unwrap()
                .as_deref(),
                Some("content://media/external/downloads/42")
            );
            assert_eq!(
                super::chat_resolve_attachment_target(vec![real_png
                    .to_string_lossy()
                    .into_owned(),])
                .await
                .unwrap()
                .as_deref(),
                Some(real_png.to_string_lossy().as_ref())
            );
            assert_eq!(
                super::chat_resolve_attachment_target(vec![
                    real_png.to_string_lossy().into_owned(),
                    sibling.to_string_lossy().into_owned(),
                ])
                .await
                .unwrap()
                .as_deref(),
                Some(dir.to_string_lossy().as_ref())
            );
            assert_eq!(
                super::chat_resolve_attachment_target(vec![dir
                    .join("missing.bin")
                    .to_string_lossy()
                    .into_owned()])
                .await
                .unwrap(),
                None
            );
        });

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn builds_and_updates_group_attachment_lifecycle() {
        let dir = unique_temp_dir("group-attachments");
        let store = ChatStore::new(&dir);
        let note = dir.join("release.zip");
        std::fs::write(&note, b"zip-bytes").unwrap();

        let self_id = "aa".repeat(32);
        let bob = "bb".repeat(32);
        let carol = "cc".repeat(32);
        let group = store
            .create_group(
                "Release Team",
                engine::ChatGroupMember {
                    endpoint_id: self_id.clone(),
                    display_name: "Alice".to_string(),
                    device_type: "laptop".to_string(),
                },
                vec![
                    engine::ChatGroupMember {
                        endpoint_id: bob.clone(),
                        display_name: "Bob".to_string(),
                        device_type: "desktop".to_string(),
                    },
                    engine::ChatGroupMember {
                        endpoint_id: carol.clone(),
                        display_name: "Carol".to_string(),
                        device_type: "mobile".to_string(),
                    },
                ],
            )
            .unwrap();

        let record = super::build_chat_group_attachment_record(
            &group.id,
            &self_id,
            "Alice",
            vec![note.to_string_lossy().into_owned()],
            vec![
                engine::GroupMemberDelivery {
                    endpoint_id: bob.clone(),
                    status: engine::GroupMemberDeliveryStatus::Sending,
                    error: None,
                },
                engine::GroupMemberDelivery {
                    endpoint_id: carol.clone(),
                    status: engine::GroupMemberDeliveryStatus::Unpaired,
                    error: Some("Peer is not paired".to_string()),
                },
            ],
        )
        .unwrap();

        let (saved, inserted) = store.append_group_message(record).unwrap();
        assert!(inserted);
        assert_eq!(saved.kind, ChatMessageKind::File);
        assert_eq!(saved.status, ChatDeliveryStatus::Sending);

        let after_fail = store
            .update_group_message_status_if(
                &group.id,
                &saved.id,
                ChatDirection::Send,
                ChatDeliveryStatus::Failed,
                Some("Share aborted".to_string()),
                None,
            )
            .unwrap()
            .unwrap();
        assert_eq!(after_fail.status, ChatDeliveryStatus::Failed);
        assert_eq!(
            after_fail.deliveries[0].status,
            engine::GroupMemberDeliveryStatus::Failed
        );
        assert_eq!(
            after_fail.deliveries[1].status,
            engine::GroupMemberDeliveryStatus::Unpaired
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_persisted_relay_and_discovery_settings() {
        let custom_json = serde_json::json!({
            "app_settings": serde_json::json!({
                "state": {
                    "relayMode": "custom",
                    "relayUrls": [" https://relay.internal:3340 ", ""],
                    "relayAuthToken": " secret-token ",
                    "relayFallback": "strict",
                    "discoveryMode": "custom",
                    "pkarrRelayUrl": " https://pkarr.internal/pkarr ",
                    "dnsOrigin": " mesh.internal "
                }
            }).to_string()
        })
        .to_string();

        let relay = super::parse_persisted_relay(&custom_json).expect("custom relay");
        assert_eq!(relay.mode, "custom");
        assert_eq!(relay.urls, vec!["https://relay.internal:3340"]);
        assert_eq!(relay.auth_token.as_deref(), Some("secret-token"));
        assert_eq!(relay.fallback.as_deref(), Some("strict"));

        let discovery = super::parse_persisted_discovery(&custom_json).expect("custom discovery");
        assert_eq!(discovery.mode, "custom");
        assert_eq!(
            discovery.pkarr_relay_url.as_deref(),
            Some("https://pkarr.internal/pkarr")
        );
        assert_eq!(discovery.dns_origin.as_deref(), Some("mesh.internal"));

        let disabled_json = serde_json::json!({
            "app_settings": serde_json::json!({
                "state": {
                    "relayMode": "disabled",
                    "relayUrls": ["https://ignored.example"],
                    "relayAuthToken": "ignored",
                    "discoveryMode": "custom",
                    "pkarrRelayUrl": "   "
                }
            }).to_string()
        })
        .to_string();

        let disabled = super::parse_persisted_relay(&disabled_json).expect("disabled relay");
        assert_eq!(disabled.mode, "disabled");
        assert!(disabled.urls.is_empty());
        assert!(disabled.auth_token.is_none());
        assert!(super::parse_persisted_discovery(&disabled_json).is_none());

        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let strict_custom =
                super::resolve_startup_relay_mode(Some(relay), &engine::ProxyModeOption::Direct)
                    .await;
            assert!(matches!(
                strict_custom,
                engine::RelayModeOption::Custom { .. }
            ));

            let strict_invalid = super::resolve_startup_relay_mode(
                Some(super::RelayConfigArg {
                    mode: "custom".to_string(),
                    urls: vec!["http://insecure.example.com".to_string()],
                    auth_token: None,
                    fallback: Some("strict".to_string()),
                }),
                &engine::ProxyModeOption::Direct,
            )
            .await;
            assert!(matches!(strict_invalid, engine::RelayModeOption::Disabled));

            let disabled_mode =
                super::resolve_startup_relay_mode(Some(disabled), &engine::ProxyModeOption::Direct)
                    .await;
            assert!(matches!(disabled_mode, engine::RelayModeOption::Disabled));
        });
    }

    #[test]
    fn active_receive_record_matches_only_current_hash() {
        let mut record = engine::TransferRecord::new(
            engine::TransferDirection::Receive,
            "a.bin".to_string(),
            10,
        );
        record.status = engine::TransferStatus::Cancelled;
        record.save_path = Some("/tmp".to_string());
        record.resumable_store_path = Some("/tmp/.dashbeam-recv-abc".to_string());
        record.blob_hash = Some("hash-active".to_string());
        assert!(super::is_active_receive_record(
            &record,
            Some("hash-active")
        ));
        assert!(!super::is_active_receive_record(
            &record,
            Some("hash-other")
        ));
        assert!(!super::is_active_receive_record(&record, None));
        record.blob_hash = None;
        assert!(!super::is_active_receive_record(
            &record,
            Some("hash-active")
        ));
    }

    #[test]
    fn receive_slot_guard_clears_only_matching_generation_and_signals_done() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let state: crate::state::AppStateMutex =
                std::sync::Arc::new(tokio::sync::Mutex::new(crate::state::AppState::default()));
            let (tx1, _rx1) = tokio::sync::oneshot::channel();
            let (done_tx1, mut done_rx1) = tokio::sync::watch::channel(false);
            {
                let mut guard = state.lock().await;
                guard.current_receive_id = Some(1);
                guard.current_receive_cancel = Some(tx1);
                guard.current_receive_done = Some(done_rx1.clone());
                guard.current_receive_hash = Some("hash-1".to_string());
            }
            let slot1 = super::ReceiveSlotGuard::new(state.clone(), 1, done_tx1);

            // Simulate a stale guard from an older id — must not clear id 1.
            let (stale_tx, mut stale_rx) = tokio::sync::watch::channel(false);
            let stale_slot = super::ReceiveSlotGuard::new(state.clone(), 99, stale_tx);
            stale_slot.finish().await;
            assert!(*stale_rx.borrow_and_update());
            assert_eq!(state.lock().await.current_receive_id, Some(1));

            // Finishing slot 1 clears the slot and unblocks waiters.
            slot1.finish().await;
            assert!(done_rx1.wait_for(|&done| done).await.is_ok());
            let guard = state.lock().await;
            assert!(guard.current_receive_id.is_none());
            assert!(guard.current_receive_cancel.is_none());
            assert!(guard.current_receive_hash.is_none());
            assert!(guard.current_receive_done.is_none());
        });
    }
}
