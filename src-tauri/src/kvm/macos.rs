//! Native macOS KVM backend built purely on CoreGraphics (`CGEventTap`,
//! `CGEventPost`, `CGDisplay`) and ApplicationServices (`AXIsProcessTrusted`)
//! with zero C++ dependencies.

use std::ffi::c_void;
use std::os::raw::c_char;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use core_foundation::array::{CFArray, CFArrayRef};
use core_foundation::base::{CFGetTypeID, CFRelease, CFType, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::number::CFNumber;
use core_foundation::string::CFString;
use core_graphics::geometry::{CGPoint, CGRect};
use engine::{KvmInputEvent, KvmMouseButton, KvmScreenMetrics};

use super::backend::{
    CaptureCallback, CaptureSuppressionState, HeldInputState, KvmCapturedEvent,
    KVM_INJECTED_EVENT_TAG,
};
use super::keymap;
use super::types::KvmPermissionStatus;

// ---- Raw CoreGraphics / CoreFoundation / ApplicationServices FFI ----

type CGDirectDisplayID = u32;
type CGDisplayModeRef = *const c_void;
type CGEventRef = *mut c_void;
type CGEventSourceRef = *mut c_void;
type CGEventTapProxy = *mut c_void;
type CFMachPortRef = *mut c_void;
type CFRunLoopRef = *mut c_void;
type CFRunLoopSourceRef = *mut c_void;
type CFStringRef = *const c_void;
type CGEventType = u32;
type CGEventMask = u64;
type CGEventFlags = u64;

const K_CG_SESSION_EVENT_TAP: u32 = 1;
const K_CG_HEAD_INSERT_EVENT_TAP: u32 = 0;
const K_CG_EVENT_TAP_OPTION_DEFAULT: u32 = 0;
const K_CG_HID_EVENT_TAP: u32 = 0;
const K_CG_EVENT_SOURCE_STATE_PRIVATE: i32 = -1;
const K_CG_EVENT_SOURCE_STATE_HID_SYSTEM_STATE: i32 = 1;
const K_CG_SCROLL_EVENT_UNIT_PIXEL: u32 = 0;
const K_CG_SCROLL_EVENT_UNIT_LINE: u32 = 1;
const K_IO_HID_CAPS_LOCK_STATE: u32 = 1;
const K_IO_HID_PARAM_CONNECT_TYPE: u32 = 1;
const K_IOPM_USER_ACTIVE_LOCAL: u32 = 0;

// CGEventType constants
const EV_LEFT_MOUSE_DOWN: CGEventType = 1;
const EV_LEFT_MOUSE_UP: CGEventType = 2;
const EV_RIGHT_MOUSE_DOWN: CGEventType = 3;
const EV_RIGHT_MOUSE_UP: CGEventType = 4;
const EV_MOUSE_MOVED: CGEventType = 5;
const EV_LEFT_MOUSE_DRAGGED: CGEventType = 6;
const EV_RIGHT_MOUSE_DRAGGED: CGEventType = 7;
const EV_KEY_DOWN: CGEventType = 10;
const EV_KEY_UP: CGEventType = 11;
const EV_FLAGS_CHANGED: CGEventType = 12;
const EV_SCROLL_WHEEL: CGEventType = 22;
const EV_OTHER_MOUSE_DOWN: CGEventType = 25;
const EV_OTHER_MOUSE_UP: CGEventType = 26;
const EV_OTHER_MOUSE_DRAGGED: CGEventType = 27;
const EV_TAP_DISABLED_BY_TIMEOUT: CGEventType = 0xFFFF_FFFE;
const EV_TAP_DISABLED_BY_USER_INPUT: CGEventType = 0xFFFF_FFFF;

// CGEventField constants
const FIELD_MOUSE_EVENT_BUTTON_NUMBER: u32 = 3;
const FIELD_MOUSE_EVENT_CLICK_STATE: u32 = 1;
const FIELD_MOUSE_EVENT_DELTA_X: u32 = 4;
const FIELD_MOUSE_EVENT_DELTA_Y: u32 = 5;
const FIELD_KEYBOARD_EVENT_AUTOREPEAT: u32 = 8;
const FIELD_KEYBOARD_EVENT_KEYCODE: u32 = 9;
const FIELD_SCROLL_IS_CONTINUOUS: u32 = 88;
const FIELD_SCROLL_POINT_DELTA_Y: u32 = 96;
const FIELD_SCROLL_POINT_DELTA_X: u32 = 97;
const FIELD_SCROLL_FIXED_PT_DELTA_Y: u32 = 93;
const FIELD_SCROLL_FIXED_PT_DELTA_X: u32 = 94;
const FIELD_EVENT_SOURCE_USER_DATA: u32 = 42;

// CGEventFlags constants
const FLAG_NON_COALESCED: CGEventFlags = 0x0000_0100;
const FLAG_ALPHA_SHIFT: CGEventFlags = 0x0001_0000;
const FLAG_SHIFT: CGEventFlags = 0x0002_0000;
const FLAG_CONTROL: CGEventFlags = 0x0004_0000;
const FLAG_ALTERNATE: CGEventFlags = 0x0008_0000;
const FLAG_COMMAND: CGEventFlags = 0x0010_0000;
const FLAG_NUMERIC_PAD: CGEventFlags = 0x0020_0000;
const FLAG_HELP: CGEventFlags = 0x0040_0000;
const FLAG_SECONDARY_FN: CGEventFlags = 0x0080_0000;

// Device-dependent left/right modifier flags (IOKit NX_DEVICE*)
const DEV_LCTL: CGEventFlags = 0x0000_0001;
const DEV_LSHIFT: CGEventFlags = 0x0000_0002;
const DEV_RSHIFT: CGEventFlags = 0x0000_0004;
const DEV_LCMD: CGEventFlags = 0x0000_0008;
const DEV_RCMD: CGEventFlags = 0x0000_0010;
const DEV_LALT: CGEventFlags = 0x0000_0020;
const DEV_RALT: CGEventFlags = 0x0000_0040;
const DEV_RCTL: CGEventFlags = 0x0000_2000;

type CGEventTapCallBack = extern "C" fn(
    proxy: CGEventTapProxy,
    event_type: CGEventType,
    event: CGEventRef,
    user_info: *mut c_void,
) -> CGEventRef;

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> bool;
    fn AXIsProcessTrustedWithOptions(options: CFTypeRef) -> bool;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGPreflightListenEventAccess() -> bool;
    fn CGRequestListenEventAccess() -> bool;

    fn CGMainDisplayID() -> CGDirectDisplayID;
    fn CGDisplayIsAsleep(display: CGDirectDisplayID) -> u32;
    fn CGGetActiveDisplayList(
        max_displays: u32,
        active_displays: *mut CGDirectDisplayID,
        display_count: *mut u32,
    ) -> i32;
    fn CGDisplayBounds(display: CGDirectDisplayID) -> CGRect;
    fn CGDisplayCopyDisplayMode(display: CGDirectDisplayID) -> CGDisplayModeRef;
    fn CGDisplayModeGetPixelWidth(mode: CGDisplayModeRef) -> usize;
    fn CGDisplayModeGetPixelHeight(mode: CGDisplayModeRef) -> usize;
    fn CGDisplayModeRelease(mode: CGDisplayModeRef);
    fn CGSessionCopyCurrentDictionary() -> CFDictionaryRef;

    fn CGAssociateMouseAndMouseCursorPosition(connected: i32) -> i32;
    fn CGWarpMouseCursorPosition(new_cursor_position: CGPoint) -> i32;

    fn CGEventTapCreate(
        tap: u32,
        place: u32,
        options: u32,
        events_of_interest: CGEventMask,
        callback: CGEventTapCallBack,
        user_info: *mut c_void,
    ) -> CFMachPortRef;
    fn CGEventTapEnable(tap: CFMachPortRef, enable: bool);
    fn CGEventTapIsEnabled(tap: CFMachPortRef) -> bool;

    fn CGEventSourceCreate(state_id: i32) -> CGEventSourceRef;
    fn CGEventSourceSetLocalEventsSuppressionInterval(source: CGEventSourceRef, seconds: f64);
    fn CGEventSourceFlagsState(state_id: i32) -> CGEventFlags;
    fn CGEventCreate(source: CGEventSourceRef) -> CGEventRef;
    fn CGEventCreateMouseEvent(
        source: CGEventSourceRef,
        mouse_type: CGEventType,
        mouse_cursor_position: CGPoint,
        mouse_button: u32,
    ) -> CGEventRef;
    fn CGEventCreateKeyboardEvent(
        source: CGEventSourceRef,
        virtual_key: u16,
        key_down: bool,
    ) -> CGEventRef;
    fn CGEventKeyboardSetUnicodeString(
        event: CGEventRef,
        string_length: usize,
        unicode_string: *const u16,
    );
    fn CGEventCreateScrollWheelEvent2(
        source: CGEventSourceRef,
        units: u32,
        wheel_count: u32,
        wheel1: i32,
        wheel2: i32,
        wheel3: i32,
    ) -> CGEventRef;
    fn CGEventPost(tap: u32, event: CGEventRef);
    fn CGEventSetType(event: CGEventRef, event_type: CGEventType);
    fn CGEventGetLocation(event: CGEventRef) -> CGPoint;
    fn CGEventGetFlags(event: CGEventRef) -> CGEventFlags;
    fn CGEventSetFlags(event: CGEventRef, flags: CGEventFlags);
    fn CGEventGetIntegerValueField(event: CGEventRef, field: u32) -> i64;
    fn CGEventSetIntegerValueField(event: CGEventRef, field: u32, value: i64);
    fn CGEventGetDoubleValueField(event: CGEventRef, field: u32) -> f64;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFRunLoopCommonModes: CFStringRef;
    static kCFRunLoopDefaultMode: CFStringRef;
    fn CFMachPortCreateRunLoopSource(
        allocator: *const c_void,
        port: CFMachPortRef,
        order: isize,
    ) -> CFRunLoopSourceRef;
    fn CFMachPortIsValid(port: CFMachPortRef) -> u8;
    fn CFMachPortInvalidate(port: CFMachPortRef);
    fn CFRunLoopGetCurrent() -> CFRunLoopRef;
    fn CFRunLoopAddSource(rl: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFStringRef);
    fn CFRunLoopRemoveSource(rl: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFStringRef);
    fn CFRunLoopRunInMode(
        mode: CFStringRef,
        seconds: f64,
        return_after_source_handled: bool,
    ) -> i32;
    fn CFRunLoopStop(rl: CFRunLoopRef);
    fn CFRunLoopWakeUp(rl: CFRunLoopRef);
    fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
}

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOServiceMatching(name: *const c_char) -> *mut c_void;
    fn IOServiceGetMatchingService(main_port: u32, matching: *mut c_void) -> u32;
    fn IOServiceOpen(service: u32, owning_task: u32, conn_type: u32, connect: *mut u32) -> i32;
    fn IOServiceClose(connect: u32) -> i32;
    fn IOObjectRelease(object: u32) -> i32;
    fn IOHIDGetModifierLockState(handle: u32, selector: u32, state: *mut bool) -> i32;
    fn IOHIDSetModifierLockState(handle: u32, selector: u32, state: bool) -> i32;
    fn IOPMAssertionDeclareUserActivity(
        assertion_name: CFStringRef,
        user_type: u32,
        assertion_id: *mut u32,
    ) -> i32;
    fn IORegistryGetRootEntry(main_port: u32) -> u32;
    fn IORegistryEntryCreateCFProperty(
        entry: u32,
        key: CFStringRef,
        allocator: *const c_void,
        options: u32,
    ) -> CFTypeRef;
}

