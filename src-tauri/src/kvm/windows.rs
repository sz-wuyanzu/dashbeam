//! Native Windows KVM backend built purely on Win32 (`SetWindowsHookExW`,
//! Raw Input `WM_INPUT`, `SendInput`, `GetDpiForMonitor`) via the `windows`
//! crate with zero C++ dependencies — fully compatible with `cargo-xwin`
//! cross-compilation.

use std::collections::HashSet;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};

use engine::{KvmInputEvent, KvmMouseButton, KvmScreenMetrics};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, GetUserObjectInformationW, OpenInputDesktop, DESKTOP_ACCESS_FLAGS, UOI_NAME,
};
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentThreadId, OpenProcessToken};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, KEYEVENTF_UNICODE, MOUSEEVENTF_ABSOLUTE,
    MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN,
    MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
    MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT,
    VIRTUAL_KEY,
};
use windows::Win32::UI::Input::{
    GetRawInputData, RegisterRawInputDevices, HRAWINPUT, MOUSE_MOVE_ABSOLUTE,
    MOUSE_VIRTUAL_DESKTOP, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RIDEV_INPUTSINK, RIDEV_REMOVE,
    RID_INPUT, RIM_TYPEMOUSE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos,
    GetMessageW, GetSystemMetrics, PeekMessageW, PostThreadMessageW, RegisterClassW, SetCursorPos,
    SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, HWND_MESSAGE, KBDLLHOOKSTRUCT,
    LLKHF_EXTENDED, LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, SM_CXSCREEN,
    SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    WH_KEYBOARD_LL, WH_MOUSE_LL, WINDOW_EX_STYLE, WINDOW_STYLE, WM_INPUT, WM_KEYDOWN, WM_KEYUP,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_QUIT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
    WM_XBUTTONDOWN, WM_XBUTTONUP, WNDCLASSW,
};

use super::backend::{
    CaptureCallback, CaptureSuppressionState, HeldInputState, KvmCapturedEvent,
    KVM_INJECTED_EVENT_TAG,
};
use super::keymap;
use super::types::KvmPermissionStatus;

const XBUTTON1_DATA: u32 = 0x0001;
const XBUTTON2_DATA: u32 = 0x0002;
const HID_USAGE_PAGE_GENERIC: u16 = 0x01;
const HID_USAGE_GENERIC_MOUSE: u16 = 0x02;
/// Reject anomalous single-frame jumps in the `WH_MOUSE_LL` fallback path when
/// OS cursor warping lags behind or fails under UIPI.
const FALLBACK_MAX_SINGLE_FRAME_DELTA_PX: i32 = 400;

struct ActiveHookState {
    callback: CaptureCallback,
    suppression: Arc<CaptureSuppressionState>,
    scale_factor: Mutex<f64>,
    last_phys_pos: Mutex<Option<(i32, i32)>>,
    raw_input_active: AtomicBool,
    last_raw_abs: Mutex<Option<(i32, i32)>>,
    held_keys: Mutex<HashSet<u16>>,
}

impl ActiveHookState {
    fn current_scale(&self) -> f64 {
        (*self.scale_factor.lock().unwrap_or_else(|e| e.into_inner())).max(1.0)
    }

    fn refresh_scale(&self) -> f64 {
        let scale = primary_dpi_scale().max(1.0);
        *self.scale_factor.lock().unwrap_or_else(|e| e.into_inner()) = scale;
        scale
    }
}

static ACTIVE_HOOK: Mutex<Option<Arc<ActiveHookState>>> = Mutex::new(None);
static HOOK_RUNNING: AtomicBool = AtomicBool::new(false);

fn is_process_elevated() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut return_len: u32 = 0;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut TOKEN_ELEVATION as *mut core::ffi::c_void),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut return_len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elevation.TokenIsElevated != 0
    }
}

pub fn check_permissions() -> KvmPermissionStatus {
    KvmPermissionStatus {
        supported: true,
        platform: "windows".to_string(),
        accessibility_granted: true,
        input_monitoring_granted: true,
        needs_restart_hint: false,
        elevated: is_process_elevated(),
        secure_input_enabled: false,
        secure_input_app: None,
    }
}

pub fn request_permissions() -> KvmPermissionStatus {
    check_permissions()
}

pub fn open_permission_settings(_kind: &str) -> Result<(), String> {
    Ok(())
}

