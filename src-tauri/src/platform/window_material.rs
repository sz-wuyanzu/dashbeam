//! Per-OS native window backdrop material (L0 of the 4-layer Liquid Glass model).
//!
//! Zero private APIs are used:
//! - On macOS 26+ (Tahoe), probes the public AppKit class `NSGlassEffectView`
//!   at runtime and inserts it behind the `WKWebView`. On earlier macOS releases
//!   (or if `NSGlassEffectView` is unavailable), falls back gracefully to the
//!   public `NSVisualEffectView` (`UnderWindowBackground`, behind-window blending,
//!   follows window active state).
//! - On Windows 11/10, configures Mica Alt (`Tabbed`) with `Acrylic` fallback
//!   through Tauri's public `EffectsBuilder`.
//! - On Linux, acts as a safe no-op because compositor behavior varies widely
//!   across Wayland/X11 sessions and the frontend keeps an opaque canvas.

use tauri::WebviewWindow;

/// Which public AppKit backing view strategy to install on macOS.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacosBackingStrategy {
    /// Public macOS 26+ (Tahoe) `NSGlassEffectView`.
    GlassEffectView,
    /// Public `NSVisualEffectView` fallback for macOS 15 and earlier.
    VisualEffectView,
}

/// Pure selector helper so the fallback decision is unit-testable without AppKit.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn select_macos_backing_strategy(has_glass_effect_view: bool) -> MacosBackingStrategy {
    if has_glass_effect_view {
        MacosBackingStrategy::GlassEffectView
    } else {
        MacosBackingStrategy::VisualEffectView
    }
}

/// Installs the native L0 window material behind the main `WKWebView` / WebView2.
pub fn apply_main_window_material(window: &WebviewWindow) {
    #[cfg(target_os = "macos")]
    apply_macos_material(window);

    #[cfg(target_os = "windows")]
    apply_windows_material(window);

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let _ = window;
}