#[link(name = "Carbon", kind = "framework")]
extern "C" {
    fn IsSecureEventInputEnabled() -> u8;
}

extern "C" {
    static mach_task_self_: u32;
    fn proc_name(pid: i32, buffer: *mut c_void, buffersize: u32) -> i32;
}

fn process_name_for_pid(pid: i32) -> Option<String> {
    if pid <= 0 {
        return None;
    }
    let mut buf = [0u8; 256];
    let len = unsafe { proc_name(pid, buf.as_mut_ptr() as *mut c_void, buf.len() as u32) };
    if len <= 0 {
        return None;
    }
    let slice_len = (len as usize).min(buf.len());
    let end = buf[..slice_len]
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(slice_len);
    let name = String::from_utf8_lossy(&buf[..end]).trim().to_string();
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

fn secure_input_owner_pid() -> Option<i32> {
    unsafe {
        let root = IORegistryGetRootEntry(0);
        if root == 0 {
            return None;
        }
        let key = CFString::new("IOConsoleUsers");
        let prop_ref = IORegistryEntryCreateCFProperty(
            root,
            key.as_concrete_TypeRef() as CFStringRef,
            ptr::null(),
            0,
        );
        let _ = IOObjectRelease(root);
        if prop_ref.is_null() {
            return None;
        }
        let prop = CFType::wrap_under_create_rule(prop_ref);
        if prop.type_of() != CFArray::<*const c_void>::type_id() {
            return None;
        }
        let users: CFArray<*const c_void> =
            CFArray::wrap_under_get_rule(prop.as_CFTypeRef() as CFArrayRef);
        let pid_key = CFString::new("kCGSSessionSecureInputPID");
        let console_key = CFString::new("kCGSSessionOnConsoleKey");
        let dict_type_id = CFDictionary::<CFString, CFType>::type_id();
        let mut fallback_pid = None;
        for entry_ptr in users.iter() {
            let ptr_val = *entry_ptr;
            if ptr_val.is_null() || CFGetTypeID(ptr_val as CFTypeRef) != dict_type_id {
                continue;
            }
            let dict =
                CFDictionary::<CFString, CFType>::wrap_under_get_rule(ptr_val as CFDictionaryRef);
            if let Some(pid_val) = dict.find(&pid_key) {
                if let Some(pid_num) = pid_val.downcast::<CFNumber>() {
                    if let Some(pid) = pid_num.to_i32() {
                        if pid > 0 {
                            let on_console = dict
                                .find(&console_key)
                                .and_then(|v| cf_type_as_bool(&v))
                                .unwrap_or(false);
                            if on_console {
                                return Some(pid);
                            }
                            if fallback_pid.is_none() {
                                fallback_pid = Some(pid);
                            }
                        }
                    }
                }
            }
        }
        fallback_pid
    }
}

pub fn detect_secure_input() -> (bool, Option<String>) {
    let enabled = unsafe { IsSecureEventInputEnabled() != 0 };
    if !enabled {
        return (false, None);
    }
    let owner = secure_input_owner_pid().and_then(process_name_for_pid);
    (true, owner)
}

pub fn check_permissions() -> KvmPermissionStatus {
    let accessibility_granted = unsafe { AXIsProcessTrusted() };
    let input_monitoring_granted = unsafe { CGPreflightListenEventAccess() };
    let (secure_input_enabled, secure_input_app) = detect_secure_input();
    KvmPermissionStatus {
        supported: true,
        platform: "macos".to_string(),
        accessibility_granted,
        input_monitoring_granted,
        needs_restart_hint: !(accessibility_granted && input_monitoring_granted),
        elevated: false,
        secure_input_enabled,
        secure_input_app,
    }
}

fn cf_type_as_bool(val: &CFType) -> Option<bool> {
    if let Some(b) = val.downcast::<CFBoolean>() {
        return Some(bool::from(b));
    }
    if let Some(n) = val.downcast::<CFNumber>() {
        return n.to_i64().map(|v| v != 0);
    }
    None
}

fn session_console_flags() -> (bool, bool) {
    unsafe {
        let dict_ref = CGSessionCopyCurrentDictionary();
        if dict_ref.is_null() {
            return (false, true);
        }
        let dict: CFDictionary<CFString, CFType> = CFDictionary::wrap_under_create_rule(dict_ref);
        let locked_key = CFString::new("CGSSessionScreenIsLocked");
        let screen_locked = dict
            .find(&locked_key)
            .and_then(|val| cf_type_as_bool(&val))
            .unwrap_or(false);
        // Apple's CGSession.h defines `kCGSessionOnConsoleKey` as CFSTR("kCGSSessionOnConsoleKey").
        let console_key = CFString::new("kCGSSessionOnConsoleKey");
        let on_console = dict
            .find(&console_key)
            .and_then(|val| cf_type_as_bool(&val))
            .unwrap_or(true);
        (screen_locked, on_console)
    }
}

pub fn is_screen_locked() -> bool {
    session_console_flags().0
}

/// Returns true only when this macOS user session has moved off the active
/// console (e.g. Fast User Switch). An active-user lock screen stays on
/// console so the KVM connection remains alive and can wake/unlock smoothly.
pub fn should_disconnect_for_session_lock() -> bool {
    !session_console_flags().1
}

struct DisplayWakeState {
    assertion_id: u32,
    last_declared: Option<Instant>,
}

static DISPLAY_WAKE_STATE: OnceLock<Mutex<DisplayWakeState>> = OnceLock::new();
const DISPLAY_WAKE_THROTTLE: Duration = Duration::from_secs(3);

pub fn wake_display(force: bool) {
    let state_lock = DISPLAY_WAKE_STATE.get_or_init(|| {
        Mutex::new(DisplayWakeState {
            assertion_id: 0,
            last_declared: None,
        })
    });
    let mut state = state_lock.lock().unwrap_or_else(|e| e.into_inner());

    let asleep = unsafe { CGDisplayIsAsleep(CGMainDisplayID()) != 0 };
    if !force && !asleep {
        if state
            .last_declared
            .is_some_and(|t| t.elapsed() < DISPLAY_WAKE_THROTTLE)
        {
            return;
        }
    } else if !force
        && state
            .last_declared
            .is_some_and(|t| t.elapsed() < Duration::from_millis(500))
    {
        return;
    }

    let reason = CFString::new("DashBeam KVM remote activity");
    let mut id = state.assertion_id;
    let kr = unsafe {
        IOPMAssertionDeclareUserActivity(
            reason.as_concrete_TypeRef() as CFStringRef,
            K_IOPM_USER_ACTIVE_LOCAL,
            &mut id,
        )
    };
    if kr == 0 {
        state.assertion_id = id;
        state.last_declared = Some(Instant::now());
    }
}

pub fn request_permissions() -> KvmPermissionStatus {
    unsafe {
        let key = CFString::new("AXTrustedCheckOptionPrompt");
        let val = CFBoolean::true_value();
        let dict = CFDictionary::from_CFType_pairs(&[(key.as_CFType(), val.as_CFType())]);
        let _ = AXIsProcessTrustedWithOptions(dict.as_concrete_TypeRef() as CFTypeRef);
        let _ = CGRequestListenEventAccess();
    }
    check_permissions()
}

pub fn open_permission_settings(kind: &str) -> Result<(), String> {
    let url = match kind {
        "input_monitoring" => {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent"
        }
        _ => "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
    };
    std::process::Command::new("open")
        .arg(url)
        .status()
        .map_err(|e| format!("failed to open macOS System Settings: {e}"))?;
    Ok(())
}

static VIRTUAL_ORIGIN_X_BITS: AtomicU64 = AtomicU64::new(0);
static VIRTUAL_ORIGIN_Y_BITS: AtomicU64 = AtomicU64::new(0);

fn store_virtual_origin(x: f64, y: f64) {
    let sx = if x.is_finite() { x } else { 0.0 };
    let sy = if y.is_finite() { y } else { 0.0 };
    VIRTUAL_ORIGIN_X_BITS.store(sx.to_bits(), Ordering::Relaxed);
    VIRTUAL_ORIGIN_Y_BITS.store(sy.to_bits(), Ordering::Relaxed);
}

fn load_virtual_origin() -> (f64, f64) {
    let x = f64::from_bits(VIRTUAL_ORIGIN_X_BITS.load(Ordering::Relaxed));
    let y = f64::from_bits(VIRTUAL_ORIGIN_Y_BITS.load(Ordering::Relaxed));
    (
        if x.is_finite() { x } else { 0.0 },
        if y.is_finite() { y } else { 0.0 },
    )
}

fn union_rects(rects: &[CGRect]) -> Option<CGRect> {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    let mut found = false;

    for r in rects {
        if !r.origin.x.is_finite()
            || !r.origin.y.is_finite()
            || !r.size.width.is_finite()
            || !r.size.height.is_finite()
            || r.size.width <= 0.0
            || r.size.height <= 0.0
        {
            continue;
        }
        min_x = min_x.min(r.origin.x);
        min_y = min_y.min(r.origin.y);
        max_x = max_x.max(r.origin.x + r.size.width);
        max_y = max_y.max(r.origin.y + r.size.height);
        found = true;
    }

    if !found {
        return None;
    }

    Some(CGRect::new(
        &CGPoint::new(min_x, min_y),
        &core_graphics::geometry::CGSize::new((max_x - min_x).max(1.0), (max_y - min_y).max(1.0)),
    ))
}

pub fn primary_screen_metrics() -> KvmScreenMetrics {
    unsafe {
        let main_id = CGMainDisplayID();
        let main_bounds = CGDisplayBounds(main_id);
        let main_logical_w = main_bounds.size.width.max(320.0);

        let mut displays = [0 as CGDirectDisplayID; 16];
        let mut display_count: u32 = 0;
        let mut bounds_list = Vec::new();
        if CGGetActiveDisplayList(
            displays.len() as u32,
            displays.as_mut_ptr(),
            &mut display_count,
        ) == 0
            && display_count > 0
        {
            let count = (display_count as usize).min(displays.len());
            for &id in &displays[..count] {
                bounds_list.push(CGDisplayBounds(id));
            }
        }
        let union = union_rects(&bounds_list).unwrap_or(main_bounds);
        store_virtual_origin(union.origin.x, union.origin.y);

        let logical_w = union.size.width.max(320.0);
        let logical_h = union.size.height.max(240.0);

        let mode = CGDisplayCopyDisplayMode(main_id);
        let main_pixel_w = if !mode.is_null() {
            let pw = CGDisplayModeGetPixelWidth(mode) as u32;
            let _ = CGDisplayModeGetPixelHeight(mode);
            CGDisplayModeRelease(mode);
            pw
        } else {
            main_logical_w.round() as u32
        };

        let scale = if main_logical_w > 0.0 && main_pixel_w > 0 {
            ((main_pixel_w as f64) / main_logical_w).clamp(1.0, 4.0)
        } else {
            1.0
        };
        let rounded_scale = (scale * 100.0).round() / 100.0;
        let pixel_w = (logical_w * rounded_scale).round().max(320.0) as u32;
        let pixel_h = (logical_h * rounded_scale).round().max(240.0) as u32;

        KvmScreenMetrics {
            width_px: pixel_w,
            height_px: pixel_h,
            scale_factor: rounded_scale,
        }
        .sanitized()
    }
}

pub fn warp_cursor_logical(x: f64, y: f64) {
    let (ox, oy) = load_virtual_origin();
    unsafe {
        let _ = CGWarpMouseCursorPosition(CGPoint::new(x + ox, y + oy));
    }
}

pub fn current_cursor_logical() -> Option<(f64, f64)> {
    let (ox, oy) = load_virtual_origin();
    unsafe {
        let ev = CGEventCreate(ptr::null_mut());
        if ev.is_null() {
            return None;
        }
        let pt = CGEventGetLocation(ev);
        CFRelease(ev as CFTypeRef);
        if pt.x.is_finite() && pt.y.is_finite() {
            Some((pt.x - ox, pt.y - oy))
        } else {
            None
        }
    }
}

pub fn apply_cursor_capture_mode(suppressed: bool, anchor: Option<(f64, f64)>) {
    let _ = primary_screen_metrics();
    let (ox, oy) = load_virtual_origin();
    unsafe {
        if suppressed {
            if let Some((x, y)) = anchor {
                let _ = CGWarpMouseCursorPosition(CGPoint::new(x + ox, y + oy));
            }
            let _ = CGAssociateMouseAndMouseCursorPosition(0);
        } else {
            let _ = CGAssociateMouseAndMouseCursorPosition(1);
            if let Some((x, y)) = anchor {
                let _ = CGWarpMouseCursorPosition(CGPoint::new(x + ox, y + oy));
            }
        }
    }
}

// ---- Event Tap Capture Thread ----

struct TapContext {
    callback: CaptureCallback,
    suppression: Arc<CaptureSuppressionState>,
    stop_requested: Arc<AtomicBool>,
    tap_port: AtomicI64,
    modifier_held_mask: AtomicI64,
}

fn modifier_bit_for_keycode(keycode: u16) -> Option<i64> {
    match keycode {
        0x3B => Some(1 << 0), // LCTRL
        0x3E => Some(1 << 1), // RCTRL
        0x38 => Some(1 << 2), // LSHIFT
        0x3C => Some(1 << 3), // RSHIFT
        0x3A => Some(1 << 4), // LALT
        0x3D => Some(1 << 5), // RALT
        0x37 => Some(1 << 6), // LCMD
        0x36 => Some(1 << 7), // RCMD
        _ => None,
    }
}

fn panic_payload_message(payload: &(dyn std::any::Any + Send)) -> &str {
    if let Some(s) = payload.downcast_ref::<&str>() {
        s
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.as_str()
    } else {
        "unknown panic payload"
    }
}

/// Runs a closure inside `catch_unwind` so a Rust panic can never unwind across
/// an `extern "C"` FFI boundary (which is immediate UB). Returns `fallback` if
/// a panic is caught.
fn catch_ffi_panic<T, F>(fallback: T, f: F) -> T
where
    F: FnOnce() -> T,
{
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(value) => value,
        Err(payload) => {
            tracing::error!(
                panic = %panic_payload_message(payload.as_ref()),
                "caught panic inside macOS KVM C FFI callback; returning fallback"
            );
            fallback
        }
    }
}