pub fn is_screen_locked() -> bool {
    unsafe {
        let Ok(hdesk) = OpenInputDesktop(Default::default(), false, DESKTOP_ACCESS_FLAGS(0x0001))
        else {
            // Failure to open the active input desktop indicates the Secure Desktop
            // (Winlogon / Lock Screen / UAC prompt) is currently active.
            return true;
        };
        let mut buf = [0u16; 128];
        let mut needed: u32 = 0;
        let ok = GetUserObjectInformationW(
            HANDLE(hdesk.0),
            UOI_NAME,
            Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
            (buf.len() * size_of::<u16>()) as u32,
            Some(&mut needed),
        )
        .is_ok();
        let _ = CloseDesktop(hdesk);
        if !ok {
            return false;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let name = String::from_utf16_lossy(&buf[..end]);
        !name.eq_ignore_ascii_case("Default")
    }
}

pub fn should_disconnect_for_session_lock() -> bool {
    is_screen_locked()
}

pub fn wake_display(_force: bool) {}

pub fn detect_secure_input() -> (bool, Option<String>) {
    (false, None)
}

fn primary_dpi_scale() -> f64 {
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut dpi_x: u32 = 96;
        let mut dpi_y: u32 = 96;
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok() && dpi_x > 0
        {
            return ((dpi_x as f64) / 96.0).clamp(1.0, 4.0);
        }
    }
    1.0
}

/// Returns `(origin_x, origin_y, width_px, height_px)` of the Windows virtual
/// desktop spanning all connected monitors, falling back to the primary monitor.
fn virtual_desktop_bounds_px() -> (i32, i32, i32, i32) {
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if vw >= 320 && vh >= 240 {
            (vx, vy, vw, vh)
        } else {
            (
                0,
                0,
                GetSystemMetrics(SM_CXSCREEN).max(320),
                GetSystemMetrics(SM_CYSCREEN).max(240),
            )
        }
    }
}

pub fn primary_screen_metrics() -> KvmScreenMetrics {
    let (_, _, width_px, height_px) = virtual_desktop_bounds_px();
    let scale = primary_dpi_scale();
    KvmScreenMetrics {
        width_px: width_px.max(320) as u32,
        height_px: height_px.max(240) as u32,
        scale_factor: (scale * 100.0).round() / 100.0,
    }
    .sanitized()
}

pub fn current_cursor_logical() -> Option<(f64, f64)> {
    let mut pt = POINT::default();
    let ok = unsafe { GetCursorPos(&mut pt).is_ok() };
    if !ok {
        return None;
    }
    let (vx, vy, _, _) = virtual_desktop_bounds_px();
    let scale = primary_dpi_scale().max(1.0);
    Some(((pt.x - vx) as f64 / scale, (pt.y - vy) as f64 / scale))
}

