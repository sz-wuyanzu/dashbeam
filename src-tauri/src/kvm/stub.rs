//! Stub KVM backend for platforms outside Phase 1 scope (macOS ↔ Windows only).

use std::sync::Arc;

use engine::{KvmInputEvent, KvmScreenMetrics};

use super::backend::{CaptureCallback, CaptureSuppressionState, HeldInputState};
use super::types::KvmPermissionStatus;

pub struct PlatformCaptureHandle;

pub fn check_permissions() -> KvmPermissionStatus {
    KvmPermissionStatus {
        supported: false,
        platform: "unsupported".to_string(),
        accessibility_granted: false,
        input_monitoring_granted: false,
        needs_restart_hint: false,
        elevated: false,
        secure_input_enabled: false,
        secure_input_app: None,
    }
}

pub fn request_permissions() -> KvmPermissionStatus {
    check_permissions()
}

pub fn open_permission_settings(_kind: &str) -> Result<(), String> {
    Err("Cross-Screen KVM is currently supported on macOS and Windows only".to_string())
}

pub fn primary_screen_metrics() -> KvmScreenMetrics {
    KvmScreenMetrics::default()
}

pub fn current_cursor_logical() -> Option<(f64, f64)> {
    None
}

pub fn is_screen_locked() -> bool {
    false
}

pub fn should_disconnect_for_session_lock() -> bool {
    false
}

pub fn wake_display(_force: bool) {}

pub fn detect_secure_input() -> (bool, Option<String>) {
    (false, None)
}

pub fn warp_cursor_logical(_x: f64, _y: f64) {}

pub fn apply_cursor_capture_mode(_suppressed: bool, _anchor: Option<(f64, f64)>) {}

pub fn start_capture(
    _callback: CaptureCallback,
    _suppression: Arc<CaptureSuppressionState>,
) -> Result<PlatformCaptureHandle, String> {
    Err("Cross-Screen KVM is currently supported on macOS and Windows only".to_string())
}

pub fn inject_event(_event: &KvmInputEvent, _screen: KvmScreenMetrics, _held: &mut HeldInputState) {
}
