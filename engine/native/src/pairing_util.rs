use std::collections::HashMap;
use std::sync::Arc;

use iroh::endpoint::Endpoint;
use iroh::{EndpointAddr, EndpointId, TransportAddr};
use protocol::{apply_options, AddrInfoOptions, AppHandle};

use crate::chat::{ChatGroupMessageRecord, ChatGroupRecord, ChatMessageRecord};
use crate::device_identity::{DeviceInfo, PairedDeviceInfo, PairedDeviceStore};
use protocol::PairedDevice;

pub fn build_control_connect_addr(
    endpoint: &Endpoint,
    remote: EndpointId,
    stored_relay: Option<&str>,
) -> EndpointAddr {
    let mut addr = EndpointAddr::from(remote);
    if let Some(relay) = stored_relay {
        if let Ok(url) = relay.parse() {
            addr.addrs
                .insert(TransportAddr::Relay(protocol::normalize_relay_url(&url)));
        }
    }
    let mut local = endpoint.addr();
    apply_options(&mut local, AddrInfoOptions::Relay);
    if let Some(relay) = local.relay_urls().next() {
        addr.addrs
            .insert(TransportAddr::Relay(protocol::normalize_relay_url(relay)));
    }

    addr
}

/// Emit `paired-invite-received` to the frontend (shared by inbound and outbound readers).
pub fn emit_paired_invite_received(
    app_handle: &AppHandle,
    remote_endpoint_id: &str,
    blob_ticket: &str,
    file_count: u32,
    total_size: u64,
    sender_name: &str,
    chat_attachment: Option<&protocol::ChatInviteAttachment>,
) {
    let mut payload = serde_json::json!({
        "blob_ticket": blob_ticket,
        "file_count": file_count,
        "total_size": total_size,
        "sender_name": sender_name,
        "remote_endpoint_id": remote_endpoint_id,
    });
    if let Some(att) = chat_attachment.cloned().map(protocol::ChatInviteAttachment::sanitized) {
        if let Some(obj) = payload.as_object_mut() {
            if let Ok(val) = serde_json::to_value(&att) {
                obj.insert("chat_attachment".to_string(), val);
            }
        }
    }

    let Some(handle) = app_handle else {
        return;
    };
    let _ = handle.emit_event_with_payload("paired-invite-received", &payload.to_string());
}

/// Emit `device-paired` with the peer's name. The payload is additive —
/// existing listeners ignore it — and lets the shell name the device in an
/// OS notification instead of saying "a device".
pub fn emit_device_paired(app_handle: &AppHandle, display_name: &str) {
    let payload = serde_json::json!({ "display_name": display_name });

    let Some(handle) = app_handle else {
        return;
    };
    let _ = handle.emit_event_with_payload("device-paired", &payload.to_string());
}

/// Emit `nearby-pair-request-received` when an unpaired peer asks to pair (no files).
pub fn emit_nearby_pair_request(
    app_handle: &AppHandle,
    remote_endpoint_id: &str,
    sender_name: &str,
    device_type: &str,
    os: &str,
) {
    let payload = serde_json::json!({
        "remote_endpoint_id": remote_endpoint_id,
        "sender_name": sender_name,
        "device_type": device_type,
        "os": os,
    });

    let Some(handle) = app_handle else {
        return;
    };
    let _ = handle.emit_event_with_payload("nearby-pair-request-received", &payload.to_string());
}

/// Emit `paired-invite-response` so the sender UI can toast accept/decline.
///
/// `fallback_name` covers the Nearby decline case: a peer that declines never
/// becomes a `PairedDevice`, so `paired_store` has no name to resolve.
pub fn emit_paired_invite_response(
    app_handle: &AppHandle,
    paired_store: &PairedDeviceStore,
    remote_endpoint_id: &str,
    response: &str,
    fallback_name: Option<String>,
) {
    let display_name = paired_store
        .get(remote_endpoint_id)
        .ok()
        .flatten()
        .map(|d| d.effective_display_name().to_string())
        .or(fallback_name);
    let payload = serde_json::json!({
        "endpoint_id": remote_endpoint_id,
        "display_name": display_name,
        "response": response,
    });

    let Some(handle) = app_handle else {
        return;
    };
    let _ = handle.emit_event_with_payload("paired-invite-response", &payload.to_string());
}