pub fn warp_cursor_logical(x: f64, y: f64) {
    let hook_state = ACTIVE_HOOK
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let scale = hook_state
        .as_ref()
        .map(|s| s.current_scale())
        .unwrap_or_else(primary_dpi_scale);
    let (vx, vy, _, _) = virtual_desktop_bounds_px();
    let px = vx + (x * scale).round() as i32;
    let py = vy + (y * scale).round() as i32;
    unsafe {
        let _ = SetCursorPos(px, py);
    }
    if let Some(state) = hook_state {
        *state
            .last_phys_pos
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some((px, py));
        *state.last_raw_abs.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

pub fn apply_cursor_capture_mode(_suppressed: bool, anchor: Option<(f64, f64)>) {
    let hook_state = ACTIVE_HOOK
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    if let Some(ref state) = hook_state {
        state.refresh_scale();
        *state.last_raw_abs.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
    if let Some((x, y)) = anchor {
        warp_cursor_logical(x, y);
    } else if let Some(state) = hook_state {
        *state
            .last_phys_pos
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
    }
}

unsafe extern "system" fn raw_input_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_INPUT {
        let state = {
            let guard = ACTIVE_HOOK.lock().unwrap_or_else(|e| e.into_inner());
            guard.clone()
        };
        if let Some(state) = state {
            if state.suppression.is_suppressed() {
                let mut raw = RAWINPUT::default();
                let mut size = size_of::<RAWINPUT>() as u32;
                let res = GetRawInputData(
                    HRAWINPUT(lparam.0 as *mut core::ffi::c_void),
                    RID_INPUT,
                    Some(&mut raw as *mut RAWINPUT as *mut core::ffi::c_void),
                    &mut size,
                    size_of::<RAWINPUTHEADER>() as u32,
                );
                if res != u32::MAX && raw.header.dwType == RIM_TYPEMOUSE.0 {
                    let mouse = raw.data.mouse;
                    if mouse.ulExtraInformation != KVM_INJECTED_EVENT_TAG as u32 {
                        let (dx_phys, dy_phys) = if (mouse.usFlags.0 & MOUSE_MOVE_ABSOLUTE.0) != 0 {
                            let (screen_w, screen_h) =
                                if (mouse.usFlags.0 & MOUSE_VIRTUAL_DESKTOP.0) != 0 {
                                    let (_, _, vw, vh) = virtual_desktop_bounds_px();
                                    (vw.max(1) as f64, vh.max(1) as f64)
                                } else {
                                    (
                                        GetSystemMetrics(SM_CXSCREEN).max(1) as f64,
                                        GetSystemMetrics(SM_CYSCREEN).max(1) as f64,
                                    )
                                };
                            let abs_x = ((mouse.lLastX as f64 / 65535.0) * screen_w).round() as i32;
                            let abs_y = ((mouse.lLastY as f64 / 65535.0) * screen_h).round() as i32;
                            let mut prev =
                                state.last_raw_abs.lock().unwrap_or_else(|e| e.into_inner());
                            let delta = match *prev {
                                Some((px, py)) => (abs_x - px, abs_y - py),
                                None => (0, 0),
                            };
                            *prev = Some((abs_x, abs_y));
                            delta
                        } else {
                            (mouse.lLastX, mouse.lLastY)
                        };

                        if dx_phys != 0 || dy_phys != 0 {
                            let scale = state.current_scale();
                            let (ax, ay) = state.suppression.anchor();
                            let _ = (state.callback)(KvmCapturedEvent::PointerMove {
                                x: ax,
                                y: ay,
                                dx: dx_phys as f64 / scale,
                                dy: dy_phys as f64 / scale,
                            });
                        }
                    }
                }
            }
        }
        // Per Win32 WM_INPUT docs, always pass through to DefWindowProcW so the
        // system can clean up the HRAWINPUT handle cleanly.
    }

    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe fn create_raw_input_window() -> Option<HWND> {
    let class_name: Vec<u16> = "DashBeamKvmRawInputSink\0".encode_utf16().collect();
    let hinstance: HINSTANCE = GetModuleHandleW(PCWSTR::null()).ok()?.into();

    let wc = WNDCLASSW {
        lpfnWndProc: Some(raw_input_wndproc),
        hInstance: hinstance,
        lpszClassName: PCWSTR(class_name.as_ptr()),
        ..Default::default()
    };
    let _ = RegisterClassW(&wc);

    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(class_name.as_ptr()),
        PCWSTR::null(),
        WINDOW_STYLE(0),
        0,
        0,
        0,
        0,
        HWND_MESSAGE,
        None,
        hinstance,
        None,
    )
    .ok()?;

    let rid = RAWINPUTDEVICE {
        usUsagePage: HID_USAGE_PAGE_GENERIC,
        usUsage: HID_USAGE_GENERIC_MOUSE,
        dwFlags: RIDEV_INPUTSINK,
        hwndTarget: hwnd,
    };
    if RegisterRawInputDevices(&[rid], size_of::<RAWINPUTDEVICE>() as u32).is_err() {
        let _ = DestroyWindow(hwnd);
        return None;
    }

    Some(hwnd)
}

unsafe fn destroy_raw_input_window(hwnd: HWND) {
    let rid = RAWINPUTDEVICE {
        usUsagePage: HID_USAGE_PAGE_GENERIC,
        usUsage: HID_USAGE_GENERIC_MOUSE,
        dwFlags: RIDEV_REMOVE,
        hwndTarget: HWND::default(),
    };
    let _ = RegisterRawInputDevices(&[rid], size_of::<RAWINPUTDEVICE>() as u32);
    let _ = DestroyWindow(hwnd);
}

unsafe extern "system" fn mouse_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code < 0 {
        return CallNextHookEx(None, code, wparam, lparam);
    }

    let state = {
        let guard = ACTIVE_HOOK.lock().unwrap_or_else(|e| e.into_inner());
        guard.clone()
    };
    let Some(state) = state else {
        return CallNextHookEx(None, code, wparam, lparam);
    };

    let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
    if info.dwExtraInfo == KVM_INJECTED_EVENT_TAG as usize || (info.flags & LLMHF_INJECTED) != 0 {
        return CallNextHookEx(None, code, wparam, lparam);
    }

    let msg = wparam.0 as u32;
    let scale = state.current_scale();
    let suppressed = state.suppression.is_suppressed();

    let captured = match msg {
        WM_MOUSEMOVE => {
            if suppressed && state.raw_input_active.load(Ordering::SeqCst) {
                // Hardware mouse deltas are delivered by WM_INPUT (Raw Input),
                // immune to SetCursorPos failures, UIPI, or stale anchors.
                // Swallow the OS cursor move here so the local pointer stays parked.
                return LRESULT(1);
            }

            let phys_x = info.pt.x;
            let phys_y = info.pt.y;
            let (vx, vy, _, _) = virtual_desktop_bounds_px();
            let (dx_phys, dy_phys) = if suppressed {
                // Hardened fallback when Raw Input registration is unavailable:
                // diff against the ACTUAL current OS cursor position rather than
                // blindly assuming SetCursorPos(anchor) succeeded.
                let mut cur_pt = POINT::default();
                let (ref_x, ref_y) = if GetCursorPos(&mut cur_pt).is_ok() {
                    (cur_pt.x, cur_pt.y)
                } else {
                    let (ax, ay) = state.suppression.anchor();
                    (
                        (ax * scale).round() as i32 + vx,
                        (ay * scale).round() as i32 + vy,
                    )
                };
                let raw_dx = phys_x - ref_x;
                let raw_dy = phys_y - ref_y;
                if raw_dx.abs() > FALLBACK_MAX_SINGLE_FRAME_DELTA_PX
                    || raw_dy.abs() > FALLBACK_MAX_SINGLE_FRAME_DELTA_PX
                {
                    (0, 0)
                } else {
                    (raw_dx, raw_dy)
                }
            } else {
                let mut prev = state
                    .last_phys_pos
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let delta = match *prev {
                    Some((px, py)) => (phys_x - px, phys_y - py),
                    None => (0, 0),
                };
                *prev = Some((phys_x, phys_y));
                delta
            };

            Some(KvmCapturedEvent::PointerMove {
                x: (phys_x - vx) as f64 / scale,
                y: (phys_y - vy) as f64 / scale,
                dx: dx_phys as f64 / scale,
                dy: dy_phys as f64 / scale,
            })
        }
        WM_LBUTTONDOWN => Some(KvmCapturedEvent::MouseButton {
            button: KvmMouseButton::Left,
            pressed: true,
        }),
        WM_LBUTTONUP => Some(KvmCapturedEvent::MouseButton {
            button: KvmMouseButton::Left,
            pressed: false,
        }),
        WM_RBUTTONDOWN => Some(KvmCapturedEvent::MouseButton {
            button: KvmMouseButton::Right,
            pressed: true,
        }),
        WM_RBUTTONUP => Some(KvmCapturedEvent::MouseButton {
            button: KvmMouseButton::Right,
            pressed: false,
        }),
        WM_MBUTTONDOWN => Some(KvmCapturedEvent::MouseButton {
            button: KvmMouseButton::Middle,
            pressed: true,
        }),
        WM_MBUTTONUP => Some(KvmCapturedEvent::MouseButton {
            button: KvmMouseButton::Middle,
            pressed: false,
        }),
        WM_XBUTTONDOWN | WM_XBUTTONUP => {
            let xbutton = (info.mouseData >> 16) & 0xFFFF;
            let button = match xbutton {
                XBUTTON1_DATA => KvmMouseButton::Back,
                XBUTTON2_DATA => KvmMouseButton::Forward,
                _ => return CallNextHookEx(None, code, wparam, lparam),
            };
            Some(KvmCapturedEvent::MouseButton {
                button,
                pressed: msg == WM_XBUTTONDOWN,
            })
        }
        WM_MOUSEWHEEL => {
            let delta = ((info.mouseData >> 16) & 0xFFFF) as i16 as f64;
            Some(KvmCapturedEvent::Wheel {
                dx: 0.0,
                dy: delta,
                precise: false,
            })
        }
        WM_MOUSEHWHEEL => {
            let delta = ((info.mouseData >> 16) & 0xFFFF) as i16 as f64;
            Some(KvmCapturedEvent::Wheel {
                dx: delta,
                dy: 0.0,
                precise: false,
            })
        }
        _ => None,
    };

    if let Some(ev) = captured {
        let swallow = (state.callback)(ev);
        if swallow || state.suppression.is_suppressed() {
            return LRESULT(1);
        }
    }

    CallNextHookEx(None, code, wparam, lparam)
}

unsafe extern "system" fn keyboard_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code < 0 {
        return CallNextHookEx(None, code, wparam, lparam);
    }

    let state = {
        let guard = ACTIVE_HOOK.lock().unwrap_or_else(|e| e.into_inner());
        guard.clone()
    };
    let Some(state) = state else {
        return CallNextHookEx(None, code, wparam, lparam);
    };

    let info = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
    if info.dwExtraInfo == KVM_INJECTED_EVENT_TAG as usize {
        return CallNextHookEx(None, code, wparam, lparam);
    }

    let msg = wparam.0 as u32;
    let pressed = match msg {
        WM_KEYDOWN | WM_SYSKEYDOWN => true,
        WM_KEYUP | WM_SYSKEYUP => false,
        _ => return CallNextHookEx(None, code, wparam, lparam),
    };

    let extended = (info.flags.0 & LLKHF_EXTENDED.0) != 0;
    let scancode = (info.scanCode & 0xFF) as u16;
    let hid_usage = keymap::windows_scancode_to_hid(scancode, extended)
        .or_else(|| keymap::windows_vk_fallback_to_hid_with_extended(info.vkCode, extended));
    if let Some(hid_usage) = hid_usage {
        let repeat = {
            let mut held = state.held_keys.lock().unwrap_or_else(|e| e.into_inner());
            if pressed {
                !held.insert(hid_usage)
            } else {
                held.remove(&hid_usage);
                false
            }
        };
        let swallow = (state.callback)(KvmCapturedEvent::Key {
            hid_usage,
            pressed,
            repeat,
        });
        // For keyboard events, `handle_captured_event` is the single authority on
        // ownership so a key-up for a `KeyOwner::Local` modifier always reaches
        // the local OS even while pointer suppression is active.
        if swallow {
            return LRESULT(1);
        }
    }

    CallNextHookEx(None, code, wparam, lparam)
}

