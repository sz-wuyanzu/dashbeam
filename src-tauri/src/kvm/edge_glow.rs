//! Native transparent, click-through edge glow overlay window shown for ~300ms
//! at the exact crossing edge & height whenever KVM control crosses screens.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use engine::KvmEdge;
use tauri::{
    AppHandle, Emitter as _, LogicalPosition, LogicalSize, Manager as _, PhysicalPosition,
    PhysicalSize, Position, Size, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};

use super::types::KvmEdgeGlowEventDto;

pub const KVM_EDGE_GLOW_LABEL: &str = "kvm-edge-glow";
const EDGE_STRIP_THICKNESS_LOGICAL: f64 = 38.0;
const EDGE_GLOW_HIDE_DELAY_MS: u64 = 520;
const EDGE_GLOW_MIN_INTERVAL_MS: u64 = 90;

static GLOW_SEQ: AtomicU64 = AtomicU64::new(0);
static LAST_GLOW_TIME: Mutex<Option<Instant>> = Mutex::new(None);
static LAST_OVERLAY_GEOMETRY: Mutex<Option<(KvmEdge, i32, i32, u32, u32)>> = Mutex::new(None);

#[cfg(target_os = "macos")]
fn apply_macos_overlay_behavior(window: &WebviewWindow) {
    use objc::runtime::{Object, NO, YES};
    use objc::{msg_send, sel, sel_impl};

    const NS_WINDOW_COLLECTION_BEHAVIOR_CAN_JOIN_ALL_SPACES: usize = 1 << 0;
    const NS_WINDOW_COLLECTION_BEHAVIOR_IGNORES_CYCLE: usize = 1 << 6;
    const NS_WINDOW_COLLECTION_BEHAVIOR_FULL_SCREEN_AUXILIARY: usize = 1 << 8;

    let Ok(ns_win_raw) = window.ns_window() else {
        return;
    };
    let ns_win_addr = ns_win_raw as usize;
    if ns_win_addr == 0 {
        return;
    }
    let _ = window.run_on_main_thread(move || unsafe {
        let ns_win = ns_win_addr as *mut Object;
        let current: usize = msg_send![ns_win, collectionBehavior];
        let desired = current
            | NS_WINDOW_COLLECTION_BEHAVIOR_CAN_JOIN_ALL_SPACES
            | NS_WINDOW_COLLECTION_BEHAVIOR_IGNORES_CYCLE
            | NS_WINDOW_COLLECTION_BEHAVIOR_FULL_SCREEN_AUXILIARY;
        let _: () = msg_send![ns_win, setCollectionBehavior: desired];
        let _: () = msg_send![ns_win, setHidesOnDeactivate: NO];
        let _: () = msg_send![ns_win, setIgnoresMouseEvents: YES];
    });
}

#[cfg(not(target_os = "macos"))]
fn apply_macos_overlay_behavior(_window: &WebviewWindow) {}

/// Orders the non-focusable overlay window to the front on macOS without calling
/// `makeKeyAndOrderFront:`, which triggers AppKit's `-[NSWindow makeKeyWindow]`
/// warning on `focusable(false)` windows.
#[cfg(target_os = "macos")]
fn show_non_activating_on_main_thread(window: &WebviewWindow) {
    use objc::runtime::Object;
    use objc::{msg_send, sel, sel_impl};

    let Ok(ns_win_raw) = window.ns_window() else {
        let _ = window.show();
        return;
    };
    let ns_win_addr = ns_win_raw as usize;
    if ns_win_addr == 0 {
        let _ = window.show();
        return;
    }
    unsafe {
        let ns_win = ns_win_addr as *mut Object;
        let _: () = msg_send![ns_win, orderFrontRegardless];
    }
}

#[cfg(not(target_os = "macos"))]
fn show_non_activating_on_main_thread(window: &WebviewWindow) {
    let _ = window.show();
}

