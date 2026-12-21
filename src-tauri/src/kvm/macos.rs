//! Native macOS KVM backend built purely on CoreGraphics (`CGEventTap`,
//! `CGEventPost`, `CGDisplay`) and ApplicationServices (`AXIsProcessTrusted`)
//! with zero C++ dependencies.

use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use core_foundation::base::{CFRelease, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::CFDictionary;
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
const K_CG_EVENT_SOURCE_STATE_HID_SYSTEM: i32 = 1;
const K_CG_SCROLL_EVENT_UNIT_PIXEL: u32 = 0;
const K_CG_SCROLL_EVENT_UNIT_LINE: u32 = 1;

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
const FLAG_ALPHA_SHIFT: CGEventFlags = 0x0001_0000;
const FLAG_SHIFT: CGEventFlags = 0x0002_0000;
const FLAG_CONTROL: CGEventFlags = 0x0004_0000;
const FLAG_ALTERNATE: CGEventFlags = 0x0008_0000;
const FLAG_COMMAND: CGEventFlags = 0x0010_0000;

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
    fn CGDisplayBounds(display: CGDirectDisplayID) -> CGRect;
    fn CGDisplayCopyDisplayMode(display: CGDirectDisplayID) -> CGDisplayModeRef;
    fn CGDisplayModeGetPixelWidth(mode: CGDisplayModeRef) -> usize;
    fn CGDisplayModeGetPixelHeight(mode: CGDisplayModeRef) -> usize;
    fn CGDisplayModeRelease(mode: CGDisplayModeRef);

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

    fn CGEventSourceCreate(state_id: i32) -> CGEventSourceRef;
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

pub fn check_permissions() -> KvmPermissionStatus {
    let accessibility_granted = unsafe { AXIsProcessTrusted() };
    let input_monitoring_granted = unsafe { CGPreflightListenEventAccess() };
    KvmPermissionStatus {
        supported: true,
        platform: "macos".to_string(),
        accessibility_granted,
        input_monitoring_granted,
        needs_restart_hint: !(accessibility_granted && input_monitoring_granted),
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

pub fn primary_screen_metrics() -> KvmScreenMetrics {
    unsafe {
        let display_id = CGMainDisplayID();
        let bounds = CGDisplayBounds(display_id);
        let logical_w = bounds.size.width.max(320.0);
        let logical_h = bounds.size.height.max(240.0);

        let mode = CGDisplayCopyDisplayMode(display_id);
        let (pixel_w, pixel_h) = if !mode.is_null() {
            let pw = CGDisplayModeGetPixelWidth(mode) as u32;
            let ph = CGDisplayModeGetPixelHeight(mode) as u32;
            CGDisplayModeRelease(mode);
            (pw, ph)
        } else {
            (logical_w.round() as u32, logical_h.round() as u32)
        };

        let scale = if logical_w > 0.0 && pixel_w > 0 {
            ((pixel_w as f64) / logical_w).clamp(1.0, 4.0)
        } else {
            1.0
        };

        KvmScreenMetrics {
            width_px: pixel_w.max(320),
            height_px: pixel_h.max(240),
            scale_factor: (scale * 100.0).round() / 100.0,
        }
        .sanitized()
    }
}

pub fn warp_cursor_logical(x: f64, y: f64) {
    unsafe {
        let _ = CGWarpMouseCursorPosition(CGPoint::new(x, y));
    }
}

pub fn current_cursor_logical() -> Option<(f64, f64)> {
    unsafe {
        let ev = CGEventCreate(ptr::null_mut());
        if ev.is_null() {
            return None;
        }
        let pt = CGEventGetLocation(ev);
        CFRelease(ev as CFTypeRef);
        if pt.x.is_finite() && pt.y.is_finite() {
            Some((pt.x, pt.y))
        } else {
            None
        }
    }
}

pub fn apply_cursor_capture_mode(suppressed: bool, anchor: Option<(f64, f64)>) {
    unsafe {
        if suppressed {
            if let Some((x, y)) = anchor {
                let _ = CGWarpMouseCursorPosition(CGPoint::new(x, y));
            }
            let _ = CGAssociateMouseAndMouseCursorPosition(0);
        } else {
            let _ = CGAssociateMouseAndMouseCursorPosition(1);
            if let Some((x, y)) = anchor {
                let _ = CGWarpMouseCursorPosition(CGPoint::new(x, y));
            }
        }
    }
}

// ---- Event Tap Capture Thread ----

struct TapContext {
    callback: CaptureCallback,
    suppression: Arc<CaptureSuppressionState>,
    tap_port: AtomicI64,
}

extern "C" fn event_tap_callback(
    _proxy: CGEventTapProxy,
    event_type: CGEventType,
    event: CGEventRef,
    user_info: *mut c_void,
) -> CGEventRef {
    if user_info.is_null() || event.is_null() {
        return event;
    }

    let ctx = unsafe { &*(user_info as *const TapContext) };

    if event_type == EV_TAP_DISABLED_BY_TIMEOUT || event_type == EV_TAP_DISABLED_BY_USER_INPUT {
        let raw_tap = ctx.tap_port.load(Ordering::Acquire) as CFMachPortRef;
        if !raw_tap.is_null() {
            unsafe { CGEventTapEnable(raw_tap, true) };
        }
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
            let dx = unsafe { CGEventGetDoubleValueField(event, FIELD_MOUSE_EVENT_DELTA_X) };
            let dy = unsafe { CGEventGetDoubleValueField(event, FIELD_MOUSE_EVENT_DELTA_Y) };
            Some(KvmCapturedEvent::PointerMove {
                x: loc.x,
                y: loc.y,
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
            let flags = unsafe { CGEventGetFlags(event) };
            keymap::macos_keycode_to_hid(keycode).map(|hid_usage| {
                let pressed = modifier_is_pressed_for_keycode(keycode, flags);
                KvmCapturedEvent::Key {
                    hid_usage,
                    pressed,
                    repeat: false,
                }
            })
        }
        _ => None,
    };

    if let Some(ev) = captured {
        let swallow = (ctx.callback)(ev);
        if swallow || ctx.suppression.is_suppressed() {
            return ptr::null_mut();
        }
    }

    event
}

fn modifier_is_pressed_for_keycode(keycode: u16, flags: CGEventFlags) -> bool {
    match keycode {
        0x3B => (flags & DEV_LCTL) != 0 || ((flags & FLAG_CONTROL) != 0 && (flags & DEV_RCTL) == 0),
        0x3E => (flags & DEV_RCTL) != 0 || ((flags & FLAG_CONTROL) != 0 && (flags & DEV_LCTL) == 0),
        0x38 => {
            (flags & DEV_LSHIFT) != 0 || ((flags & FLAG_SHIFT) != 0 && (flags & DEV_RSHIFT) == 0)
        }
        0x3C => {
            (flags & DEV_RSHIFT) != 0 || ((flags & FLAG_SHIFT) != 0 && (flags & DEV_LSHIFT) == 0)
        }
        0x3A => {
            (flags & DEV_LALT) != 0 || ((flags & FLAG_ALTERNATE) != 0 && (flags & DEV_RALT) == 0)
        }
        0x3D => {
            (flags & DEV_RALT) != 0 || ((flags & FLAG_ALTERNATE) != 0 && (flags & DEV_LALT) == 0)
        }
        0x37 => (flags & DEV_LCMD) != 0 || ((flags & FLAG_COMMAND) != 0 && (flags & DEV_RCMD) == 0),
        0x36 => (flags & DEV_RCMD) != 0 || ((flags & FLAG_COMMAND) != 0 && (flags & DEV_LCMD) == 0),
        0x39 => (flags & FLAG_ALPHA_SHIFT) != 0,
        _ => false,
    }
}

pub struct PlatformCaptureHandle {
    run_loop_addr: usize,
    stop_requested: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl Drop for PlatformCaptureHandle {
    fn drop(&mut self) {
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
            let _ = join.join();
        }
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
                tap_port: AtomicI64::new(0),
            });
            let ctx_ptr = Box::into_raw(ctx);

            let tap = CGEventTapCreate(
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

            let source = CFMachPortCreateRunLoopSource(ptr::null(), tap, 0);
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
                let _ = CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.25, false);
            }

            CGEventTapEnable(tap, false);
            CFRunLoopRemoveSource(rl, source, kCFRunLoopCommonModes);
            CFMachPortInvalidate(tap);
            CFRelease(source as CFTypeRef);
            CFRelease(tap as CFTypeRef);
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
            let _ = join.join();
            Err(err)
        }
        Err(_) => {
            let _ = join.join();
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
    if held.keys.contains(&keymap::HID_LCTRL) || held.keys.contains(&keymap::HID_RCTRL) {
        flags |= FLAG_CONTROL;
    }
    if held.keys.contains(&keymap::HID_LSHIFT) || held.keys.contains(&keymap::HID_RSHIFT) {
        flags |= FLAG_SHIFT;
    }
    if held.keys.contains(&keymap::HID_LALT) || held.keys.contains(&keymap::HID_RALT) {
        flags |= FLAG_ALTERNATE;
    }
    if held.keys.contains(&keymap::HID_LGUI) || held.keys.contains(&keymap::HID_RGUI) {
        flags |= FLAG_COMMAND;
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

pub fn inject_event(event: &KvmInputEvent, screen: KvmScreenMetrics, held: &mut HeldInputState) {
    let logical_w = screen.logical_width().max(320.0);
    let logical_h = screen.logical_height().max(240.0);
    let source = unsafe { CGEventSourceCreate(K_CG_EVENT_SOURCE_STATE_HID_SYSTEM) };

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
                let ev =
                    CGEventCreateMouseEvent(source, ev_type, CGPoint::new(next_x, next_y), btn_num);
                if !ev.is_null() {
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
                    CGPoint::new(next_x, next_y),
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
            let pos = CGPoint::new(held.last_pointer_x, held.last_pointer_y);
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
            repeat: _,
        } => {
            held.record_key(hid_usage, pressed);
            if let Some(keycode) = keymap::hid_to_macos_keycode(hid_usage) {
                unsafe {
                    let ev = CGEventCreateKeyboardEvent(source, keycode, pressed);
                    if !ev.is_null() {
                        CGEventSetFlags(ev, flags_from_held_keys(held));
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

    if !source.is_null() {
        unsafe { CFRelease(source as CFTypeRef) };
    }
    let _ = AtomicU32::new(0); // keeps AtomicU32 warning-free if refactored
}