pub struct PlatformCaptureHandle {
    thread_id: u32,
    stop_requested: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl Drop for PlatformCaptureHandle {
    fn drop(&mut self) {
        self.stop_requested.store(true, Ordering::SeqCst);
        if self.thread_id != 0 {
            unsafe {
                let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
            }
            self.thread_id = 0;
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        *ACTIVE_HOOK.lock().unwrap_or_else(|e| e.into_inner()) = None;
        HOOK_RUNNING.store(false, Ordering::SeqCst);
    }
}

pub fn start_capture(
    callback: CaptureCallback,
    suppression: Arc<CaptureSuppressionState>,
) -> Result<PlatformCaptureHandle, String> {
    if HOOK_RUNNING.swap(true, Ordering::SeqCst) {
        return Err("Windows KVM capture hook is already running".to_string());
    }

    let state = Arc::new(ActiveHookState {
        callback,
        suppression,
        scale_factor: Mutex::new(primary_dpi_scale()),
        last_phys_pos: Mutex::new(None),
        raw_input_active: AtomicBool::new(false),
        last_raw_abs: Mutex::new(None),
        held_keys: Mutex::new(HashSet::new()),
    });
    let state_for_thread = Arc::clone(&state);
    *ACTIVE_HOOK.lock().unwrap_or_else(|e| e.into_inner()) = Some(state);

    let (ready_tx, ready_rx) = mpsc::channel::<Result<u32, String>>();
    let stop_requested = Arc::new(AtomicBool::new(false));
    let stop_thread = Arc::clone(&stop_requested);

    let join = thread::Builder::new()
        .name("dashbeam-kvm-hook".to_string())
        .spawn(move || unsafe {
            let tid = GetCurrentThreadId();
            let raw_hwnd = create_raw_input_window();
            if raw_hwnd.is_some() {
                state_for_thread
                    .raw_input_active
                    .store(true, Ordering::SeqCst);
            } else {
                tracing::warn!(
                    "Windows KVM Raw Input registration unavailable; using GetCursorPos fallback"
                );
            }

            let mouse_hook = match SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook_proc), None, 0) {
                Ok(h) => h,
                Err(e) => {
                    if let Some(hwnd) = raw_hwnd {
                        destroy_raw_input_window(hwnd);
                    }
                    state_for_thread
                        .raw_input_active
                        .store(false, Ordering::SeqCst);
                    let _ =
                        ready_tx.send(Err(format!("SetWindowsHookExW(WH_MOUSE_LL) failed: {e}")));
                    return;
                }
            };
            let kbd_hook =
                match SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook_proc), None, 0) {
                    Ok(h) => h,
                    Err(e) => {
                        let _ = UnhookWindowsHookEx(mouse_hook);
                        if let Some(hwnd) = raw_hwnd {
                            destroy_raw_input_window(hwnd);
                        }
                        state_for_thread
                            .raw_input_active
                            .store(false, Ordering::SeqCst);
                        let _ = ready_tx.send(Err(format!(
                            "SetWindowsHookExW(WH_KEYBOARD_LL) failed: {e}"
                        )));
                        return;
                    }
                };

