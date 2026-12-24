//! Platform-neutral abstraction over OS input capture, input injection,
//! screen metrics, and permission checks (`macos.rs`, `windows.rs`, `stub.rs`).

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use engine::{KvmInputEvent, KvmMouseButton, KvmScreenMetrics};

use super::types::KvmPermissionStatus;

#[cfg(target_os = "macos")]
use super::macos as platform_impl;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
use super::stub as platform_impl;
#[cfg(target_os = "windows")]
use super::windows as platform_impl;

/// Magic tag stamped on all KVM-injected input events so our own capture hooks
/// ignore synthetic events and never loop.
pub const KVM_INJECTED_EVENT_TAG: i64 = 0x4442_4B56_4D31; // "DBKVM1"

/// Normalized input event captured from the local Controller OS.
#[derive(Debug, Clone, PartialEq)]
pub enum KvmCapturedEvent {
    PointerMove {
        /// Logical coordinates on the primary display.
        x: f64,
        y: f64,
        /// Relative pointer delta in logical points.
        dx: f64,
        dy: f64,
    },
    MouseButton {
        button: KvmMouseButton,
        pressed: bool,
    },
    Wheel {
        dx: f64,
        dy: f64,
        precise: bool,
    },
    Key {
        hid_usage: u16,
        pressed: bool,
        repeat: bool,
    },
    /// macOS emits a single `EV_FLAGS_CHANGED` per CapsLock toggle; route it
    /// through `CaptureRuntimeState` so ownership never races with `suppression`.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    CapsLockToggle,
    /// Signals that the platform capture hook was temporarily disabled, recreated,
    /// or otherwise lost track of hardware key transitions and held state must be reset.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    ResetState {
        reason: &'static str,
    },
}

/// Tracks every key & mouse button currently held down on the Controlled machine
/// so leaving the screen, disconnecting, or hitting the 1.5s watchdog guarantees
/// every single held key/button is cleanly released (zero stuck keys).
#[derive(Debug, Default)]
pub struct HeldInputState {
    pub keys: HashSet<u16>,
    pub buttons: HashSet<KvmMouseButton>,
    pub last_pointer_x: f64,
    pub last_pointer_y: f64,
}

impl HeldInputState {
    pub fn record_key(&mut self, hid_usage: u16, pressed: bool) {
        if pressed {
            self.keys.insert(hid_usage);
        } else {
            self.keys.remove(&hid_usage);
        }
    }

    pub fn record_button(&mut self, button: KvmMouseButton, pressed: bool) {
        if pressed {
            self.buttons.insert(button);
        } else {
            self.buttons.remove(&button);
        }
    }
}

/// Callback invoked synchronously on the platform capture thread.
/// Returning `true` suppresses/swallows the event locally (used while actively
/// controlling a remote screen); returning `false` lets the local OS handle it.
pub type CaptureCallback = Arc<dyn Fn(KvmCapturedEvent) -> bool + Send + Sync>;

/// Shared atomic flag + anchor coordinate controlling whether the capture hook
/// is currently suppressing local input and forwarding deltas to a remote peer.
#[derive(Debug)]
pub struct CaptureSuppressionState {
    suppressed: AtomicBool,
    anchor: std::sync::Mutex<(f64, f64)>,
    apply_platform: bool,
}

impl Default for CaptureSuppressionState {
    fn default() -> Self {
        Self::new()
    }
}

impl CaptureSuppressionState {
    pub fn new() -> Self {
        Self {
            suppressed: AtomicBool::new(false),
            anchor: std::sync::Mutex::new((0.0, 0.0)),
            apply_platform: true,
        }
    }

    #[cfg(test)]
    pub fn new_for_test(initial_suppressed: bool) -> Self {
        Self {
            suppressed: AtomicBool::new(initial_suppressed),
            anchor: std::sync::Mutex::new((0.0, 0.0)),
            apply_platform: false,
        }
    }