/// Emit `chat-message-received` when an inbound quick-chat message arrives or updates.
pub fn emit_chat_message_received(
    app_handle: &AppHandle,
    message: &ChatMessageRecord,
    sender_name: &str,
    is_update: bool,
) {
    let payload = serde_json::json!({
        "message": message,
        "sender_name": sender_name,
        "is_update": is_update,
    });

    let Some(handle) = app_handle else {
        return;
    };
    let _ = handle.emit_event_with_payload("chat-message-received", &payload.to_string());
}

/// Emit `chat-group-updated` when a group is created, updated, synced, or left.
pub fn emit_chat_group_updated(
    app_handle: &AppHandle,
    group: &ChatGroupRecord,
    action: &str,
    actor_name: &str,
) {
    let payload = serde_json::json!({
        "group": group,
        "action": action,
        "actor_name": actor_name,
    });

    let Some(handle) = app_handle else {
        return;
    };
    let _ = handle.emit_event_with_payload("chat-group-updated", &payload.to_string());
}

/// Emit `chat-group-message-received` when an inbound/outbound group message arrives or updates.
pub fn emit_chat_group_message_received(
    app_handle: &AppHandle,
    message: &ChatGroupMessageRecord,
    group_name: &str,
    sender_name: &str,
    is_update: bool,
) {
    let payload = serde_json::json!({
        "message": message,
        "group_name": group_name,
        "sender_name": sender_name,
        "is_update": is_update,
    });

    let Some(handle) = app_handle else {
        return;
    };
    let _ = handle.emit_event_with_payload("chat-group-message-received", &payload.to_string());
}

pub fn set_presence(
    presence: &Arc<std::sync::RwLock<HashMap<String, bool>>>,
    app_handle: &AppHandle,
    paired_store: &PairedDeviceStore,
    endpoint_id: &str,
    online: bool,
) {
    let changed = {
        let mut map = presence.write().expect("presence lock");
        let key = endpoint_id.to_lowercase();
        let prev = map.get(&key).copied();
        let changed = prev != Some(online);
        if changed {
            map.insert(key, online);
        }
        changed
    };

    if !changed {
        return;
    }
    let last_seen_at = paired_store
        .get(endpoint_id)
        .ok()
        .flatten()
        .map(|d| d.last_seen_at)
        .unwrap_or(0);
    let payload = serde_json::json!({
        "endpoint_id": endpoint_id,
        "online": online,
        "last_seen_at": last_seen_at,
    });

    if let Some(handle) = app_handle {
        let _ = handle.emit_event_with_payload("paired-device-presence", &payload.to_string());
    }
}

/// Emit `device-profile-updated` when this device's display name or avatar changes.
pub fn emit_device_profile_updated(app_handle: &AppHandle, info: &DeviceInfo) {
    let Some(handle) = app_handle else {
        return;
    };
    if let Ok(payload) = serde_json::to_string(info) {
        let _ = handle.emit_event_with_payload("device-profile-updated", &payload);
    }
}

/// Emit `paired-device-profile-updated` when a paired peer's synced name, local alias, or avatar changes.
pub fn emit_paired_device_profile_updated(
    app_handle: &AppHandle,
    device: &PairedDevice,
    online: bool,
) {
    let Some(handle) = app_handle else {
        return;
    };
    let info = PairedDeviceInfo::from_device(device.clone(), online);
    if let Ok(payload) = serde_json::to_string(&info) {
        let _ = handle.emit_event_with_payload("paired-device-profile-updated", &payload);
    }
}