            let mut init_msg = MSG::default();
            let _ = PeekMessageW(&mut init_msg, None, 0, 0, PM_NOREMOVE);

            let _ = ready_tx.send(Ok(tid));

            let mut msg = MSG::default();
            while !stop_thread.load(Ordering::SeqCst) && GetMessageW(&mut msg, None, 0, 0).as_bool()
            {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            let _ = UnhookWindowsHookEx(kbd_hook);
            let _ = UnhookWindowsHookEx(mouse_hook);
            if let Some(hwnd) = raw_hwnd {
                destroy_raw_input_window(hwnd);
            }
            state_for_thread
                .raw_input_active
                .store(false, Ordering::SeqCst);
        })
        .map_err(|e| {
            HOOK_RUNNING.store(false, Ordering::SeqCst);
            *ACTIVE_HOOK.lock().unwrap_or_else(|e| e.into_inner()) = None;
            format!("failed to spawn Windows KVM hook thread: {e}")
        })?;

    match ready_rx.recv() {
        Ok(Ok(thread_id)) => Ok(PlatformCaptureHandle {
            thread_id,
            stop_requested,
            join: Some(join),
        }),
        Ok(Err(err)) => {
            let _ = join.join();
            HOOK_RUNNING.store(false, Ordering::SeqCst);
            *ACTIVE_HOOK.lock().unwrap_or_else(|e| e.into_inner()) = None;
            Err(err)
        }
        Err(_) => {
            let _ = join.join();
            HOOK_RUNNING.store(false, Ordering::SeqCst);
            *ACTIVE_HOOK.lock().unwrap_or_else(|e| e.into_inner()) = None;
            Err("Windows KVM hook thread terminated during startup".to_string())
        }
    }
}