extern "C" fn event_tap_callback(
    _proxy: CGEventTapProxy,
    event_type: CGEventType,
    event: CGEventRef,
    user_info: *mut c_void,
) -> CGEventRef {
    catch_ffi_panic(event, || {
        event_tap_callback_inner(event_type, event, user_info)
    })
}

fn event_tap_callback_inner(
    event_type: CGEventType,
    event: CGEventRef,
    user_info: *mut c_void,
) -> CGEventRef {
    if user_info.is_null() || event.is_null() {
        return event;
    }

    let ctx = unsafe { &*(user_info as *const TapContext) };

    if ctx.stop_requested.load(Ordering::Acquire) {
        let raw_tap = ctx.tap_port.load(Ordering::Acquire) as CFMachPortRef;
        if !raw_tap.is_null() {
            unsafe { CGEventTapEnable(raw_tap, false) };
        }
        return event;
    }

    if event_type == EV_TAP_DISABLED_BY_TIMEOUT || event_type == EV_TAP_DISABLED_BY_USER_INPUT {
        let raw_tap = ctx.tap_port.load(Ordering::Acquire) as CFMachPortRef;
        if !raw_tap.is_null() {
            unsafe { CGEventTapEnable(raw_tap, true) };
        }
        ctx.modifier_held_mask.store(0, Ordering::Release);
        let reason = if event_type == EV_TAP_DISABLED_BY_TIMEOUT {
            "macos_tap_disabled_timeout"
        } else {
            "macos_tap_disabled_user_input"
        };
        let _ = (ctx.callback)(KvmCapturedEvent::ResetState { reason });
        return event;
    }

    // Never re-capture synthetic events injected by DashBeam itself.
    let user_data = unsafe { CGEventGetIntegerValueField(event, FIELD_EVENT_SOURCE_USER_DATA) };
    if user_data == KVM_INJECTED_EVENT_TAG {
        return event;
    }

    let captured = match event_type {
        EV_MOUSE_MOVED
        | EV_LEFT_MOUSE_DRAGGED
        | EV_RIGHT_MOUSE_DRAGGED
        | EV_OTHER_MOUSE_DRAGGED => {
            let loc = unsafe { CGEventGetLocation(event) };
            let (ox, oy) = load_virtual_origin();
            let dx = unsafe { CGEventGetDoubleValueField(event, FIELD_MOUSE_EVENT_DELTA_X) };
            let dy = unsafe { CGEventGetDoubleValueField(event, FIELD_MOUSE_EVENT_DELTA_Y) };
            Some(KvmCapturedEvent::PointerMove {
                x: loc.x - ox,
                y: loc.y - oy,
                dx,
                dy,
            })
        }
        EV_LEFT_MOUSE_DOWN => Some(KvmCapturedEvent::MouseButton {
            button: KvmMouseButton::Left,
            pressed: true,
        }),
        EV_LEFT_MOUSE_UP => Some(KvmCapturedEvent::MouseButton {
            button: KvmMouseButton::Left,
            pressed: false,
        }),
        EV_RIGHT_MOUSE_DOWN => Some(KvmCapturedEvent::MouseButton {
            button: KvmMouseButton::Right,
            pressed: true,
        }),
        EV_RIGHT_MOUSE_UP => Some(KvmCapturedEvent::MouseButton {
            button: KvmMouseButton::Right,
            pressed: false,
        }),
        EV_OTHER_MOUSE_DOWN | EV_OTHER_MOUSE_UP => {
            let btn_num =
                unsafe { CGEventGetIntegerValueField(event, FIELD_MOUSE_EVENT_BUTTON_NUMBER) };
            let button = match btn_num {
                2 => KvmMouseButton::Middle,
                3 => KvmMouseButton::Back,
                4 => KvmMouseButton::Forward,
                _ => return event,
            };
            Some(KvmCapturedEvent::MouseButton {
                button,
                pressed: event_type == EV_OTHER_MOUSE_DOWN,
            })
        }
        EV_SCROLL_WHEEL => {
            let continuous =
                unsafe { CGEventGetIntegerValueField(event, FIELD_SCROLL_IS_CONTINUOUS) } != 0;
            let (dx, dy) = if continuous {
                let px_x = unsafe { CGEventGetDoubleValueField(event, FIELD_SCROLL_POINT_DELTA_X) };
                let px_y = unsafe { CGEventGetDoubleValueField(event, FIELD_SCROLL_POINT_DELTA_Y) };
                (px_x, px_y)
            } else {
                let fx =
                    unsafe { CGEventGetDoubleValueField(event, FIELD_SCROLL_FIXED_PT_DELTA_X) };
                let fy =
                    unsafe { CGEventGetDoubleValueField(event, FIELD_SCROLL_FIXED_PT_DELTA_Y) };
                (fx, fy)
            };
            Some(KvmCapturedEvent::Wheel {
                dx,
                dy,
                precise: continuous,
            })
        }
        EV_KEY_DOWN | EV_KEY_UP => {
            let keycode =
                unsafe { CGEventGetIntegerValueField(event, FIELD_KEYBOARD_EVENT_KEYCODE) } as u16;
            let repeat =
                unsafe { CGEventGetIntegerValueField(event, FIELD_KEYBOARD_EVENT_AUTOREPEAT) } != 0;
            keymap::macos_keycode_to_hid(keycode).map(|hid_usage| KvmCapturedEvent::Key {
                hid_usage,
                pressed: event_type == EV_KEY_DOWN,
                repeat,
            })
        }
        EV_FLAGS_CHANGED => {
            let keycode =
                unsafe { CGEventGetIntegerValueField(event, FIELD_KEYBOARD_EVENT_KEYCODE) } as u16;
            if keycode == 0x39 {
                // macOS emits a single EV_FLAGS_CHANGED per CapsLock toggle.
                // Route the decision through `handle_captured_event` so ownership
                // never races with `ctx.suppression.is_suppressed()`.
                let swallow = (ctx.callback)(KvmCapturedEvent::CapsLockToggle);
                return if swallow { ptr::null_mut() } else { event };
            }
            let flags = unsafe { CGEventGetFlags(event) };
            let mask_bit = modifier_bit_for_keycode(keycode);
            let was_held = mask_bit
                .is_some_and(|bit| (ctx.modifier_held_mask.load(Ordering::Acquire) & bit) != 0);
            let pressed = modifier_is_pressed_for_keycode(keycode, flags, was_held);
            if let Some(bit) = mask_bit {
                if pressed {
                    ctx.modifier_held_mask.fetch_or(bit, Ordering::Release);
                } else {
                    ctx.modifier_held_mask.fetch_and(!bit, Ordering::Release);
                }
            }
            keymap::macos_keycode_to_hid(keycode).map(|hid_usage| KvmCapturedEvent::Key {
                hid_usage,
                pressed,
                repeat: false,
            })
        }
        _ => None,
    };

    if let Some(ev) = captured {
        let is_key = matches!(ev, KvmCapturedEvent::Key { .. });
        let swallow = (ctx.callback)(ev);
        // For keyboard events, `handle_captured_event` is the single authority on
        // ownership so a key-up for a `KeyOwner::Local` modifier always reaches
        // the local OS even while pointer suppression is active.
        if swallow || (!is_key && ctx.suppression.is_suppressed()) {
            return ptr::null_mut();
        }
    }

    event
}