    pub fn is_suppressed(&self) -> bool {
        self.suppressed.load(Ordering::SeqCst)
    }

    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub fn anchor(&self) -> (f64, f64) {
        *self.anchor.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_suppressed(&self, suppressed: bool, anchor: Option<(f64, f64)>) {
        // Only update the capture anchor when entering suppression; passing a
        // return coordinate while unsuppressing must never overwrite the center
        // capture anchor with an edge coordinate.
        if suppressed {
            if let Some(pos) = anchor {
                *self.anchor.lock().unwrap_or_else(|e| e.into_inner()) = pos;
            }
        }
        if self.apply_platform {
            platform_impl::apply_cursor_capture_mode(suppressed, anchor);
        }
        self.suppressed.store(suppressed, Ordering::SeqCst);
    }
}

/// RAII handle owning the OS event-capture thread. Dropping it cleanly tears
/// down the OS hook/tap and always restores cursor association.
pub struct CaptureHandle {
    suppression: Arc<CaptureSuppressionState>,
    inner: Option<platform_impl::PlatformCaptureHandle>,
}

impl CaptureHandle {
    pub fn set_suppressed(&self, suppressed: bool, anchor: Option<(f64, f64)>) {
        self.suppression.set_suppressed(suppressed, anchor);
    }
}

impl Drop for CaptureHandle {
    fn drop(&mut self) {
        // Always release cursor suppression before tearing down the hook so the
        // user's local mouse can NEVER stay locked after shutdown or panic.
        self.suppression.set_suppressed(false, None);
        self.inner.take();
    }
}

pub fn check_permissions() -> KvmPermissionStatus {
    platform_impl::check_permissions()
}

pub fn request_permissions() -> KvmPermissionStatus {
    platform_impl::request_permissions()
}

pub fn open_permission_settings(kind: &str) -> Result<(), String> {
    platform_impl::open_permission_settings(kind)
}

pub fn primary_screen_metrics() -> KvmScreenMetrics {
    platform_impl::primary_screen_metrics().sanitized()
}

pub fn current_cursor_logical() -> Option<(f64, f64)> {
    platform_impl::current_cursor_logical()
}

pub fn is_screen_locked() -> bool {
    platform_impl::is_screen_locked()
}

/// Returns true when the OS session is no longer on the active console desktop
/// and the Controlled host must pause/disconnect (macOS Fast User Switch off-console,
/// or Windows Winlogon/UAC Secure Desktop). On macOS, active-user lock screen stays
/// on-console so KVM keeps the connection alive.
pub fn should_disconnect_for_session_lock() -> bool {
    platform_impl::should_disconnect_for_session_lock()
}

/// Declares local user activity to wake a sleeping or dimmed display on the Controlled
/// host. When `force` is false, platform backends throttle repeated calls.
pub fn wake_display(force: bool) {
    platform_impl::wake_display(force)
}

/// Detects whether macOS Secure Event Input is currently active and, if available,
/// the owning process name (e.g. "1Password", "Terminal", "loginwindow").
pub fn detect_secure_input() -> (bool, Option<String>) {
    platform_impl::detect_secure_input()
}

/// Anchors `HeldInputState` to the current OS pointer coordinates so relative
/// mobile touchpad movement starts seamlessly from where the cursor already is.
pub fn sync_cursor_from_os(screen: KvmScreenMetrics, held: &mut HeldInputState) {
    let logical_w = screen.logical_width().max(320.0);
    let logical_h = screen.logical_height().max(240.0);
    if let Some((x, y)) = current_cursor_logical() {
        held.last_pointer_x = x.clamp(0.0, logical_w - 1.0);
        held.last_pointer_y = y.clamp(0.0, logical_h - 1.0);
    } else {
        held.last_pointer_x = logical_w * 0.5;
        held.last_pointer_y = logical_h * 0.5;
    }
}

pub fn start_capture(
    callback: CaptureCallback,
    suppression: Arc<CaptureSuppressionState>,
) -> Result<CaptureHandle, String> {
    let inner = platform_impl::start_capture(callback, suppression.clone())?;
    Ok(CaptureHandle {
        suppression,
        inner: Some(inner),
    })
}

pub fn inject_event(event: &KvmInputEvent, screen: KvmScreenMetrics, held: &mut HeldInputState) {
    if matches!(event, KvmInputEvent::ReleaseAll) {
        release_all_held(screen, held);
        return;
    }
    platform_impl::inject_event(event, screen, held);
}

pub fn release_all_held(screen: KvmScreenMetrics, held: &mut HeldInputState) {
    let buttons: Vec<KvmMouseButton> = held.buttons.drain().collect();
    for button in buttons {
        platform_impl::inject_event(
            &KvmInputEvent::MouseButton {
                button,
                pressed: false,
            },
            screen,
            held,
        );
    }
    let keys: Vec<u16> = held.keys.drain().collect();
    for hid_usage in keys {
        platform_impl::inject_event(
            &KvmInputEvent::Key {
                hid_usage,
                pressed: false,
                repeat: false,
            },
            screen,
            held,
        );
    }
    held.buttons.clear();
    held.keys.clear();
}

/// Parks the controlled machine's cursor cleanly in the bottom-right corner
/// without ever hiding the OS cursor (so a crash can never leave an invisible cursor).
pub fn park_cursor_bottom_right(screen: KvmScreenMetrics, held: &mut HeldInputState) {
    let rect = super::layout::compute_local_rect("local", screen);
    let parked = super::layout::compute_parked_cursor_point(&rect, 18.0);
    held.last_pointer_x = parked.x;
    held.last_pointer_y = parked.y;
    platform_impl::warp_cursor_logical(parked.x, parked.y);
}

#[cfg(test)]
mod tests {
    use super::CaptureSuppressionState;

    #[test]
    fn unsuppressing_with_return_point_preserves_capture_anchor() {
        let state = CaptureSuppressionState::new_for_test(false);
        state.set_suppressed(true, Some((960.0, 540.0)));
        assert!(state.is_suppressed());
        assert_eq!(state.anchor(), (960.0, 540.0));

        // Returning to a point near the screen edge must not overwrite the
        // center capture anchor.
        state.set_suppressed(false, Some((1898.0, 540.0)));
        assert!(!state.is_suppressed());
        assert_eq!(state.anchor(), (960.0, 540.0));
    }
}
