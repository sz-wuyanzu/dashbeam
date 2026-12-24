use super::chat::{generate_chat_image_data_url, sync_received_chat_attachment};
use super::{
    app_state_node, build_emitter, get_total_size, name_peer, relay_fallback_event_payload,
    sender_peer_from_ticket,
};
use crate::features::thumbnail::generate_thumbnail;
use crate::history::{partial_store_path_for, CompletionFacts, TransferContext};
use crate::state::{AppStateMutex, ShareHandle};
use engine::{
    build_discovery_mode, build_proxy_mode, download, fetch_metadata,
    resolve_relay_mode_with_fallback_and_proxy, start_share_items, AddrInfoOptions,
    DiscoveryConfigArg, FileMetadata, FilePreviewItem, ProxyConfigArg, ReceiveOptions,
    RelayConfigArg, SendOptions, StagedStores, TransferDirection, TransferHistoryStore,
    TransferPathType, TransferStatus,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::{Emitter, State};

fn path_type_from_mime(mime: Option<&str>) -> Option<TransferPathType> {
    match mime {
        Some("inode/directory") => Some(TransferPathType::Directory),
        Some(_) => Some(TransferPathType::File),
        None => None,
    }
}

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
    let share = {
        let mut app_state = state.lock().await;
        app_state.current_share.take()
    };

    if let Some(mut share) = share {
        if let Some(recorder) = share.recorder.as_ref() {
            // No-op if a terminal event already closed the row.
            recorder.finalize(TransferStatus::Cancelled, CompletionFacts::default(), None);
        }
        share.stop().await?;

        #[cfg(target_os = "android")]
        {
            let path = share._path.clone();
            let _ = tokio::task::spawn_blocking(move || std::fs::remove_dir_all(path)).await;
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use engine::{start_share, RelayModeOption};
    use std::fs;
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