fn modifier_is_pressed_for_keycode(keycode: u16, flags: CGEventFlags, was_held: bool) -> bool {
    let (indep, dev_this, dev_other) = match keycode {
        0x3B => (FLAG_CONTROL, DEV_LCTL, DEV_RCTL),
        0x3E => (FLAG_CONTROL, DEV_RCTL, DEV_LCTL),
        0x38 => (FLAG_SHIFT, DEV_LSHIFT, DEV_RSHIFT),
        0x3C => (FLAG_SHIFT, DEV_RSHIFT, DEV_LSHIFT),
        0x3A => (FLAG_ALTERNATE, DEV_LALT, DEV_RALT),
        0x3D => (FLAG_ALTERNATE, DEV_RALT, DEV_LALT),
        0x37 => (FLAG_COMMAND, DEV_LCMD, DEV_RCMD),
        0x36 => (FLAG_COMMAND, DEV_RCMD, DEV_LCMD),
        0x39 => return (flags & FLAG_ALPHA_SHIFT) != 0,
        _ => return false,
    };

    // 1. Device-dependent flag present (normal hardware path): trust it directly.
    if (flags & (dev_this | dev_other)) != 0 {
        return (flags & dev_this) != 0;
    }
    // 2. Device-independent flag cleared: this modifier side is definitely released.
    if (flags & indep) == 0 {
        return false;
    }
    // 3. Only the device-independent flag is set (virtual keyboards / IMEs without
    //    DEV_L*/DEV_R* bits): toggle from the prior held state instead of reporting
    //    both left and right sides as pressed simultaneously.
    !was_held
}