#[cfg(target_os = "macos")]
fn apply_macos_material(window: &WebviewWindow) {
    use objc::runtime::{Class, Object, BOOL, NO};
    use objc::{msg_send, sel, sel_impl, Encode, Encoding};
    use std::ptr;

    #[repr(C)]
    #[derive(Copy, Clone, Debug)]
    struct NsPoint {
        x: f64,
        y: f64,
    }

    unsafe impl Encode for NsPoint {
        fn encode() -> Encoding {
            unsafe { Encoding::from_str("{CGPoint=dd}") }
        }
    }

    #[repr(C)]
    #[derive(Copy, Clone, Debug)]
    struct NsSize {
        width: f64,
        height: f64,
    }

    unsafe impl Encode for NsSize {
        fn encode() -> Encoding {
            unsafe { Encoding::from_str("{CGSize=dd}") }
        }
    }

    #[repr(C)]
    #[derive(Copy, Clone, Debug)]
    struct NsRect {
        origin: NsPoint,
        size: NsSize,
    }

    unsafe impl Encode for NsRect {
        fn encode() -> Encoding {
            unsafe { Encoding::from_str("{CGRect={CGPoint=dd}{CGSize=dd}}") }
        }
    }

    // Public AppKit constants.
    const NS_VIEW_WIDTH_SIZABLE: usize = 1 << 1;
    const NS_VIEW_HEIGHT_SIZABLE: usize = 1 << 4;
    const NS_WINDOW_BELOW: isize = -1;
    // NSGlassEffectViewStyleRegular = 0 (public on macOS 26+).
    const NS_GLASS_EFFECT_STYLE_REGULAR: isize = 0;
    // NSVisualEffectMaterialUnderWindowBackground = 21.
    const NS_VISUAL_EFFECT_MATERIAL_UNDER_WINDOW_BACKGROUND: isize = 21;
    // NSVisualEffectBlendingModeBehindWindow = 0.
    const NS_VISUAL_EFFECT_BLENDING_MODE_BEHIND_WINDOW: isize = 0;
    // NSVisualEffectStateFollowsWindowActiveState = 0.
    const NS_VISUAL_EFFECT_STATE_FOLLOWS_WINDOW_ACTIVE_STATE: isize = 0;

    let Ok(ns_win_raw) = window.ns_window() else {
        tracing::warn!("failed to obtain NSWindow handle for glass backing");
        return;
    };
    let ns_win_addr = ns_win_raw as usize;
    if ns_win_addr == 0 {
        return;
    }

    let result = window.run_on_main_thread(move || unsafe {
        let ns_win = ns_win_addr as *mut Object;

        // Ensure the NSWindow itself is transparent so the backing material shows through.
        let _: () = msg_send![ns_win, setOpaque: NO];
        if let Some(ns_color_cls) = Class::get("NSColor") {
            let clear: *mut Object = msg_send![ns_color_cls, clearColor];
            if !clear.is_null() {
                let _: () = msg_send![ns_win, setBackgroundColor: clear];
            }
        }

        let content_view: *mut Object = msg_send![ns_win, contentView];
        if content_view.is_null() {
            return;
        }

        let glass_cls = Class::get("NSGlassEffectView");
        let vev_cls = Class::get("NSVisualEffectView");

        // Idempotency guard: skip if a native backing view is already installed.
        let subviews: *mut Object = msg_send![content_view, subviews];
        if !subviews.is_null() {
            let count: usize = msg_send![subviews, count];
            for idx in 0..count {
                let subview: *mut Object = msg_send![subviews, objectAtIndex: idx];
                if subview.is_null() {
                    continue;
                }
                let is_glass: BOOL = match glass_cls {
                    Some(cls) => msg_send![subview, isKindOfClass: cls],
                    None => NO,
                };
                let is_vev: BOOL = match vev_cls {
                    Some(cls) => msg_send![subview, isKindOfClass: cls],
                    None => NO,
                };
                if is_glass != NO || is_vev != NO {
                    return;
                }
            }
        }

        let bounds: NsRect = msg_send![content_view, bounds];
        let strategy = select_macos_backing_strategy(glass_cls.is_some());

        let (backing_cls, active_strategy) = match (strategy, glass_cls, vev_cls) {
            (MacosBackingStrategy::GlassEffectView, Some(cls), _) => {
                (cls, MacosBackingStrategy::GlassEffectView)
            }
            (_, _, Some(cls)) => (cls, MacosBackingStrategy::VisualEffectView),
            _ => {
                tracing::warn!("neither NSGlassEffectView nor NSVisualEffectView available");
                return;
            }
        };

        let allocated: *mut Object = msg_send![backing_cls, alloc];
        if allocated.is_null() {
            return;
        }
        let view: *mut Object = msg_send![allocated, initWithFrame: bounds];
        if view.is_null() {
            return;
        }

        let mask = NS_VIEW_WIDTH_SIZABLE | NS_VIEW_HEIGHT_SIZABLE;
        let _: () = msg_send![view, setAutoresizingMask: mask];

        match active_strategy {
            MacosBackingStrategy::GlassEffectView => {
                let responds_style: BOOL = msg_send![view, respondsToSelector: sel!(setStyle:)];
                if responds_style != NO {
                    let _: () = msg_send![view, setStyle: NS_GLASS_EFFECT_STYLE_REGULAR];
                }
                tracing::info!("installed public NSGlassEffectView main window backing");
            }
            MacosBackingStrategy::VisualEffectView => {
                let _: () =
                    msg_send![view, setMaterial: NS_VISUAL_EFFECT_MATERIAL_UNDER_WINDOW_BACKGROUND];
                let _: () =
                    msg_send![view, setBlendingMode: NS_VISUAL_EFFECT_BLENDING_MODE_BEHIND_WINDOW];
                let _: () =
                    msg_send![view, setState: NS_VISUAL_EFFECT_STATE_FOLLOWS_WINDOW_ACTIVE_STATE];
                tracing::info!("installed public NSVisualEffectView main window backing");
            }
        }

        let null_view: *mut Object = ptr::null_mut();
        let _: () = msg_send![content_view, addSubview: view positioned: NS_WINDOW_BELOW relativeTo: null_view];
        // Balance alloc/init retain count now that `content_view` retains the subview.
        let _: () = msg_send![view, release];
    });

    if let Err(error) = result {
        tracing::warn!(%error, "failed to dispatch macOS glass backing setup on main thread");
    }
}

#[cfg(target_os = "windows")]
fn apply_windows_material(window: &WebviewWindow) {
    use tauri::window::{Effect, EffectsBuilder};

    let effects = EffectsBuilder::new()
        .effects([Effect::Tabbed, Effect::Acrylic])
        .build();

    if let Err(error) = window.set_effects(effects) {
        tracing::warn!(%error, "failed to apply Windows backdrop effects");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_glass_effect_view_when_available() {
        assert_eq!(
            select_macos_backing_strategy(true),
            MacosBackingStrategy::GlassEffectView
        );
    }

    #[test]
    fn falls_back_to_visual_effect_view_when_unavailable() {
        assert_eq!(
            select_macos_backing_strategy(false),
            MacosBackingStrategy::VisualEffectView
        );
    }
}
