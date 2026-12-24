use super::persisted_settings::{
    effective_discoverability, load_persisted_discoverability, load_persisted_discovery,
    load_persisted_proxy, load_persisted_relay, resolve_startup_relay_mode,
};
use super::{name_peer, require_node_arc, share_recorder, TauriEventEmitter};
use crate::state::AppStateMutex;
use engine::{
    build_discovery_mode, build_proxy_mode, resolve_relay_mode_with_fallback_and_proxy, AppHandle,
    DeviceInfo, Discoverability, DiscoveryConfigArg, DiscoveryModeOption, NearbyDevice,
    NodeService, PairedDevice, PairedDeviceInfo, ProxyConfigArg, RelayConfigArg, TransferPeer,
};
use std::sync::Arc;
use tauri::{Manager, State};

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
    let node = {
        let guard = state.lock().await;
        require_node_arc(&guard)?
    };
    Ok(node.device_info())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn set_device_display_name(
    display_name: String,
    state: State<'_, AppStateMutex>,
) -> Result<DeviceInfo, String> {
    let node = {
        let guard = state.lock().await;
        require_node_arc(&guard)?
    };
    node.set_device_display_name(&display_name)
        .map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn set_device_avatar(
    image_base64: String,
    state: State<'_, AppStateMutex>,
) -> Result<DeviceInfo, String> {
    let bytes = engine::decode_avatar_base64(&image_base64).map_err(|e| e.to_string())?;
    let node = {
        let guard = state.lock().await;
        require_node_arc(&guard)?
    };
    node.set_device_avatar(&bytes).map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn clear_device_avatar(state: State<'_, AppStateMutex>) -> Result<DeviceInfo, String> {
    let node = {
        let guard = state.lock().await;
        require_node_arc(&guard)?
    };
    node.clear_device_avatar().map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn get_avatar_data_url(
    endpoint_id: String,
    state: State<'_, AppStateMutex>,
) -> Result<Option<String>, String> {
    let node = {
        let guard = state.lock().await;
        require_node_arc(&guard)?
    };
    node.get_avatar_data_url(&endpoint_id)
        .map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn get_all_avatars(
    state: State<'_, AppStateMutex>,
) -> Result<std::collections::HashMap<String, String>, String> {
    let node = {
        let guard = state.lock().await;
        require_node_arc(&guard)?
    };
    node.get_all_avatar_data_urls().map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn rename_paired_device(
    endpoint_id: String,
    display_name: String,
    state: State<'_, AppStateMutex>,
) -> Result<PairedDevice, String> {
    let node = {
        let guard = state.lock().await;
        require_node_arc(&guard)?
    };
    node.rename_paired(&endpoint_id, &display_name)
        .map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn clear_paired_device_alias(
    endpoint_id: String,
    state: State<'_, AppStateMutex>,
) -> Result<PairedDeviceInfo, String> {
    let node = {
        let guard = state.lock().await;
        require_node_arc(&guard)?
    };
    node.clear_paired_alias(&endpoint_id)
        .map_err(|e| e.to_string())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn trust_paired_device(
    endpoint_id: String,
    trust: bool,
    state: State<'_, AppStateMutex>,
) -> Result<PairedDeviceInfo, String> {
    let node = {
        let guard = state.lock().await;
        require_node_arc(&guard)?
    };
    node.trust_paired(&endpoint_id, trust)
        .map_err(|e| e.to_string())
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
    let (node, recorder) = {
        let guard = state.lock().await;
        (require_node_arc(&guard)?, share_recorder(&guard))
    };
    // The recipient is known here; `share-peer-connected` carries only an id.
    if let Some(recorder) = recorder {
        recorder.note_invited_peer(name_peer(endpoint_id.clone(), &Some(node.clone())));
    }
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
    let recorder = {
        let guard = state.lock().await;
        share_recorder(&guard)
    };
    if let Some(recorder) = recorder {
        recorder.note_invited_peer(nearby_peer);
    }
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