pub struct PlatformCaptureHandle {
    run_loop_addr: usize,
    stop_requested: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

fn reap_capture_thread(join: JoinHandle<()>) {
    if join.is_finished() {
        let _ = join.join();
        return;
    }
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn_blocking(move || {
            let _ = join.join();
        });
    } else {
        let _ = join.join();
    }
}

impl PlatformCaptureHandle {
    /// Signals the macOS CGEventTap run loop to stop and reaps the capture
    /// thread without blocking a Tokio worker thread.
    pub fn stop_nonblocking(&mut self) {
        self.stop_requested.store(true, Ordering::SeqCst);
        if self.run_loop_addr != 0 {
            unsafe {
                let rl = self.run_loop_addr as CFRunLoopRef;
                CFRunLoopStop(rl);
                CFRunLoopWakeUp(rl);
                CFRelease(rl as CFTypeRef);
            }
            self.run_loop_addr = 0;
        }
        if let Some(join) = self.join.take() {
            reap_capture_thread(join);
        }
    }
}

impl Drop for PlatformCaptureHandle {
    fn drop(&mut self) {
        self.stop_nonblocking();
    }
}

pub fn start_capture(
    callback: CaptureCallback,
    suppression: Arc<CaptureSuppressionState>,
) -> Result<PlatformCaptureHandle, String> {
    let perms = check_permissions();
    if !perms.accessibility_granted {
        return Err(
            "macOS Accessibility permission is required to capture and forward KVM input"
                .to_string(),
        );
    }
    let _ = primary_screen_metrics();

    let (ready_tx, ready_rx) = mpsc::channel::<Result<usize, String>>();
    let stop_requested = Arc::new(AtomicBool::new(false));
    let stop_thread = Arc::clone(&stop_requested);

    let join = thread::Builder::new()
        .name("dashbeam-kvm-tap".to_string())
        .spawn(move || unsafe {
            let mask: CGEventMask = (1u64 << EV_LEFT_MOUSE_DOWN)
                | (1u64 << EV_LEFT_MOUSE_UP)
                | (1u64 << EV_RIGHT_MOUSE_DOWN)
                | (1u64 << EV_RIGHT_MOUSE_UP)
                | (1u64 << EV_MOUSE_MOVED)
                | (1u64 << EV_LEFT_MOUSE_DRAGGED)
                | (1u64 << EV_RIGHT_MOUSE_DRAGGED)
                | (1u64 << EV_KEY_DOWN)
                | (1u64 << EV_KEY_UP)
                | (1u64 << EV_FLAGS_CHANGED)
                | (1u64 << EV_SCROLL_WHEEL)
                | (1u64 << EV_OTHER_MOUSE_DOWN)
                | (1u64 << EV_OTHER_MOUSE_UP)
                | (1u64 << EV_OTHER_MOUSE_DRAGGED);

            let ctx = Box::new(TapContext {
                callback,
                suppression,
                stop_requested: Arc::clone(&stop_thread),
                tap_port: AtomicI64::new(0),
                modifier_held_mask: AtomicI64::new(0),
            });
            let ctx_ptr = Box::into_raw(ctx);

            let mut tap = CGEventTapCreate(
                K_CG_SESSION_EVENT_TAP,
                K_CG_HEAD_INSERT_EVENT_TAP,
                K_CG_EVENT_TAP_OPTION_DEFAULT,
                mask,
                event_tap_callback,
                ctx_ptr as *mut c_void,
            );
            if tap.is_null() {
                drop(Box::from_raw(ctx_ptr));
                let _ = ready_tx.send(Err(
                    "Failed to create macOS CGEventTap (grant Accessibility & Input Monitoring permissions)"
                        .to_string(),
                ));
                return;
            }

            (*ctx_ptr).tap_port.store(tap as i64, Ordering::Release);

            let mut source = CFMachPortCreateRunLoopSource(ptr::null(), tap, 0);
            if source.is_null() {
                CFMachPortInvalidate(tap);
                CFRelease(tap as CFTypeRef);
                drop(Box::from_raw(ctx_ptr));
                let _ = ready_tx.send(Err("Failed to create CFRunLoopSource for KVM tap".to_string()));
                return;
            }

            let rl = CFRunLoopGetCurrent();
            CFRetain(rl as CFTypeRef);
            CFRunLoopAddSource(rl, source, kCFRunLoopCommonModes);
            CGEventTapEnable(tap, true);

            let _ = ready_tx.send(Ok(rl as usize));

            while !stop_thread.load(Ordering::SeqCst) {
                if !tap.is_null() {
                    let _ = CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.25, false);
                } else {
                    // Avoid busy-spinning when no source is attached while retrying tap creation.
                    thread::sleep(Duration::from_millis(250));
                }
                if stop_thread.load(Ordering::SeqCst) {
                    break;
                }
                if tap.is_null() || CFMachPortIsValid(tap) == 0 {
                    if !source.is_null() {
                        CFRunLoopRemoveSource(rl, source, kCFRunLoopCommonModes);
                        CFRelease(source as CFTypeRef);
                        source = ptr::null_mut();
                    }
                    if !tap.is_null() {
                        CFMachPortInvalidate(tap);
                        CFRelease(tap as CFTypeRef);
                        tap = ptr::null_mut();
                    }
                    (*ctx_ptr).tap_port.store(0, Ordering::Release);

                    let new_tap = CGEventTapCreate(
                        K_CG_SESSION_EVENT_TAP,
                        K_CG_HEAD_INSERT_EVENT_TAP,
                        K_CG_EVENT_TAP_OPTION_DEFAULT,
                        mask,
                        event_tap_callback,
                        ctx_ptr as *mut c_void,
                    );
                    if !new_tap.is_null() {
                        let new_source = CFMachPortCreateRunLoopSource(ptr::null(), new_tap, 0);
                        if !new_source.is_null() {
                            tap = new_tap;
                            source = new_source;
                            (*ctx_ptr).tap_port.store(tap as i64, Ordering::Release);
                            (*ctx_ptr).modifier_held_mask.store(0, Ordering::Release);
                            CFRunLoopAddSource(rl, source, kCFRunLoopCommonModes);
                            CGEventTapEnable(tap, true);
                            let _ = ((*ctx_ptr).callback)(KvmCapturedEvent::ResetState {
                                reason: "macos_tap_recreated",
                            });
                            tracing::info!("Recreated macOS KVM CGEventTap after invalidation");
                        } else {
                            CFMachPortInvalidate(new_tap);
                            CFRelease(new_tap as CFTypeRef);
                        }
                    }
                } else if !CGEventTapIsEnabled(tap) {
                    CGEventTapEnable(tap, true);
                    (*ctx_ptr).modifier_held_mask.store(0, Ordering::Release);
                    let _ = ((*ctx_ptr).callback)(KvmCapturedEvent::ResetState {
                        reason: "macos_tap_reenabled_loop",
                    });
                    tracing::debug!("Re-enabled macOS KVM CGEventTap in run loop");
                }
            }

            if !tap.is_null() {
                CGEventTapEnable(tap, false);
            }
            if !source.is_null() {
                CFRunLoopRemoveSource(rl, source, kCFRunLoopCommonModes);
                CFRelease(source as CFTypeRef);
            }
            if !tap.is_null() {
                CFMachPortInvalidate(tap);
                CFRelease(tap as CFTypeRef);
            }
            drop(Box::from_raw(ctx_ptr));
        })
        .map_err(|e| format!("failed to spawn macOS KVM event tap thread: {e}"))?;

    match ready_rx.recv() {
        Ok(Ok(run_loop_addr)) => Ok(PlatformCaptureHandle {
            run_loop_addr,
            stop_requested,
            join: Some(join),
        }),
        Ok(Err(err)) => {
            reap_capture_thread(join);
            Err(err)
        }
        Err(_) => {
            reap_capture_thread(join);
            Err("macOS KVM event tap thread terminated during startup".to_string())
        }
    }
}

// ---- Input Injection (Controlled Side) ----

#[derive(Default)]
struct ClickTracker {
    last_button: Option<KvmMouseButton>,
    last_time: Option<Instant>,
    last_pos: (f64, f64),
    count: i64,
}

static CLICK_TRACKER: Mutex<ClickTracker> = Mutex::new(ClickTracker {
    last_button: None,
    last_time: None,
    last_pos: (0.0, 0.0),
    count: 1,
});