fn send_single_input(input: INPUT) {
    unsafe {
        let _ = SendInput(&[input], size_of::<INPUT>() as i32);
    }
}

fn send_absolute_pointer(norm_x: f64, norm_y: f64) {
    let abs_x = (norm_x.clamp(0.0, 1.0) * 65535.0).round() as i32;
    let abs_y = (norm_y.clamp(0.0, 1.0) * 65535.0).round() as i32;
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: abs_x,
                dy: abs_y,
                mouseData: 0,
                dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                time: 0,
                dwExtraInfo: KVM_INJECTED_EVENT_TAG as usize,
            },
        },
    };
    send_single_input(input);
}

pub fn inject_event(event: &KvmInputEvent, screen: KvmScreenMetrics, held: &mut HeldInputState) {
    let logical_w = screen.logical_width().max(320.0);
    let logical_h = screen.logical_height().max(240.0);

    match event {
        &KvmInputEvent::PointerDelta { dx, dy } => {
            let next_x = (held.last_pointer_x + dx).clamp(0.0, logical_w - 1.0);
            let next_y = (held.last_pointer_y + dy).clamp(0.0, logical_h - 1.0);
            held.last_pointer_x = next_x;
            held.last_pointer_y = next_y;

            let norm_x = next_x / (logical_w - 1.0).max(1.0);
            let norm_y = next_y / (logical_h - 1.0).max(1.0);
            send_absolute_pointer(norm_x, norm_y);
        }
        &KvmInputEvent::PointerMoveAbs { norm_x, norm_y } => {
            let nx = norm_x.clamp(0.0, 1.0);
            let ny = norm_y.clamp(0.0, 1.0);
            held.last_pointer_x = nx * (logical_w - 1.0);
            held.last_pointer_y = ny * (logical_h - 1.0);
            send_absolute_pointer(nx, ny);
        }
        &KvmInputEvent::MouseButton { button, pressed } => {
            held.record_button(button, pressed);
            let (flags, data) = match (button, pressed) {
                (KvmMouseButton::Left, true) => (MOUSEEVENTF_LEFTDOWN, 0),
                (KvmMouseButton::Left, false) => (MOUSEEVENTF_LEFTUP, 0),
                (KvmMouseButton::Right, true) => (MOUSEEVENTF_RIGHTDOWN, 0),
                (KvmMouseButton::Right, false) => (MOUSEEVENTF_RIGHTUP, 0),
                (KvmMouseButton::Middle, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
                (KvmMouseButton::Middle, false) => (MOUSEEVENTF_MIDDLEUP, 0),
                (KvmMouseButton::Back, true) => (MOUSEEVENTF_XDOWN, XBUTTON1_DATA),
                (KvmMouseButton::Back, false) => (MOUSEEVENTF_XUP, XBUTTON1_DATA),
                (KvmMouseButton::Forward, true) => (MOUSEEVENTF_XDOWN, XBUTTON2_DATA),
                (KvmMouseButton::Forward, false) => (MOUSEEVENTF_XUP, XBUTTON2_DATA),
            };
            let input = INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx: 0,
                        dy: 0,
                        mouseData: data,
                        dwFlags: flags,
                        time: 0,
                        dwExtraInfo: KVM_INJECTED_EVENT_TAG as usize,
                    },
                },
            };
            send_single_input(input);
        }
        &KvmInputEvent::Wheel { dx, dy, precise: _ } => {
            let wy = dy.round().clamp(-16_384.0, 16_384.0) as i32;
            if wy != 0 {
                let input = INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dx: 0,
                            dy: 0,
                            mouseData: wy as u32,
                            dwFlags: MOUSEEVENTF_WHEEL,
                            time: 0,
                            dwExtraInfo: KVM_INJECTED_EVENT_TAG as usize,
                        },
                    },
                };
                send_single_input(input);
            }
            let wx = dx.round().clamp(-16_384.0, 16_384.0) as i32;
            if wx != 0 {
                let input = INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dx: 0,
                            dy: 0,
                            mouseData: wx as u32,
                            dwFlags: MOUSEEVENTF_HWHEEL,
                            time: 0,
                            dwExtraInfo: KVM_INJECTED_EVENT_TAG as usize,
                        },
                    },
                };
                send_single_input(input);
            }
        }
        &KvmInputEvent::Key {
            hid_usage,
            pressed,
            repeat: _,
        } => {
            held.record_key(hid_usage, pressed);
            if let Some((scancode, extended)) = keymap::hid_to_windows_scancode(hid_usage) {
                let mut flags = KEYEVENTF_SCANCODE;
                if extended {
                    flags |= KEYEVENTF_EXTENDEDKEY;
                }
                if !pressed {
                    flags |= KEYEVENTF_KEYUP;
                }
                let input = INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: VIRTUAL_KEY(0),
                            wScan: scancode,
                            dwFlags: flags,
                            time: 0,
                            dwExtraInfo: KVM_INJECTED_EVENT_TAG as usize,
                        },
                    },
                };
                send_single_input(input);
            }
        }
        KvmInputEvent::TextInput { text } => {
            let mut inputs = Vec::new();
            for code_unit in text.encode_utf16() {
                inputs.push(INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: VIRTUAL_KEY(0),
                            wScan: code_unit,
                            dwFlags: KEYEVENTF_UNICODE,
                            time: 0,
                            dwExtraInfo: KVM_INJECTED_EVENT_TAG as usize,
                        },
                    },
                });
                inputs.push(INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: VIRTUAL_KEY(0),
                            wScan: code_unit,
                            dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                            time: 0,
                            dwExtraInfo: KVM_INJECTED_EVENT_TAG as usize,
                        },
                    },
                });
            }
            if !inputs.is_empty() {
                unsafe {
                    let _ = SendInput(&inputs, size_of::<INPUT>() as i32);
                }
            }
        }
        KvmInputEvent::ReleaseAll => {}
    }
}
