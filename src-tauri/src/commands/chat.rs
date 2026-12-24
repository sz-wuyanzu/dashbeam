use super::transfer::ReceiveChatSync;
use super::{app_state_node, common_existing_target, require_node_arc};
use crate::state::AppStateMutex;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::{Emitter, State};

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

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn chat_list_messages_page(
    peer_endpoint_id: String,
    limit: usize,
    before_created_at: Option<u64>,
    before_id: Option<String>,
    chat_store: State<'_, Arc<engine::ChatStore>>,
) -> Result<engine::ChatMessagePage<engine::ChatMessageRecord>, String> {
    chat_store
        .list_messages_page(
            &peer_endpoint_id,
            limit,
            before_created_at,
            before_id.as_deref(),
        )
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
pub async fn chat_list_group_messages_page(
    group_id: String,
    limit: usize,
    before_created_at: Option<u64>,
    before_id: Option<String>,
    chat_store: State<'_, Arc<engine::ChatStore>>,
) -> Result<engine::ChatMessagePage<engine::ChatGroupMessageRecord>, String> {
    chat_store
        .list_group_messages_page(&group_id, limit, before_created_at, before_id.as_deref())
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
pub const MAX_CHAT_IMAGE_BATCH: usize = 9;

#[cfg(any(target_os = "macos", test))]
pub(super) fn is_heic_path(path: &std::path::Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("heic" | "heif")
    )
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
fn is_previewable_image_path(path: &std::path::Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "heic" | "heif")
    )
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
pub(super) fn generate_chat_image_data_url(file_path: &std::path::Path) -> Option<String> {
    generate_chat_image_data_url_with_max(file_path, 640)
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
pub(super) fn generate_chat_image_data_url_with_max(
    file_path: &std::path::Path,
    max_dimension: u32,
) -> Option<String> {
    use base64::{engine::general_purpose, Engine as _};
    use image::codecs::jpeg::JpegEncoder;
    use image::ImageDecoder;
    use std::io::Cursor;

    if !file_path.is_file() {
        return None;
    }
    let reader = image::ImageReader::open(file_path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(decoder).ok()?;
    img.apply_orientation(orientation);
    let thumb = if img.width() > max_dimension || img.height() > max_dimension {
        img.thumbnail(max_dimension, max_dimension)
    } else {
        img
    };
    let mut buf = Cursor::new(Vec::new());
    let mut encoder = JpegEncoder::new_with_quality(&mut buf, 78);
    encoder.encode_image(&thumb).ok()?;
    let b64 = general_purpose::STANDARD.encode(buf.into_inner());
    Some(format!("data:image/jpeg;base64,{b64}"))
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingChatImageInfo {
    pub path: String,
    pub original_path: String,
    pub name: String,
    pub size_bytes: u64,
    pub converted_from_heic: bool,
    pub thumbnail_data_url: Option<String>,
}

#[cfg(target_os = "macos")]
fn convert_heic_to_jpeg_temp(source: &std::path::Path) -> Result<PathBuf, String> {
    let dir = engine::storage::temp_dir().join(format!(
        "{}heic-{}",
        engine::storage::SEND_DIR_PREFIX,
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let stem = source
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("photo");
    let dest = dir.join(format!("{stem}.jpg"));
    let output = std::process::Command::new("/usr/bin/sips")
        .args(["-s", "format", "jpeg", "-s", "formatOptions", "90"])
        .arg(source)
        .arg("--out")
        .arg(&dest)
        .output()
        .map_err(|e| format!("Failed to launch sips for HEIC conversion: {e}"))?;
    if !output.status.success() || !dest.is_file() {
        let _ = std::fs::remove_dir_all(&dir);
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("HEIC conversion failed: {}", stderr.trim()));
    }
    Ok(dest)
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
fn inspect_pending_image_path(raw_path: &str) -> Result<PendingChatImageInfo, String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err("Image path is empty".to_string());
    }
    let source = PathBuf::from(trimmed);
    if !source.is_file() {
        return Err(format!("Image file does not exist: {trimmed}"));
    }

    #[cfg(target_os = "macos")]
    let (effective_path, converted_from_heic) = if is_heic_path(&source) {
        if let Ok(converted) = convert_heic_to_jpeg_temp(&source) {
            (converted, true)
        } else {
            (source.clone(), false)
        }
    } else {
        (source.clone(), false)
    };

    #[cfg(not(target_os = "macos"))]
    let (effective_path, converted_from_heic) = (source.clone(), false);

    let size_bytes = std::fs::metadata(&effective_path)
        .map(|m| m.len())
        .map_err(|e| e.to_string())?;
    let name = effective_path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("photo")
        .to_string();
    let thumbnail_data_url = generate_chat_image_data_url_with_max(&effective_path, 320);

    Ok(PendingChatImageInfo {
        path: effective_path.to_string_lossy().into_owned(),
        original_path: trimmed.to_string(),
        name,
        size_bytes,
        converted_from_heic,
        thumbnail_data_url,
    })
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn chat_inspect_pending_images(
    paths: Vec<String>,
) -> Result<Vec<PendingChatImageInfo>, String> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    if paths.len() > MAX_CHAT_IMAGE_BATCH {
        return Err(format!(
            "At most {MAX_CHAT_IMAGE_BATCH} images can be prepared at once"
        ));
    }
    tokio::task::spawn_blocking(move || {
        paths
            .iter()
            .map(|p| inspect_pending_image_path(p))
            .collect::<Result<Vec<_>, String>>()
    })
    .await
    .map_err(|e| e.to_string())?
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
pub(super) fn sync_received_chat_attachment(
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

        let staged = super::super::clipboard::write_staged_clipboard_image(
            &dir,
            b"pngbytes",
            Some("image/webp"),
        )
        .unwrap();
        assert!(staged.exists());
        assert_eq!(staged.extension().and_then(|e| e.to_str()), Some("webp"));
        assert!(staged
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with(engine::storage::SEND_DIR_PREFIX)));
        assert!(super::super::clipboard::write_staged_clipboard_image(
            &dir,
            &[],
            Some("image/png")
        )
        .is_err());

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
    fn validates_heic_detection_exif_orientation_and_batch_inspection() {
        use std::io::Write;

        assert!(super::is_heic_path(std::path::Path::new("/tmp/a.HEIC")));
        assert!(super::is_heic_path(std::path::Path::new("/tmp/b.heif")));
        assert!(!super::is_heic_path(std::path::Path::new("/tmp/c.jpg")));
        assert!(super::is_previewable_image_path(std::path::Path::new(
            "/tmp/a.heic"
        )));
        assert!(super::is_previewable_image_path(std::path::Path::new(
            "/tmp/b.HEIF"
        )));

        let dir = unique_temp_dir("pending-images");
        let jpg_path = dir.join("wide.jpg");
        let src = image::RgbImage::from_pixel(40, 20, image::Rgb([30, 120, 220]));
        src.save(&jpg_path).unwrap();

        // Inject minimal APP1 EXIF segment with Orientation = 6 (90 deg CW).
        let raw_jpg = std::fs::read(&jpg_path).unwrap();
        assert_eq!(&raw_jpg[0..2], &[0xFF, 0xD8]);
        let mut exif_payload: Vec<u8> = Vec::new();
        exif_payload.extend_from_slice(b"Exif\0\0");
        // Little-endian TIFF header
        exif_payload.extend_from_slice(b"II");
        exif_payload.extend_from_slice(&42u16.to_le_bytes());
        exif_payload.extend_from_slice(&8u32.to_le_bytes());
        // IFD0: 1 entry -> Orientation (0x0112), SHORT (3), count 1, value 6
        exif_payload.extend_from_slice(&1u16.to_le_bytes());
        exif_payload.extend_from_slice(&0x0112u16.to_le_bytes());
        exif_payload.extend_from_slice(&3u16.to_le_bytes());
        exif_payload.extend_from_slice(&1u32.to_le_bytes());
        exif_payload.extend_from_slice(&6u16.to_le_bytes());
        exif_payload.extend_from_slice(&0u16.to_le_bytes());
        // Next IFD offset = 0
        exif_payload.extend_from_slice(&0u32.to_le_bytes());

        let rotated_path = dir.join("rotated.jpg");
        let mut out = std::fs::File::create(&rotated_path).unwrap();
        out.write_all(&[0xFF, 0xD8, 0xFF, 0xE1]).unwrap();
        let seg_len = (exif_payload.len() + 2) as u16;
        out.write_all(&seg_len.to_be_bytes()).unwrap();
        out.write_all(&exif_payload).unwrap();
        out.write_all(&raw_jpg[2..]).unwrap();
        drop(out);

        let thumb_url = super::generate_chat_image_data_url_with_max(&rotated_path, 320)
            .expect("rotated jpeg should produce thumbnail");
        let b64 = thumb_url
            .strip_prefix("data:image/jpeg;base64,")
            .expect("should be jpeg data url");
        use base64::{engine::general_purpose, Engine as _};
        let thumb_bytes = general_purpose::STANDARD.decode(b64).unwrap();
        let decoded = image::load_from_memory(&thumb_bytes).unwrap();
        // Original 40x20 rotated 90 deg CW becomes portrait 20x40.
        assert_eq!((decoded.width(), decoded.height()), (20, 40));

        let inspected = super::inspect_pending_image_path(&rotated_path.to_string_lossy()).unwrap();
        assert_eq!(inspected.name, "rotated.jpg");
        assert!(!inspected.converted_from_heic);
        assert!(inspected.size_bytes > 0);
        assert!(inspected.thumbnail_data_url.is_some());

        assert!(
            super::inspect_pending_image_path(&dir.join("missing.jpg").to_string_lossy()).is_err()
        );

        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            assert!(super::chat_inspect_pending_images(Vec::new())
                .await
                .unwrap()
                .is_empty());
            let too_many: Vec<String> = (0..=super::MAX_CHAT_IMAGE_BATCH)
                .map(|i| dir.join(format!("{i}.jpg")).to_string_lossy().into_owned())
                .collect();
            assert!(super::chat_inspect_pending_images(too_many).await.is_err());
        });

        let _ = std::fs::remove_dir_all(&dir);
    }
}