fn next_click_count(button: KvmMouseButton, x: f64, y: f64, pressed: bool) -> i64 {
    let mut guard = CLICK_TRACKER.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    if pressed {
        let same_btn = guard.last_button == Some(button);
        let fast_enough = guard
            .last_time
            .is_some_and(|t| now.duration_since(t).as_millis() <= 450);
        let close_enough = (x - guard.last_pos.0).hypot(y - guard.last_pos.1) <= 6.0;
        if same_btn && fast_enough && close_enough {
            guard.count = (guard.count + 1).min(3);
        } else {
            guard.count = 1;
        }
        guard.last_button = Some(button);
        guard.last_time = Some(now);
        guard.last_pos = (x, y);
    }
    guard.count.max(1)
}

fn flags_from_held_keys(held: &HeldInputState) -> CGEventFlags {
    let mut flags: CGEventFlags = 0;
    if held.keys.contains(&keymap::HID_LCTRL) {
        flags |= FLAG_CONTROL | DEV_LCTL;
    }
    if held.keys.contains(&keymap::HID_RCTRL) {
        flags |= FLAG_CONTROL | DEV_RCTL;
    }
    if held.keys.contains(&keymap::HID_LSHIFT) {
        flags |= FLAG_SHIFT | DEV_LSHIFT;
    }
    if held.keys.contains(&keymap::HID_RSHIFT) {
        flags |= FLAG_SHIFT | DEV_RSHIFT;
    }
    if held.keys.contains(&keymap::HID_LALT) {
        flags |= FLAG_ALTERNATE | DEV_LALT;
    }
    if held.keys.contains(&keymap::HID_RALT) {
        flags |= FLAG_ALTERNATE | DEV_RALT;
    }
    if held.keys.contains(&keymap::HID_LGUI) {
        flags |= FLAG_COMMAND | DEV_LCMD;
    }
    if held.keys.contains(&keymap::HID_RGUI) {
        flags |= FLAG_COMMAND | DEV_RCMD;
    }
    if flags != 0 {
        flags |= FLAG_NON_COALESCED;
    }
    flags
}

fn compose_injected_key_flags(
    mut flags: CGEventFlags,
    keycode: u16,
    is_modifier: bool,
    caps_lock_on: bool,
) -> CGEventFlags {
    if !is_modifier {
        flags |= key_specific_flags_for_macos_keycode(keycode);
    }
    if caps_lock_on {
        flags |= FLAG_ALPHA_SHIFT;
    }
    if is_modifier || flags != 0 {
        flags |= FLAG_NON_COALESCED;
    }
    flags
}

fn post_tagged_event(event: CGEventRef) {
    if event.is_null() {
        return;
    }
    unsafe {
        CGEventSetIntegerValueField(event, FIELD_EVENT_SOURCE_USER_DATA, KVM_INJECTED_EVENT_TAG);
        CGEventPost(K_CG_HID_EVENT_TAP, event);
        CFRelease(event as CFTypeRef);
    }
}

struct SharedEventSource(CGEventSourceRef);

// SAFETY: CoreGraphics `CGEventSourceRef` is an immutable, process-wide handle
// created once via `OnceLock` and never released during process lifetime.
unsafe impl Send for SharedEventSource {}
unsafe impl Sync for SharedEventSource {}

static SHARED_EVENT_SOURCE: OnceLock<SharedEventSource> = OnceLock::new();

fn shared_event_source() -> CGEventSourceRef {
    SHARED_EVENT_SOURCE
        .get_or_init(|| unsafe {
            let mut src = CGEventSourceCreate(K_CG_EVENT_SOURCE_STATE_HID_SYSTEM_STATE);
            if src.is_null() {
                src = CGEventSourceCreate(K_CG_EVENT_SOURCE_STATE_PRIVATE);
            }
            if !src.is_null() {
                // Eliminate the default 0.25s local hardware event suppression window
                // after synthesized events so switching back to local trackpad/keyboard is instant.
                CGEventSourceSetLocalEventsSuppressionInterval(src, 0.0);
            }
            SharedEventSource(src)
        })
        .0
}

fn key_specific_flags_for_macos_keycode(keycode: u16) -> CGEventFlags {
    match keycode {
        // Arrow keys (Left, Right, Down, Up) require NumericPad + SecondaryFn on macOS
        // so system shortcuts like Ctrl+Arrow (Spaces / Mission Control) work natively.
        0x7B..=0x7E => FLAG_NUMERIC_PAD | FLAG_SECONDARY_FN,
        // Help / Insert
        0x72 => FLAG_HELP | FLAG_SECONDARY_FN,
        // Navigation keys (Home, PageUp, ForwardDelete, End, PageDown)
        0x73 | 0x74 | 0x75 | 0x77 | 0x79 => FLAG_SECONDARY_FN,
        // Function keys (F1..F20)
        0x7A | 0x78 | 0x63 | 0x76 | 0x60 | 0x61 | 0x62 | 0x64 | 0x65 | 0x6D | 0x67 | 0x6F
        | 0x69 | 0x6B | 0x71 | 0x6A | 0x40 | 0x4F | 0x50 | 0x5A => FLAG_SECONDARY_FN,
        // Numpad keys (Decimal, Multiply, Plus, Clear, Divide, Enter, Minus, Equals, 0..9)
        0x41 | 0x43 | 0x45 | 0x47 | 0x4B | 0x4C | 0x4E | 0x51 | 0x52..=0x59 | 0x5B | 0x5C => {
            FLAG_NUMERIC_PAD
        }
        _ => 0,
    }
}

fn is_hardware_caps_lock_on() -> bool {
    unsafe {
        (CGEventSourceFlagsState(K_CG_EVENT_SOURCE_STATE_HID_SYSTEM_STATE) & FLAG_ALPHA_SHIFT) != 0
    }
}

fn toggle_macos_caps_lock_state() -> bool {
    unsafe {
        let mut current = is_hardware_caps_lock_on();
        let matching = IOServiceMatching(c"IOHIDSystem".as_ptr());
        if matching.is_null() {
            return !current;
        }
        let service = IOServiceGetMatchingService(0, matching);
        if service == 0 {
            return !current;
        }
        let mut connect: u32 = 0;
        let open_kr = IOServiceOpen(
            service,
            mach_task_self_,
            K_IO_HID_PARAM_CONNECT_TYPE,
            &mut connect,
        );
        let _ = IOObjectRelease(service);
        if open_kr != 0 || connect == 0 {
            return !current;
        }
        let mut hid_state = current;
        if IOHIDGetModifierLockState(connect, K_IO_HID_CAPS_LOCK_STATE, &mut hid_state) == 0 {
            current = hid_state;
        }
        let next = !current;
        let _ = IOHIDSetModifierLockState(connect, K_IO_HID_CAPS_LOCK_STATE, next);
        let _ = IOServiceClose(connect);
        next
    }
}