fn ensure_overlay_window(app: &AppHandle) -> Result<WebviewWindow, String> {
    if let Some(existing) = app.get_webview_window(KVM_EDGE_GLOW_LABEL) {
        return Ok(existing);
    }

    let builder = WebviewWindowBuilder::new(
        app,
        KVM_EDGE_GLOW_LABEL,
        WebviewUrl::App(PathBuf::from("kvm-edge-glow")),
    )
    .title("DashBeam KVM Edge Glow")
    .decorations(false)
    .transparent(true)
    .shadow(false)
    .resizable(false)
    .always_on_top(true)
    .visible_on_all_workspaces(true)
    .skip_taskbar(true)
    .focusable(false)
    .focused(false)
    .visible(false)
    .inner_size(EDGE_STRIP_THICKNESS_LOGICAL, 320.0);

    let window = builder
        .build()
        .map_err(|e| format!("failed to build kvm edge glow overlay window: {e}"))?;

    let _ = window.set_ignore_cursor_events(true);
    apply_macos_overlay_behavior(&window);
    *LAST_OVERLAY_GEOMETRY
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = None;
    Ok(window)
}

fn position_overlay_for_edge(app: &AppHandle, window: &WebviewWindow, edge: KvmEdge) {
    let monitor = app
        .primary_monitor()
        .ok()
        .flatten()
        .or_else(|| app.available_monitors().ok()?.into_iter().next());
    let Some(monitor) = monitor else {
        return;
    };

    let scale = monitor.scale_factor().max(1.0);
    let pos = monitor.position();
    let size = monitor.size();

    if cfg!(target_os = "macos") {
        let origin_x = pos.x as f64 / scale;
        let origin_y = pos.y as f64 / scale;
        let width = size.width as f64 / scale;
        let height = size.height as f64 / scale;
        let strip = EDGE_STRIP_THICKNESS_LOGICAL;

        let (x, y, w, h) = match edge {
            KvmEdge::Left => (origin_x, origin_y, strip, height),
            KvmEdge::Right => (origin_x + width - strip, origin_y, strip, height),
            KvmEdge::Top => (origin_x, origin_y, width, strip),
            KvmEdge::Bottom => (origin_x, origin_y + height - strip, width, strip),
        };
        let geom = (
            edge,
            x.round() as i32,
            y.round() as i32,
            w.max(1.0).round() as u32,
            h.max(1.0).round() as u32,
        );
        let mut last = LAST_OVERLAY_GEOMETRY
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if *last != Some(geom) {
            let _ = window.set_size(Size::Logical(LogicalSize::new(w, h)));
            let _ = window.set_position(Position::Logical(LogicalPosition::new(x, y)));
            *last = Some(geom);
        }
    } else {
        let origin_x = pos.x;
        let origin_y = pos.y;
        let width = size.width as i32;
        let height = size.height as i32;
        let strip = (EDGE_STRIP_THICKNESS_LOGICAL * scale).round() as i32;

        let (x, y, w, h) = match edge {
            KvmEdge::Left => (origin_x, origin_y, strip, height),
            KvmEdge::Right => (origin_x + width - strip, origin_y, strip, height),
            KvmEdge::Top => (origin_x, origin_y, width, strip),
            KvmEdge::Bottom => (origin_x, origin_y + height - strip, width, strip),
        };
        let pw = w.max(1) as u32;
        let ph = h.max(1) as u32;
        let geom = (edge, x, y, pw, ph);
        let mut last = LAST_OVERLAY_GEOMETRY
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if *last != Some(geom) {
            let _ = window.set_size(Size::Physical(PhysicalSize::new(pw, ph)));
            let _ = window.set_position(Position::Physical(PhysicalPosition::new(x, y)));
            *last = Some(geom);
        }
    }
}

/// Pre-warms the hidden overlay window when KVM is enabled with glow feedback
/// so the very first edge crossing animates with zero webview cold-start lag.
pub fn prewarm(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let _ = ensure_overlay_window(&handle);
    });
}

