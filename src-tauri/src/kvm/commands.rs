//! Tauri IPC command entrypoints for DashBeam Cross-Screen KVM.

use std::sync::Arc;

use engine::KvmEdge;
use tauri::State;

use super::manager::KvmManager;
use super::types::{KvmPermissionStatus, KvmPreferences, KvmStateSnapshot};

#[tauri::command]
pub async fn kvm_get_state(
    manager: State<'_, Arc<KvmManager>>,
) -> Result<KvmStateSnapshot, String> {
    Ok(manager.inner().get_state_snapshot().await)
}

#[tauri::command]
pub async fn kvm_update_preferences(
    manager: State<'_, Arc<KvmManager>>,
    preferences: KvmPreferences,
) -> Result<KvmStateSnapshot, String> {
    manager.inner().update_preferences(preferences).await
}

#[tauri::command]
pub async fn kvm_update_remote_layout(
    manager: State<'_, Arc<KvmManager>>,
    remote_id: String,
    edge: KvmEdge,
    offset: i32,
    enabled: Option<bool>,
) -> Result<KvmStateSnapshot, String> {
    manager
        .inner()
        .update_remote_layout(remote_id, edge, offset, enabled)
        .await
}

#[tauri::command]
pub async fn kvm_check_permissions(
    manager: State<'_, Arc<KvmManager>>,
) -> Result<KvmPermissionStatus, String> {
    Ok(manager.inner().check_permissions().await)
}

#[tauri::command]
pub async fn kvm_request_permissions(
    manager: State<'_, Arc<KvmManager>>,
) -> Result<KvmPermissionStatus, String> {
    Ok(manager.inner().request_permissions().await)
}

#[tauri::command]
pub fn kvm_open_permission_settings(
    manager: State<'_, Arc<KvmManager>>,
    kind: String,
) -> Result<(), String> {
    manager.inner().open_permission_settings(&kind)
}

#[tauri::command]
pub async fn kvm_respond_auth(
    manager: State<'_, Arc<KvmManager>>,
    peer_id: String,
    allow: bool,
    remember: bool,
) -> Result<KvmStateSnapshot, String> {
    manager.inner().respond_auth(peer_id, allow, remember).await
}

#[tauri::command]
pub async fn kvm_revoke_trusted_controller(
    manager: State<'_, Arc<KvmManager>>,
    peer_id: String,
) -> Result<KvmStateSnapshot, String> {
    manager.inner().revoke_trusted_controller(peer_id).await
}

#[tauri::command]
pub async fn kvm_switch_to_remote(
    manager: State<'_, Arc<KvmManager>>,
    remote_id: String,
) -> Result<(), String> {
    manager.inner().switch_to_remote(remote_id).await
}

#[tauri::command]
pub async fn kvm_release_control(
    manager: State<'_, Arc<KvmManager>>,
) -> Result<KvmStateSnapshot, String> {
    manager.inner().release_control().await
}

#[tauri::command]
pub async fn kvm_send_text_input(
    manager: State<'_, Arc<KvmManager>>,
    text: String,
) -> Result<(), String> {
    manager.inner().send_text_input(text).await
}

#[tauri::command]
pub fn kvm_preview_edge_glow(
    manager: State<'_, Arc<KvmManager>>,
    edge: KvmEdge,
    anchor_percent: f64,
    target_name: String,
) -> Result<(), String> {
    manager
        .inner()
        .preview_edge_glow(edge, anchor_percent, target_name);
    Ok(())
}