pub fn inject_event(event: &KvmInputEvent, screen: KvmScreenMetrics, held: &mut HeldInputState) {
    let logical_w = screen.logical_width().max(320.0);
    let logical_h = screen.logical_height().max(240.0);
    let (ox, oy) = load_virtual_origin();
    let source = shared_event_source();

    match event {
        &KvmInputEvent::PointerDelta { dx, dy } => {
            let next_x = (held.last_pointer_x + dx).clamp(0.0, logical_w - 1.0);
            let next_y = (held.last_pointer_y + dy).clamp(0.0, logical_h - 1.0);
            held.last_pointer_x = next_x;
            held.last_pointer_y = next_y;

            let (ev_type, btn_num) = if held.buttons.contains(&KvmMouseButton::Left) {
                (EV_LEFT_MOUSE_DRAGGED, 0)
            } else if held.buttons.contains(&KvmMouseButton::Right) {
                (EV_RIGHT_MOUSE_DRAGGED, 1)
            } else if held.buttons.contains(&KvmMouseButton::Middle) {
                (EV_OTHER_MOUSE_DRAGGED, 2)
            } else {
                (EV_MOUSE_MOVED, 0)
            };

            unsafe {
                let ev = CGEventCreateMouseEvent(
                    source,
                    ev_type,
                    CGPoint::new(next_x + ox, next_y + oy),
                    btn_num,
                );
                if !ev.is_null() {
                    CGEventSetIntegerValueField(ev, FIELD_MOUSE_EVENT_DELTA_X, dx.round() as i64);
                    CGEventSetIntegerValueField(ev, FIELD_MOUSE_EVENT_DELTA_Y, dy.round() as i64);
                    CGEventSetFlags(ev, flags_from_held_keys(held));
                    post_tagged_event(ev);
                }
            }
        }
        &KvmInputEvent::PointerMoveAbs { norm_x, norm_y } => {
            let next_x = (norm_x.clamp(0.0, 1.0) * (logical_w - 1.0)).clamp(0.0, logical_w - 1.0);
            let next_y = (norm_y.clamp(0.0, 1.0) * (logical_h - 1.0)).clamp(0.0, logical_h - 1.0);
            held.last_pointer_x = next_x;
            held.last_pointer_y = next_y;
            warp_cursor_logical(next_x, next_y);
            unsafe {
                let ev = CGEventCreateMouseEvent(
                    source,
                    EV_MOUSE_MOVED,
                    CGPoint::new(next_x + ox, next_y + oy),
                    0,
                );
                if !ev.is_null() {
                    CGEventSetFlags(ev, flags_from_held_keys(held));
                    post_tagged_event(ev);
                }
            }
        }
        &KvmInputEvent::MouseButton { button, pressed } => {
            held.record_button(button, pressed);
            let pos = CGPoint::new(held.last_pointer_x + ox, held.last_pointer_y + oy);
            let (ev_type, btn_num) = match (button, pressed) {
                (KvmMouseButton::Left, true) => (EV_LEFT_MOUSE_DOWN, 0),
                (KvmMouseButton::Left, false) => (EV_LEFT_MOUSE_UP, 0),
                (KvmMouseButton::Right, true) => (EV_RIGHT_MOUSE_DOWN, 1),
                (KvmMouseButton::Right, false) => (EV_RIGHT_MOUSE_UP, 1),
                (KvmMouseButton::Middle, true) => (EV_OTHER_MOUSE_DOWN, 2),
                (KvmMouseButton::Middle, false) => (EV_OTHER_MOUSE_UP, 2),
                (KvmMouseButton::Back, true) => (EV_OTHER_MOUSE_DOWN, 3),
                (KvmMouseButton::Back, false) => (EV_OTHER_MOUSE_UP, 3),
                (KvmMouseButton::Forward, true) => (EV_OTHER_MOUSE_DOWN, 4),
                (KvmMouseButton::Forward, false) => (EV_OTHER_MOUSE_UP, 4),
            };
            let click_count = next_click_count(button, pos.x, pos.y, pressed);
            unsafe {
                let ev = CGEventCreateMouseEvent(source, ev_type, pos, btn_num);
                if !ev.is_null() {
                    CGEventSetIntegerValueField(ev, FIELD_MOUSE_EVENT_CLICK_STATE, click_count);
                    if btn_num >= 2 {
                        CGEventSetIntegerValueField(
                            ev,
                            FIELD_MOUSE_EVENT_BUTTON_NUMBER,
                            btn_num as i64,
                        );
                    }
                    CGEventSetFlags(ev, flags_from_held_keys(held));
                    post_tagged_event(ev);
                }
            }
        }
        &KvmInputEvent::Wheel { dx, dy, precise } => {
            let units = if precise {
                K_CG_SCROLL_EVENT_UNIT_PIXEL
            } else {
                K_CG_SCROLL_EVENT_UNIT_LINE
            };
            let wy = dy.round().clamp(-1000.0, 1000.0) as i32;
            let wx = dx.round().clamp(-1000.0, 1000.0) as i32;
            if wx != 0 || wy != 0 {
                unsafe {
                    let ev = CGEventCreateScrollWheelEvent2(source, units, 2, wy, wx, 0);
                    if !ev.is_null() {
                        CGEventSetFlags(ev, flags_from_held_keys(held));
                        post_tagged_event(ev);
                    }
                }
            }
        }
        &KvmInputEvent::Key {
            hid_usage,
            pressed,
            repeat,
        } => {
            if hid_usage == keymap::HID_CAPSLOCK {
                // Toggle macOS CapsLock via IOKit AND post an EV_FLAGS_CHANGED event
                // so both Chinese/English IME switching and uppercase locking respond
                // immediately. Never store HID_CAPSLOCK in `held.keys` so disconnect
                // cleanup will not spuriously flip CapsLock.
                if pressed && !repeat {
                    let next = toggle_macos_caps_lock_state();
                    unsafe {
                        let ev = CGEventCreateKeyboardEvent(source, 0x39, true);
                        if !ev.is_null() {
                            CGEventSetType(ev, EV_FLAGS_CHANGED);
                            let mut flags = flags_from_held_keys(held) | FLAG_NON_COALESCED;
                            if next {
                                flags |= FLAG_ALPHA_SHIFT;
                            }
                            CGEventSetFlags(ev, flags);
                            post_tagged_event(ev);
                        }
                    }
                }
                return;
            }
            let is_modifier = keymap::is_modifier_hid(hid_usage);
            let was_held = held.keys.contains(&hid_usage);
            held.record_key(hid_usage, pressed);
            if is_modifier && pressed && was_held {
                // Ignore auto-repeated modifier press events (e.g. from Windows
                // WH_KEYBOARD_LL) so macOS apps and IMEs only see real transitions.
                return;
            }
            if let Some(keycode) = keymap::hid_to_macos_keycode(hid_usage) {
                unsafe {
                    let ev = CGEventCreateKeyboardEvent(source, keycode, pressed);
                    if !ev.is_null() {
                        let flags = compose_injected_key_flags(
                            flags_from_held_keys(held),
                            keycode,
                            is_modifier,
                            is_hardware_caps_lock_on(),
                        );
                        if is_modifier {
                            CGEventSetType(ev, EV_FLAGS_CHANGED);
                            CGEventSetFlags(ev, flags);
                        } else {
                            CGEventSetIntegerValueField(
                                ev,
                                FIELD_KEYBOARD_EVENT_AUTOREPEAT,
                                if repeat { 1 } else { 0 },
                            );
                            CGEventSetFlags(ev, flags);
                        }
                        post_tagged_event(ev);
                    }
                }
            }
        }
        KvmInputEvent::TextInput { text } => {
            let utf16: Vec<u16> = text.encode_utf16().collect();
            for chunk in utf16.chunks(16) {
                unsafe {
                    let down = CGEventCreateKeyboardEvent(source, 0, true);
                    if !down.is_null() {
                        CGEventKeyboardSetUnicodeString(down, chunk.len(), chunk.as_ptr());
                        CGEventSetFlags(down, 0);
                        post_tagged_event(down);
                    }
                    let up = CGEventCreateKeyboardEvent(source, 0, false);
                    if !up.is_null() {
                        CGEventKeyboardSetUnicodeString(up, chunk.len(), chunk.as_ptr());
                        CGEventSetFlags(up, 0);
                        post_tagged_event(up);
                    }
                }
            }
        }
        KvmInputEvent::ReleaseAll => {}
    }

    let _ = AtomicU32::new(0); // keeps AtomicU32 warning-free if refactored
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_from_held_keys_sets_device_dependent_shift_flags_and_non_coalesced() {
        let mut held = HeldInputState::default();
        assert_eq!(flags_from_held_keys(&held), 0);

        held.record_key(keymap::HID_LSHIFT, true);
        let lshift_flags = flags_from_held_keys(&held);
        assert_ne!(lshift_flags & FLAG_SHIFT, 0);
        assert_ne!(lshift_flags & DEV_LSHIFT, 0);
        assert_eq!(lshift_flags & DEV_RSHIFT, 0);
        assert_ne!(lshift_flags & FLAG_NON_COALESCED, 0);

        // Recording Enter while Left Shift is held preserves Shift flags for Shift+Enter
        held.record_key(0x28, true);
        assert_eq!(flags_from_held_keys(&held), lshift_flags);

        held.record_key(0x28, false);
        held.record_key(keymap::HID_LSHIFT, false);
        assert_eq!(flags_from_held_keys(&held), 0);

        held.record_key(keymap::HID_RSHIFT, true);
        let rshift_flags = flags_from_held_keys(&held);
        assert_ne!(rshift_flags & FLAG_SHIFT, 0);
        assert_ne!(rshift_flags & DEV_RSHIFT, 0);
        assert_eq!(rshift_flags & DEV_LSHIFT, 0);
        assert_ne!(rshift_flags & FLAG_NON_COALESCED, 0);
    }

    #[test]
    fn modifier_is_pressed_for_keycode_disambiguates_missing_device_flags() {
        // 1. Device-dependent flag present -> trust it directly regardless of was_held.
        assert!(modifier_is_pressed_for_keycode(
            0x3B,
            FLAG_CONTROL | DEV_LCTL,
            false
        ));
        assert!(!modifier_is_pressed_for_keycode(
            0x3E,
            FLAG_CONTROL | DEV_LCTL,
            true
        ));
        assert!(modifier_is_pressed_for_keycode(
            0x3E,
            FLAG_CONTROL | DEV_RCTL,
            false
        ));

        // 2. Device-independent flag cleared -> always released.
        assert!(!modifier_is_pressed_for_keycode(0x3B, 0, true));
        assert!(!modifier_is_pressed_for_keycode(0x3E, 0, false));

        // 3. Only device-independent flag set (no DEV_L*/DEV_R*) -> toggle from was_held
        //    so key-up is never permanently misclassified as pressed=true.
        assert!(modifier_is_pressed_for_keycode(0x3B, FLAG_CONTROL, false));
        assert!(!modifier_is_pressed_for_keycode(0x3B, FLAG_CONTROL, true));
        assert!(modifier_is_pressed_for_keycode(0x38, FLAG_SHIFT, false));
        assert!(!modifier_is_pressed_for_keycode(0x38, FLAG_SHIFT, true));
        assert!(modifier_is_pressed_for_keycode(0x3A, FLAG_ALTERNATE, false));
        assert!(!modifier_is_pressed_for_keycode(0x3A, FLAG_ALTERNATE, true));
        assert!(modifier_is_pressed_for_keycode(0x37, FLAG_COMMAND, false));
        assert!(!modifier_is_pressed_for_keycode(0x37, FLAG_COMMAND, true));
    }

    #[test]
    fn compose_injected_key_flags_preserves_caps_lock_on_modifiers() {
        let base = FLAG_SHIFT | DEV_LSHIFT | FLAG_NON_COALESCED;
        let mod_flags_caps_on = compose_injected_key_flags(base, 0x38, true, true);
        assert_ne!(mod_flags_caps_on & FLAG_ALPHA_SHIFT, 0);
        assert_ne!(mod_flags_caps_on & FLAG_NON_COALESCED, 0);
        assert_ne!(mod_flags_caps_on & DEV_LSHIFT, 0);

        let mod_flags_caps_off = compose_injected_key_flags(0, 0x38, true, false);
        assert_eq!(mod_flags_caps_off & FLAG_ALPHA_SHIFT, 0);
        assert_ne!(mod_flags_caps_off & FLAG_NON_COALESCED, 0);

        let arrow_flags_caps_on = compose_injected_key_flags(0, 0x7B, false, true);
        assert_ne!(arrow_flags_caps_on & FLAG_ALPHA_SHIFT, 0);
        assert_ne!(arrow_flags_caps_on & FLAG_NUMERIC_PAD, 0);
        assert_ne!(arrow_flags_caps_on & FLAG_SECONDARY_FN, 0);
    }

    #[test]
    fn union_rects_combines_multi_monitor_bounds_with_negative_origin() {
        use core_graphics::geometry::CGSize;
        let left = CGRect::new(&CGPoint::new(-1920.0, -120.0), &CGSize::new(1920.0, 1080.0));
        let main = CGRect::new(&CGPoint::new(0.0, 0.0), &CGSize::new(2560.0, 1440.0));
        let union = union_rects(&[left, main]).expect("union should exist");
        assert!((union.origin.x - (-1920.0)).abs() < 1e-6);
        assert!((union.origin.y - (-120.0)).abs() < 1e-6);
        assert!((union.size.width - 4480.0).abs() < 1e-6);
        assert!((union.size.height - 1560.0).abs() < 1e-6);
    }

    #[test]
    fn key_specific_flags_match_macos_arrows_fn_nav_help_and_numpad() {
        // Arrows require both NumericPad and SecondaryFn (e.g. Ctrl+Arrow for Spaces / Mission Control)
        for arrow in [0x7B, 0x7C, 0x7D, 0x7E] {
            assert_eq!(
                key_specific_flags_for_macos_keycode(arrow),
                FLAG_NUMERIC_PAD | FLAG_SECONDARY_FN
            );
        }
        // Help / Insert
        assert_eq!(
            key_specific_flags_for_macos_keycode(0x72),
            FLAG_HELP | FLAG_SECONDARY_FN
        );
        // Navigation and Function keys
        for fn_key in [0x73, 0x74, 0x75, 0x77, 0x79, 0x7A, 0x78, 0x6F] {
            assert_eq!(
                key_specific_flags_for_macos_keycode(fn_key),
                FLAG_SECONDARY_FN
            );
        }
        // Numpad keys
        for numpad in [0x41, 0x45, 0x4C, 0x52, 0x5C] {
            assert_eq!(
                key_specific_flags_for_macos_keycode(numpad),
                FLAG_NUMERIC_PAD
            );
        }
        // Ordinary alphanumeric / Enter keys get no extra flags
        for regular in [0x00, 0x24, 0x31] {
            assert_eq!(key_specific_flags_for_macos_keycode(regular), 0);
        }
    }

    #[test]
    fn macos_live_event_source_session_keys_and_secure_input_smoke() {
        #[link(name = "CoreGraphics", kind = "framework")]
        extern "C" {
            fn CGEventSourceGetLocalEventsSuppressionInterval(source: CGEventSourceRef) -> f64;
        }

        // 1. Shared CGEventSource must exist and have 0.0s local suppression interval.
        let src = shared_event_source();
        assert!(!src.is_null());
        let interval = unsafe { CGEventSourceGetLocalEventsSuppressionInterval(src) };
        assert!(
            interval.abs() < 1e-9,
            "expected 0.0s suppression interval, got {interval}"
        );

        // 2. proc_name resolves current process and rejects invalid PIDs.
        let self_name = process_name_for_pid(std::process::id() as i32);
        assert!(self_name.as_deref().is_some_and(|s| !s.is_empty()));
        assert!(process_name_for_pid(0).is_none());
        assert!(process_name_for_pid(-1).is_none());

        // 3. When a GUI session dictionary is available, kCGSSessionOnConsoleKey must be present
        // (guards against the single-S "kCGSessionOnConsoleKey" macro-name typo).
        unsafe {
            let dict_ref = CGSessionCopyCurrentDictionary();
            if !dict_ref.is_null() {
                let dict: CFDictionary<CFString, CFType> =
                    CFDictionary::wrap_under_create_rule(dict_ref);
                let console_key = CFString::new("kCGSSessionOnConsoleKey");
                assert!(
                    dict.find(&console_key).is_some(),
                    "CGSessionCopyCurrentDictionary should contain kCGSSessionOnConsoleKey"
                );
            }
        }

        // 4. Smoke-check session flags & Secure Input detection without waking display or posting input.
        let (_locked, on_console) = session_console_flags();
        assert_eq!(should_disconnect_for_session_lock(), !on_console);
        let (sec_enabled, sec_app) = detect_secure_input();
        if !sec_enabled {
            assert!(sec_app.is_none());
        }
    }

    #[test]
    fn catch_ffi_panic_returns_value_and_catches_unwind() {
        let ok_val = catch_ffi_panic(99usize, || 42usize);
        assert_eq!(ok_val, 42usize);

        let fallback_str = catch_ffi_panic(77usize, || -> usize {
            panic!("simulated FFI callback panic");
        });
        assert_eq!(fallback_str, 77usize);

        let fallback_string = catch_ffi_panic(88usize, || -> usize {
            panic!("{}", String::from("formatted panic payload"));
        });
        assert_eq!(fallback_string, 88usize);
    }

    #[test]
    fn platform_capture_handle_drop_does_not_block_tokio_worker_thread() {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let finished = Arc::new(AtomicBool::new(false));
        let stop_worker = Arc::clone(&stop_flag);
        let finished_worker = Arc::clone(&finished);

        let join = thread::spawn(move || {
            while !stop_worker.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(5));
            }
            thread::sleep(Duration::from_millis(120));
            finished_worker.store(true, Ordering::SeqCst);
        });

        let handle = PlatformCaptureHandle {
            run_loop_addr: 0,
            stop_requested: Arc::clone(&stop_flag),
            join: Some(join),
        };

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("build tokio runtime");

        let drop_elapsed = rt.block_on(async move {
            let start = Instant::now();
            drop(handle);
            start.elapsed()
        });

        assert!(stop_flag.load(Ordering::SeqCst));
        assert!(
            drop_elapsed < Duration::from_millis(80),
            "PlatformCaptureHandle::drop blocked Tokio thread for {:?}",
            drop_elapsed
        );

        // Shut down runtime gracefully and wait briefly for background thread to exit.
        rt.shutdown_timeout(Duration::from_secs(1));
        let deadline = Instant::now() + Duration::from_secs(1);
        while !finished.load(Ordering::SeqCst) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(finished.load(Ordering::SeqCst));
    }

    #[test]
    fn platform_capture_handle_drop_joins_synchronously_outside_tokio() {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let finished = Arc::new(AtomicBool::new(false));
        let stop_worker = Arc::clone(&stop_flag);
        let finished_worker = Arc::clone(&finished);

        let join = thread::spawn(move || {
            while !stop_worker.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(5));
            }
            thread::sleep(Duration::from_millis(25));
            finished_worker.store(true, Ordering::SeqCst);
        });

        let handle = PlatformCaptureHandle {
            run_loop_addr: 0,
            stop_requested: Arc::clone(&stop_flag),
            join: Some(join),
        };

        drop(handle);
        assert!(stop_flag.load(Ordering::SeqCst));
        assert!(finished.load(Ordering::SeqCst));
    }
}