/// Flashes a subtle ~300ms click-through glow ripple along `edge` at
/// `anchor_percent` (`0..=100`), never stealing keyboard or mouse focus.
pub fn trigger_edge_glow(
    app: &AppHandle,
    edge: KvmEdge,
    anchor_percent: f64,
    target_name: impl Into<String>,
    direction: impl Into<String>,
) {
    {
        let now = Instant::now();
        let mut last = LAST_GLOW_TIME.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_some_and(|t| {
            now.duration_since(t) < Duration::from_millis(EDGE_GLOW_MIN_INTERVAL_MS)
        }) {
            return;
        }
        *last = Some(now);
    }

    let seq = GLOW_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
    let payload = KvmEdgeGlowEventDto {
        id: seq,
        edge,
        anchor_percent: anchor_percent.clamp(6.0, 94.0),
        target_name: target_name.into(),
        direction: direction.into(),
    };

    // Always broadcast to the app so preview views can react too.
    let _ = app.emit("kvm-edge-glow", &payload);

    let handle = app.clone();
    let payload_for_main = payload.clone();
    let _ = app.run_on_main_thread(move || {
        let Ok(window) = ensure_overlay_window(&handle) else {
            return;
        };
        position_overlay_for_edge(&handle, &window, payload_for_main.edge);
        let _ = window.set_ignore_cursor_events(true);
        if !window.is_visible().unwrap_or(false) {
            show_non_activating_on_main_thread(&window);
        }
        let _ = window.emit("kvm-edge-glow", &payload_for_main);
    });

    let hide_handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(EDGE_GLOW_HIDE_DELAY_MS)).await;
        if GLOW_SEQ.load(Ordering::SeqCst) != seq {
            return;
        }
        let main_handle = hide_handle.clone();
        let _ = hide_handle.run_on_main_thread(move || {
            if let Some(window) = main_handle.get_webview_window(KVM_EDGE_GLOW_LABEL) {
                let _ = window.hide();
            }
        });
    });
}

pub fn hide_immediately(app: &AppHandle) {
    GLOW_SEQ.fetch_add(1, Ordering::SeqCst);
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(window) = handle.get_webview_window(KVM_EDGE_GLOW_LABEL) {
            let _ = window.hide();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::KVM_EDGE_GLOW_LABEL;

    #[test]
    fn overlay_capability_grants_edge_glow_events_on_supported_platforms() {
        let raw = include_str!("../../capabilities/kvm-overlay.json");
        let parsed: serde_json::Value =
            serde_json::from_str(raw).expect("kvm-overlay.json must be valid JSON");

        let windows = parsed["windows"]
            .as_array()
            .expect("capabilities.windows must be an array");
        assert!(
            windows
                .iter()
                .any(|w| w.as_str() == Some(KVM_EDGE_GLOW_LABEL)),
            "kvm-overlay.json must cover window `{KVM_EDGE_GLOW_LABEL}`"
        );

        let permissions = parsed["permissions"]
            .as_array()
            .expect("capabilities.permissions must be an array");
        assert!(
            permissions
                .iter()
                .any(|p| p.as_str() == Some("core:event:default")),
            "kvm-overlay.json must grant `core:event:default`"
        );

        let platforms = parsed["platforms"]
            .as_array()
            .expect("capabilities.platforms must be an array");
        for expected in ["macOS", "windows"] {
            assert!(
                platforms.iter().any(|p| p.as_str() == Some(expected)),
                "kvm-overlay.json must include platform `{expected}`"
            );
        }

        let identifier = parsed["identifier"]
            .as_str()
            .expect("kvm-overlay.json must define string `identifier`");
        let tauri_conf: serde_json::Value =
            serde_json::from_str(include_str!("../../tauri.conf.json"))
                .expect("tauri.conf.json must be valid JSON");
        let active_capabilities = tauri_conf["app"]["security"]["capabilities"]
            .as_array()
            .expect("tauri.conf.json app.security.capabilities must be an array");
        assert!(
            active_capabilities
                .iter()
                .any(|c| c.as_str() == Some(identifier)),
            "tauri.conf.json app.security.capabilities must activate `{identifier}`"
        );
    }

    #[test]
    fn macos_bundle_declares_apple_events_entitlement_and_usage_description() {
        let tauri_conf: serde_json::Value =
            serde_json::from_str(include_str!("../../tauri.conf.json"))
                .expect("tauri.conf.json must be valid JSON");
        assert_eq!(
            tauri_conf["bundle"]["macOS"]["entitlements"].as_str(),
            Some("entitlements.plist"),
            "tauri.conf.json bundle.macOS.entitlements must point to entitlements.plist"
        );

        let entitlements = include_str!("../../entitlements.plist");
        assert!(
            entitlements.contains("<key>com.apple.security.automation.apple-events</key>")
                && entitlements.contains("<true/>"),
            "entitlements.plist must grant com.apple.security.automation.apple-events for osascript elevation"
        );

        let info_plist = include_str!("../../Info.plist");
        assert!(
            info_plist.contains("<key>NSAppleEventsUsageDescription</key>"),
            "Info.plist must declare NSAppleEventsUsageDescription"
        );
    }
}
