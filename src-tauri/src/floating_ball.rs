use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem},
    AppHandle, Emitter as _, LogicalSize, Manager as _, Monitor, Position, Size, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder,
};

pub const FLOAT_BALL_LABEL: &str = "float-ball";
pub const FLOAT_PANEL_LABEL: &str = "float-panel";

pub const ORB_WIDTH_LOGICAL: f64 = 64.0;
pub const ORB_HEIGHT_LOGICAL: f64 = 64.0;
pub const STRIP_WIDTH_LOGICAL: f64 = 44.0;
pub const STRIP_HEIGHT_LOGICAL: f64 = 64.0;
pub const CAPSULE_DEFAULT_WIDTH_LOGICAL: f64 = 304.0;
pub const CAPSULE_MIN_WIDTH_LOGICAL: f64 = 180.0;
pub const CAPSULE_MAX_WIDTH_LOGICAL: f64 = 380.0;

pub const PANEL_WIDTH_LOGICAL: f64 = 276.0;
pub const PANEL_HEIGHT_LOGICAL: f64 = 356.0;
pub const PANEL_DROP_HEIGHT_LOGICAL: f64 = 252.0;
pub const PANEL_GAP_LOGICAL: f64 = 8.0;

pub const SNAP_THRESHOLD_LOGICAL: f64 = 36.0;
const FIRST_LAUNCH_MARGIN_LOGICAL: f64 = 16.0;
const PERSIST_FILE_NAME: &str = "floating_ball.json";

const MENU_ID_OPEN_MAIN: &str = "float-ctx-open-main";
const MENU_ID_TOGGLE_MODE: &str = "float-ctx-toggle-mode";
const MENU_ID_TOGGLE_PRIVACY: &str = "float-ctx-toggle-privacy";
const MENU_ID_SEND_CLIPBOARD: &str = "float-ctx-send-clipboard";
const MENU_ID_OPEN_OTP: &str = "float-ctx-open-otp";
const MENU_ID_OPEN_CHAT: &str = "float-ctx-open-chat";
const MENU_ID_HIDE_BALL: &str = "float-ctx-hide";
const MENU_ID_QUIT_APP: &str = "float-ctx-quit";

pub fn is_floating_window_label(label: &str) -> bool {
    matches!(label, FLOAT_BALL_LABEL | FLOAT_PANEL_LABEL)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum FloatingBallMode {
    #[default]
    Orb,
    Strip,
}

impl FloatingBallMode {
    pub fn base_width_logical(self) -> f64 {
        match self {
            Self::Orb => ORB_WIDTH_LOGICAL,
            Self::Strip => STRIP_WIDTH_LOGICAL,
        }
    }

    pub fn base_height_logical(self) -> f64 {
        match self {
            Self::Orb => ORB_HEIGHT_LOGICAL,
            Self::Strip => STRIP_HEIGHT_LOGICAL,
        }
    }

    pub fn from_setting_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "orb" => Some(Self::Orb),
            "strip" => Some(Self::Strip),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DockSide {
    #[default]
    None,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ExpandDirection {
    #[default]
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum PanelViewMode {
    #[default]
    Panel,
    Drop,
}

#[derive(Debug, Clone, Copy)]
pub struct WorkAreaRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
}

impl WorkAreaRect {
    // Cocoa reports a global point space, but Tao scales *each* monitor's
    // origin by that monitor's own backing factor when exposing physical
    // positions. Those rectangles overlap on mixed-DPI setups; normalize
    // both monitor bounds and work areas before doing any hit-testing.
    fn from_native(x: i32, y: i32, width: u32, height: u32, scale: f64, cocoa: bool) -> Self {
        let unit = if cocoa { scale } else { 1.0 };
        Self {
            x: (x as f64 / unit).round() as i32,
            y: (y as f64 / unit).round() as i32,
            width: (width as f64 / unit).round() as u32,
            height: (height as f64 / unit).round() as u32,
            scale_factor: scale / unit,
        }
    }

    fn from_monitor(monitor: &Monitor) -> Self {
        let area = monitor.work_area();
        Self::from_native(
            area.position.x,
            area.position.y,
            area.size.width,
            area.size.height,
            monitor.scale_factor(),
            cfg!(target_os = "macos"),
        )
    }

    fn contains(self, x: i32, y: i32) -> bool {
        (self.x..self.x.saturating_add_unsigned(self.width)).contains(&x)
            && (self.y..self.y.saturating_add_unsigned(self.height)).contains(&y)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersistedBallPlacement {
    pub anchor_x: i32,
    pub anchor_y: i32,
    /// Older development builds persisted physical coordinates on macOS too.
    #[serde(default)]
    pub cocoa_points: bool,
    #[serde(default)]
    pub dock_side: DockSide,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FloatingBallConfigInput {
    pub enabled: bool,
    pub mode: FloatingBallMode,
    pub privacy: bool,
}

impl Default for FloatingBallConfigInput {
    fn default() -> Self {
        Self {
            enabled: true,
            mode: FloatingBallMode::Orb,
            privacy: false,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FloatingBallPlacementState {
    pub enabled: bool,
    pub mode: FloatingBallMode,
    pub privacy: bool,
    pub dock_side: DockSide,
    pub expand_direction: ExpandDirection,
    pub capsule_expanded: bool,
    pub main_focused: bool,
    pub panel_mode: PanelViewMode,
    pub panel_visible: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FloatingContextMenuLabels {
    pub open_main: String,
    pub switch_mode: String,
    pub toggle_privacy: String,
    pub send_clipboard: String,
    pub open_otp: String,
    pub open_chat: String,
    pub hide_ball: String,
    pub quit_app: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum FloatingClipboardPayload {
    Files {
        paths: Vec<String>,
    },
    Image {
        path: String,
    },
    Text {
        text: String,
    },
    Empty,
    #[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
    Fallback,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct MenuActionPayload {
    action: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mode: Option<FloatingBallMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    privacy: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    route: Option<&'static str>,
}

#[derive(Debug, Clone)]
struct DragSession {
    start_anchor: (i32, i32),
    grab_points: (f64, f64),
}

struct FloatingBallInner {
    config: FloatingBallConfigInput,
    anchor_x: i32,
    anchor_y: i32,
    has_anchor: bool,
    dock_side: DockSide,
    expand_direction: ExpandDirection,
    capsule_expanded: bool,
    capsule_width_logical: f64,
    panel_visible: bool,
    panel_mode: PanelViewMode,
    drag: Option<DragSession>,
    data_dir: Option<PathBuf>,
}

pub struct FloatingBallManager {
    inner: Mutex<FloatingBallInner>,
}

/// Computes the initial desktop anchor position on first launch (no saved placement).
pub fn default_anchor_position(
    work_area: WorkAreaRect,
    base_w_phys: i32,
    base_h_phys: i32,
    mode: FloatingBallMode,
) -> (i32, i32, DockSide, ExpandDirection) {
    let margin = (FIRST_LAUNCH_MARGIN_LOGICAL * work_area.scale_factor).round() as i32;
    let right_edge = (work_area.x + work_area.width as i32 - base_w_phys).max(work_area.x);
    let x = if mode == FloatingBallMode::Strip {
        right_edge
    } else {
        (right_edge - margin).max(work_area.x)
    };
    let raw_y = work_area.y + ((work_area.height as f64) * 0.72).round() as i32;
    let max_y = (work_area.y + work_area.height as i32 - base_h_phys).max(work_area.y);
    let y = raw_y.clamp(work_area.y, max_y);
    let dock_side = if mode == FloatingBallMode::Strip {
        DockSide::Right
    } else {
        DockSide::None
    };
    (x, y, dock_side, ExpandDirection::Left)
}

/// Strictly clamps the floating ball inside `work_area` (preventing dual-monitor bleed)
/// and applies magnetic edge snapping within `SNAP_THRESHOLD_LOGICAL` (or forced edge
/// snapping in `Strip` mode).
pub fn clamp_and_snap_anchor(
    x: i32,
    y: i32,
    base_w_phys: i32,
    base_h_phys: i32,
    work_area: WorkAreaRect,
    force_edge_snap: bool,
) -> (i32, i32, DockSide, ExpandDirection) {
    let min_x = work_area.x;
    let max_x = (work_area.x + work_area.width as i32 - base_w_phys).max(min_x);
    let min_y = work_area.y;
    let max_y = (work_area.y + work_area.height as i32 - base_h_phys).max(min_y);

    let clamped_x = x.clamp(min_x, max_x);
    let clamped_y = y.clamp(min_y, max_y);

    let dist_left = clamped_x - min_x;
    let dist_right = max_x - clamped_x;
    let snap_px = (SNAP_THRESHOLD_LOGICAL * work_area.scale_factor).round() as i32;

    let (snapped_x, dock_side) = if force_edge_snap {
        if dist_left <= dist_right {
            (min_x, DockSide::Left)
        } else {
            (max_x, DockSide::Right)
        }
    } else if dist_left <= snap_px && dist_left <= dist_right {
        (min_x, DockSide::Left)
    } else if dist_right <= snap_px {
        (max_x, DockSide::Right)
    } else {
        (clamped_x, DockSide::None)
    };

    let expand_dir = compute_expand_direction(snapped_x, base_w_phys, dock_side, work_area);
    (snapped_x, clamped_y, dock_side, expand_dir)
}

pub fn compute_expand_direction(
    anchor_x: i32,
    base_w_phys: i32,
    dock_side: DockSide,
    work_area: WorkAreaRect,
) -> ExpandDirection {
    match dock_side {
        DockSide::Left => ExpandDirection::Right,
        DockSide::Right => ExpandDirection::Left,
        DockSide::None => {
            let ball_center = anchor_x + base_w_phys / 2;
            let screen_center = work_area.x + (work_area.width as i32) / 2;
            if ball_center >= screen_center {
                ExpandDirection::Left
            } else {
                ExpandDirection::Right
            }
        }
    }
}

/// Computes the desktop `(x, y)` of the `"float-ball"` window when resizing to `target_w_phys`
/// so the orb anchor itself stays stationary on screen.
pub fn compute_capsule_window_frame(
    anchor_x: i32,
    anchor_y: i32,
    base_w_phys: i32,
    target_w_phys: i32,
    target_h_phys: i32,
    expand_dir: ExpandDirection,
    work_area: WorkAreaRect,
) -> (i32, i32) {
    let min_x = work_area.x;
    let max_x = (work_area.x + work_area.width as i32 - target_w_phys).max(min_x);
    let min_y = work_area.y;
    let max_y = (work_area.y + work_area.height as i32 - target_h_phys).max(min_y);

    let raw_x = if target_w_phys <= base_w_phys {
        anchor_x
    } else {
        match expand_dir {
            ExpandDirection::Right => anchor_x,
            ExpandDirection::Left => anchor_x + base_w_phys - target_w_phys,
        }
    };

    (raw_x.clamp(min_x, max_x), anchor_y.clamp(min_y, max_y))
}

/// Computes smart quadrant placement for `"float-panel"` next to `"float-ball"`,
/// clamped strictly inside `work_area`.
#[allow(clippy::too_many_arguments)]
pub fn compute_panel_position(
    anchor_x: i32,
    anchor_y: i32,
    base_w_phys: i32,
    base_h_phys: i32,
    panel_w_phys: i32,
    panel_h_phys: i32,
    gap_phys: i32,
    expand_dir: ExpandDirection,
    work_area: WorkAreaRect,
) -> (i32, i32) {
    let min_x = work_area.x;
    let max_x = (work_area.x + work_area.width as i32 - panel_w_phys).max(min_x);
    let min_y = work_area.y;
    let max_y = (work_area.y + work_area.height as i32 - panel_h_phys).max(min_y);

    let left_candidate = anchor_x - gap_phys - panel_w_phys;
    let right_candidate = anchor_x + base_w_phys + gap_phys;

    let raw_x = match expand_dir {
        ExpandDirection::Left => {
            if left_candidate >= min_x {
                left_candidate
            } else {
                right_candidate
            }
        }
        ExpandDirection::Right => {
            if right_candidate <= max_x {
                right_candidate
            } else {
                left_candidate
            }
        }
    };

    // Prefer aligning top edges when there is room below; otherwise align bottom edges.
    let raw_y = if anchor_y + panel_h_phys <= work_area.y + work_area.height as i32 {
        anchor_y
    } else {
        anchor_y + base_h_phys - panel_h_phys
    };

    (raw_x.clamp(min_x, max_x), raw_y.clamp(min_y, max_y))
}

fn load_persisted_placement(data_dir: &Path) -> Option<PersistedBallPlacement> {
    let raw = std::fs::read_to_string(data_dir.join(PERSIST_FILE_NAME)).ok()?;
    serde_json::from_str(&raw).ok()
}

fn save_persisted_placement(data_dir: &Path, placement: &PersistedBallPlacement) {
    if let Ok(json) = serde_json::to_string_pretty(placement) {
        if let Err(error) = std::fs::write(data_dir.join(PERSIST_FILE_NAME), json) {
            tracing::warn!(%error, "Failed to persist floating ball placement");
        }
    }
}

fn select_monitor_for_point(app: &AppHandle, x: i32, y: i32) -> Option<WorkAreaRect> {
    let monitors = app.available_monitors().ok().unwrap_or_default();
    if monitors.is_empty() {
        return app
            .primary_monitor()
            .ok()
            .flatten()
            .as_ref()
            .map(WorkAreaRect::from_monitor);
    }

    // Check direct containment inside full monitor bounds first.
    for monitor in &monitors {
        let pos = monitor.position();
        let size = monitor.size();
        let rect = WorkAreaRect::from_native(
            pos.x,
            pos.y,
            size.width,
            size.height,
            monitor.scale_factor(),
            cfg!(target_os = "macos"),
        );
        if rect.contains(x, y) {
            return Some(WorkAreaRect::from_monitor(monitor));
        }
    }

    // Otherwise choose the monitor with minimum squared distance to its work area.
    monitors
        .iter()
        .min_by_key(|monitor| {
            let area = WorkAreaRect::from_monitor(monitor);
            let cx = x.clamp(area.x, area.x.saturating_add_unsigned(area.width));
            let cy = y.clamp(area.y, area.y.saturating_add_unsigned(area.height));
            let dx = x as i128 - cx as i128;
            let dy = y as i128 - cy as i128;
            dx * dx + dy * dy
        })
        .map(WorkAreaRect::from_monitor)
}

fn desktop_position(x: i32, y: i32) -> Position {
    #[cfg(target_os = "macos")]
    {
        Position::Logical(tauri::LogicalPosition::new(x as f64, y as f64))
    }
    #[cfg(not(target_os = "macos"))]
    {
        Position::Physical(tauri::PhysicalPosition::new(x, y))
    }
}

fn primary_or_fallback_work_area(app: &AppHandle) -> WorkAreaRect {
    app.primary_monitor()
        .ok()
        .flatten()
        .or_else(|| app.available_monitors().ok()?.into_iter().next())
        .map(|m| WorkAreaRect::from_monitor(&m))
        .unwrap_or(WorkAreaRect {
            x: 0,
            y: 0,
            width: 1440,
            height: 900,
            scale_factor: 1.0,
        })
}

pub fn is_main_window_actively_focused(app: &AppHandle) -> bool {
    let Some(main) = app.get_webview_window("main") else {
        return false;
    };
    let visible = main.is_visible().unwrap_or(false);
    let minimized = main.is_minimized().unwrap_or(false);
    let focused = main.is_focused().unwrap_or(false);
    visible && !minimized && focused
}

fn build_state_snapshot(app: &AppHandle, inner: &FloatingBallInner) -> FloatingBallPlacementState {
    FloatingBallPlacementState {
        enabled: inner.config.enabled,
        mode: inner.config.mode,
        privacy: inner.config.privacy,
        dock_side: inner.dock_side,
        expand_direction: inner.expand_direction,
        capsule_expanded: inner.capsule_expanded,
        main_focused: is_main_window_actively_focused(app),
        panel_mode: inner.panel_mode,
        panel_visible: inner.panel_visible,
    }
}

#[cfg(target_os = "macos")]
fn apply_macos_floating_window_behavior(window: &WebviewWindow) {
    use objc::runtime::{Object, NO};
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
    });
}

#[cfg(not(target_os = "macos"))]
fn apply_macos_floating_window_behavior(_window: &WebviewWindow) {}

/// Shows a non-focusable floating window on macOS via `orderFrontRegardless`
/// instead of `window.show()` (which invokes `makeKeyAndOrderFront:` and logs
/// AppKit's `canBecomeKeyWindow == NO` warning).
#[cfg(target_os = "macos")]
fn show_non_activating(window: &WebviewWindow) -> Result<(), String> {
    use objc::runtime::Object;
    use objc::{msg_send, sel, sel_impl};

    let ns_win_raw = window.ns_window().map_err(|e| e.to_string())?;
    let ns_win_addr = ns_win_raw as usize;
    if ns_win_addr == 0 {
        return window.show().map_err(|e| e.to_string());
    }
    window
        .run_on_main_thread(move || unsafe {
            let ns_win = ns_win_addr as *mut Object;
            let _: () = msg_send![ns_win, orderFrontRegardless];
        })
        .map_err(|e| e.to_string())
}

#[cfg(not(target_os = "macos"))]
fn show_non_activating(window: &WebviewWindow) -> Result<(), String> {
    window.show().map_err(|e| e.to_string())
}

fn ensure_float_ball_window(
    app: &AppHandle,
    privacy: bool,
    mode: FloatingBallMode,
) -> Result<WebviewWindow, String> {
    if let Some(existing) = app.get_webview_window(FLOAT_BALL_LABEL) {
        return Ok(existing);
    }

    let window = WebviewWindowBuilder::new(
        app,
        FLOAT_BALL_LABEL,
        WebviewUrl::App(PathBuf::from("float")),
    )
    .title("DashBeam Float")
    .inner_size(mode.base_width_logical(), mode.base_height_logical())
    .resizable(false)
    .maximizable(false)
    .minimizable(false)
    .decorations(false)
    .transparent(true)
    .shadow(false)
    .always_on_top(true)
    .visible_on_all_workspaces(true)
    .skip_taskbar(true)
    .focusable(false)
    .focused(false)
    .accept_first_mouse(true)
    .content_protected(privacy)
    .visible(false)
    .build()
    .map_err(|e| format!("Failed to create floating ball window: {e}"))?;

    apply_macos_floating_window_behavior(&window);
    Ok(window)
}

fn ensure_float_panel_window(app: &AppHandle, privacy: bool) -> Result<WebviewWindow, String> {
    if let Some(existing) = app.get_webview_window(FLOAT_PANEL_LABEL) {
        return Ok(existing);
    }

    let window = WebviewWindowBuilder::new(
        app,
        FLOAT_PANEL_LABEL,
        WebviewUrl::App(PathBuf::from("float-panel")),
    )
    .title("DashBeam Quick Panel")
    .inner_size(PANEL_WIDTH_LOGICAL, PANEL_HEIGHT_LOGICAL)
    .resizable(false)
    .maximizable(false)
    .minimizable(false)
    .decorations(false)
    .transparent(true)
    .shadow(false)
    .always_on_top(true)
    .visible_on_all_workspaces(true)
    .skip_taskbar(true)
    .focusable(false)
    .focused(false)
    .accept_first_mouse(true)
    .content_protected(privacy)
    .visible(false)
    .build()
    .map_err(|e| format!("Failed to create floating panel window: {e}"))?;

    apply_macos_floating_window_behavior(&window);
    Ok(window)
}

fn apply_ball_geometry(app: &AppHandle, window: &WebviewWindow, inner: &mut FloatingBallInner) {
    let work_area = if inner.has_anchor {
        select_monitor_for_point(app, inner.anchor_x, inner.anchor_y)
            .unwrap_or_else(|| primary_or_fallback_work_area(app))
    } else {
        primary_or_fallback_work_area(app)
    };

    let scale = work_area.scale_factor;
    let base_w_logical = inner.config.mode.base_width_logical();
    let base_h_logical = inner.config.mode.base_height_logical();
    let base_w_phys = (base_w_logical * scale).round() as i32;
    let base_h_phys = (base_h_logical * scale).round() as i32;

    if !inner.has_anchor {
        let (ax, ay, dock, exp) =
            default_anchor_position(work_area, base_w_phys, base_h_phys, inner.config.mode);
        inner.anchor_x = ax;
        inner.anchor_y = ay;
        inner.dock_side = dock;
        inner.expand_direction = exp;
        inner.has_anchor = true;
    } else {
        let force_snap = inner.config.mode == FloatingBallMode::Strip;
        let (ax, ay, dock, exp) = clamp_and_snap_anchor(
            inner.anchor_x,
            inner.anchor_y,
            base_w_phys,
            base_h_phys,
            work_area,
            force_snap,
        );
        inner.anchor_x = ax;
        inner.anchor_y = ay;
        inner.dock_side = dock;
        inner.expand_direction = exp;
    }

    let target_w_logical = if inner.capsule_expanded {
        inner
            .capsule_width_logical
            .clamp(CAPSULE_MIN_WIDTH_LOGICAL, CAPSULE_MAX_WIDTH_LOGICAL)
    } else {
        base_w_logical
    };
    let target_w_phys = (target_w_logical * scale).round() as i32;

    let (win_x, win_y) = compute_capsule_window_frame(
        inner.anchor_x,
        inner.anchor_y,
        base_w_phys,
        target_w_phys,
        base_h_phys,
        inner.expand_direction,
        work_area,
    );

    let _ = window.set_size(Size::Logical(LogicalSize::new(
        target_w_logical,
        base_h_logical,
    )));
    let _ = window.set_position(desktop_position(win_x, win_y));
}

pub fn setup_floating_ball(app: &AppHandle) {
    let data_dir = crate::app_paths::data_dir(app).ok();
    let persisted_config = crate::commands::load_persisted_floating_ball_config(app);
    let persisted_placement = data_dir.as_deref().and_then(load_persisted_placement);

    let (anchor_x, anchor_y, has_anchor, dock_side) = match persisted_placement {
        Some(p) => {
            // Existing single-monitor placements migrate exactly. On a legacy mixed-DPI setup,
            // the source screen was not recorded; use the primary scale, then clamp to a work area.
            let unit = if cfg!(target_os = "macos") && !p.cocoa_points {
                app.primary_monitor()
                    .ok()
                    .flatten()
                    .map(|m| m.scale_factor())
                    .unwrap_or(1.0)
            } else {
                1.0
            };
            (
                (p.anchor_x as f64 / unit).round() as i32,
                (p.anchor_y as f64 / unit).round() as i32,
                true,
                p.dock_side,
            )
        }
        None => (0, 0, false, DockSide::None),
    };

    let manager = FloatingBallManager {
        inner: Mutex::new(FloatingBallInner {
            config: persisted_config.clone(),
            anchor_x,
            anchor_y,
            has_anchor,
            dock_side,
            expand_direction: ExpandDirection::Left,
            capsule_expanded: false,
            capsule_width_logical: CAPSULE_DEFAULT_WIDTH_LOGICAL,
            panel_visible: false,
            panel_mode: PanelViewMode::Panel,
            drag: None,
            data_dir,
        }),
    };
    app.manage(manager);

    // Global handler for native floating ball right-click popup menu items.
    app.on_menu_event(|app, event| {
        handle_context_menu_selection(app, event.id().as_ref());
    });

    if persisted_config.enabled {
        match ensure_float_ball_window(app, persisted_config.privacy, persisted_config.mode) {
            Ok(window) => {
                if let Some(mgr) = app.try_state::<FloatingBallManager>() {
                    let mut guard = mgr.inner.lock().expect("floating ball lock");
                    apply_ball_geometry(app, &window, &mut guard);
                }
                if let Err(error) = show_non_activating(&window) {
                    tracing::warn!(%error, "Failed to show floating ball window on startup");
                }
            }
            Err(error) => {
                tracing::warn!(%error, "Could not create floating ball window on startup");
            }
        }
        // Pre-warm the panel webview hidden so the first click or drag-hover opens with zero cold-load flash.
        let _ = ensure_float_panel_window(app, persisted_config.privacy);
    }
}

fn handle_context_menu_selection(app: &AppHandle, menu_id: &str) {
    match menu_id {
        MENU_ID_OPEN_MAIN => {
            hide_panel(app);
            let _ = crate::tray::open_and_focus(app);
        }
        MENU_ID_OPEN_OTP => {
            hide_panel(app);
            let _ = crate::tray::open_and_focus(app);
            let _ = app.emit(
                "floating-ball-menu-action",
                MenuActionPayload {
                    action: "navigate",
                    enabled: None,
                    mode: None,
                    privacy: None,
                    route: Some("/otp"),
                },
            );
        }
        MENU_ID_OPEN_CHAT => {
            hide_panel(app);
            let _ = crate::tray::open_and_focus(app);
            let _ = app.emit(
                "floating-ball-menu-action",
                MenuActionPayload {
                    action: "navigate",
                    enabled: None,
                    mode: None,
                    privacy: None,
                    route: Some("/chat"),
                },
            );
        }
        MENU_ID_SEND_CLIPBOARD => {
            let _ = app.emit(
                "floating-ball-menu-action",
                MenuActionPayload {
                    action: "send-clipboard",
                    enabled: None,
                    mode: None,
                    privacy: None,
                    route: None,
                },
            );
        }
        MENU_ID_TOGGLE_MODE => {
            let next_cfg = {
                let Some(mgr) = app.try_state::<FloatingBallManager>() else {
                    return;
                };
                let guard = mgr.inner.lock().expect("floating ball lock");
                let next_mode = match guard.config.mode {
                    FloatingBallMode::Orb => FloatingBallMode::Strip,
                    FloatingBallMode::Strip => FloatingBallMode::Orb,
                };
                FloatingBallConfigInput {
                    enabled: guard.config.enabled,
                    mode: next_mode,
                    privacy: guard.config.privacy,
                }
            };
            let _ = apply_floating_ball_config_internal(app, next_cfg.clone());
            let _ = app.emit(
                "floating-ball-menu-action",
                MenuActionPayload {
                    action: "set-mode",
                    enabled: None,
                    mode: Some(next_cfg.mode),
                    privacy: None,
                    route: None,
                },
            );
        }
        MENU_ID_TOGGLE_PRIVACY => {
            let next_cfg = {
                let Some(mgr) = app.try_state::<FloatingBallManager>() else {
                    return;
                };
                let guard = mgr.inner.lock().expect("floating ball lock");
                FloatingBallConfigInput {
                    enabled: guard.config.enabled,
                    mode: guard.config.mode,
                    privacy: !guard.config.privacy,
                }
            };
            let _ = apply_floating_ball_config_internal(app, next_cfg.clone());
            let _ = app.emit(
                "floating-ball-menu-action",
                MenuActionPayload {
                    action: "set-privacy",
                    enabled: None,
                    mode: None,
                    privacy: Some(next_cfg.privacy),
                    route: None,
                },
            );
        }
        MENU_ID_HIDE_BALL => {
            set_enabled_from_host(app, false);
        }
        MENU_ID_QUIT_APP => {
            tracing::info!("Quit requested from floating ball menu");
            app.exit(0);
        }
        _ => {}
    }
}

pub fn is_enabled(app: &AppHandle) -> bool {
    let Some(mgr) = app.try_state::<FloatingBallManager>() else {
        return true;
    };
    let enabled = mgr.inner.lock().expect("floating ball lock").config.enabled;
    enabled
}

pub fn toggle_enabled_from_tray(app: &AppHandle) {
    let next = !is_enabled(app);
    set_enabled_from_host(app, next);
}

pub fn set_enabled_from_host(app: &AppHandle, enabled: bool) {
    let next_cfg = {
        let Some(mgr) = app.try_state::<FloatingBallManager>() else {
            return;
        };
        let guard = mgr.inner.lock().expect("floating ball lock");
        FloatingBallConfigInput {
            enabled,
            mode: guard.config.mode,
            privacy: guard.config.privacy,
        }
    };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        match set_floating_ball_config(app.clone(), next_cfg).await {
            Ok(_) => {
                let _ = app.emit(
                    "floating-ball-menu-action",
                    MenuActionPayload {
                        action: "set-enabled",
                        enabled: Some(enabled),
                        mode: None,
                        privacy: None,
                        route: None,
                    },
                );
            }
            Err(error) => tracing::warn!(%error, "Could not toggle floating ball"),
        }
    });
}

pub fn hide_panel(app: &AppHandle) {
    if let Some(mgr) = app.try_state::<FloatingBallManager>() {
        let mut guard = mgr.inner.lock().expect("floating ball lock");
        guard.panel_visible = false;
    }
    if let Some(panel) = app.get_webview_window(FLOAT_PANEL_LABEL) {
        let _ = panel.set_focusable(false);
        let _ = panel.hide();
    }
    let _ = app.emit("floating-panel-visibility", false);
}

pub fn on_panel_unfocused(app: &AppHandle) {
    let should_hide = app
        .try_state::<FloatingBallManager>()
        .map(|mgr| {
            let guard = mgr.inner.lock().expect("floating ball lock");
            guard.panel_visible && guard.panel_mode == PanelViewMode::Panel
        })
        .unwrap_or(false);
    if should_hide {
        hide_panel(app);
    }
}

fn apply_floating_ball_config_internal(
    app: &AppHandle,
    config: FloatingBallConfigInput,
) -> Result<FloatingBallPlacementState, String> {
    let Some(mgr) = app.try_state::<FloatingBallManager>() else {
        return Err("Floating ball manager not initialized".to_string());
    };

    if config.enabled {
        let ball = app
            .get_webview_window(FLOAT_BALL_LABEL)
            .ok_or("Floating ball not ready")?;
        let panel = app
            .get_webview_window(FLOAT_PANEL_LABEL)
            .ok_or("Floating panel not ready")?;
        ball.set_content_protected(config.privacy)
            .map_err(|e| e.to_string())?;
        panel
            .set_content_protected(config.privacy)
            .map_err(|e| e.to_string())?;

        let snapshot = {
            let mut guard = mgr.inner.lock().expect("floating ball lock");
            let mode_changed = guard.config.mode != config.mode;
            guard.config = config;
            if mode_changed {
                guard.capsule_expanded = false;
            }
            apply_ball_geometry(app, &ball, &mut guard);
            if mode_changed {
                if let Some(data_dir) = guard.data_dir.as_deref() {
                    save_persisted_placement(
                        data_dir,
                        &PersistedBallPlacement {
                            anchor_x: guard.anchor_x,
                            anchor_y: guard.anchor_y,
                            dock_side: guard.dock_side,
                            cocoa_points: cfg!(target_os = "macos"),
                        },
                    );
                }
            }
            build_state_snapshot(app, &guard)
        };
        show_non_activating(&ball)?;
        crate::tray::refresh_floating_ball_item(app);
        let _ = app.emit("floating-ball-state", &snapshot);
        Ok(snapshot)
    } else {
        hide_panel(app);
        if let Some(ball) = app.get_webview_window(FLOAT_BALL_LABEL) {
            let _ = ball.hide();
        }
        let snapshot = {
            let mut guard = mgr.inner.lock().expect("floating ball lock");
            guard.config = config;
            guard.capsule_expanded = false;
            guard.drag = None;
            build_state_snapshot(app, &guard)
        };
        crate::tray::refresh_floating_ball_item(app);
        let _ = app.emit("floating-ball-state", &snapshot);
        Ok(snapshot)
    }
}

#[cfg(target_os = "macos")]
fn desktop_cursor(_app: &AppHandle) -> Option<(f64, f64)> {
    use objc::{class, msg_send, sel, sel_impl};

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NSPoint {
        x: f64,
        y: f64,
    }

    unsafe {
        let pt: NSPoint = msg_send![class!(NSEvent), mouseLocation];
        // Match Tao's top-left logical coordinate space (CoreGraphics' main display).
        Some((
            pt.x,
            core_graphics::display::CGDisplay::main().pixels_high() as f64 - pt.y,
        ))
    }
}

#[cfg(not(target_os = "macos"))]
fn desktop_cursor(app: &AppHandle) -> Option<(f64, f64)> {
    app.cursor_position().ok().map(|p| (p.x, p.y))
}

#[tauri::command]
pub fn get_floating_ball_state(app: AppHandle) -> Result<FloatingBallPlacementState, String> {
    let Some(mgr) = app.try_state::<FloatingBallManager>() else {
        return Err("Floating ball manager not initialized".to_string());
    };
    let guard = mgr.inner.lock().expect("floating ball lock");
    Ok(build_state_snapshot(&app, &guard))
}

#[tauri::command]
pub async fn set_floating_ball_config(
    app: AppHandle,
    config: FloatingBallConfigInput,
) -> Result<FloatingBallPlacementState, String> {
    // WebView2 cannot create a new webview inside a synchronous IPC/menu handler.
    // This path matters when the app started with both widgets disabled.
    if config.enabled {
        ensure_float_ball_window(&app, config.privacy, config.mode)?;
        ensure_float_panel_window(&app, config.privacy)?;
    }
    // Keep window queries/geometry on the UI thread. Holding our placement lock
    // while waiting on a UI thread that itself handles focus events can deadlock.
    let (tx, rx) = tokio::sync::oneshot::channel();
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let _ = tx.send(apply_floating_ball_config_internal(&handle, config));
    })
    .map_err(|e| e.to_string())?;
    rx.await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn floating_ball_begin_drag(app: AppHandle, grab_x: f64, grab_y: f64) -> Result<(), String> {
    hide_panel(&app);
    let Some(ball) = app.get_webview_window(FLOAT_BALL_LABEL) else {
        return Err("Floating ball window unavailable".to_string());
    };
    let Some(mgr) = app.try_state::<FloatingBallManager>() else {
        return Err("Floating ball manager unavailable".to_string());
    };

    {
        let mut guard = mgr.inner.lock().expect("floating ball lock");
        if guard.capsule_expanded {
            guard.capsule_expanded = false;
            let base_w = guard.config.mode.base_width_logical();
            let base_h = guard.config.mode.base_height_logical();
            let _ = ball.set_size(Size::Logical(LogicalSize::new(base_w, base_h)));
            let _ = ball.set_position(desktop_position(guard.anchor_x, guard.anchor_y));
        }

        // Anchor is the collapsed orb, even when the old window was a leftward
        // capsule. Cocoa enqueues frame changes; querying outer_position here
        // can read the pre-collapse frame and jump by the entire capsule width.
        guard.has_anchor = true;
        guard.dock_side = DockSide::None;

        guard.drag = Some(DragSession {
            start_anchor: (guard.anchor_x, guard.anchor_y),
            grab_points: (grab_x, grab_y),
        });
    }

    Ok(())
}

#[tauri::command]
pub fn floating_ball_update_drag(
    app: AppHandle,
    screen_dx: Option<f64>,
    screen_dy: Option<f64>,
) -> Result<(), String> {
    let Some(ball) = app.get_webview_window(FLOAT_BALL_LABEL) else {
        return Ok(());
    };
    let Some(mgr) = app.try_state::<FloatingBallManager>() else {
        return Ok(());
    };

    let drag_snapshot = {
        let guard = mgr.inner.lock().expect("floating ball lock");
        guard.drag.clone()
    };
    let Some(drag) = drag_snapshot else {
        return Ok(());
    };

    let scale = if cfg!(target_os = "macos") {
        1.0
    } else {
        ball.scale_factor().unwrap_or(1.0)
    };
    let (next_x, next_y) = if let Some((x, y)) = desktop_cursor(&app) {
        (
            (x - drag.grab_points.0 * scale).round() as i32,
            (y - drag.grab_points.1 * scale).round() as i32,
        )
    } else {
        (
            drag.start_anchor
                .0
                .saturating_add((screen_dx.unwrap_or(0.0) * scale).round() as i32),
            drag.start_anchor
                .1
                .saturating_add((screen_dy.unwrap_or(0.0) * scale).round() as i32),
        )
    };
    ball.set_position(desktop_position(next_x, next_y))
        .map_err(|e| e.to_string())?;
    let mut guard = mgr.inner.lock().expect("floating ball lock");
    guard.anchor_x = next_x;
    guard.anchor_y = next_y;

    Ok(())
}

#[tauri::command]
pub fn floating_ball_end_drag(app: AppHandle) -> Result<FloatingBallPlacementState, String> {
    let Some(ball) = app.get_webview_window(FLOAT_BALL_LABEL) else {
        return Err("Floating ball window unavailable".to_string());
    };
    let Some(mgr) = app.try_state::<FloatingBallManager>() else {
        return Err("Floating ball manager unavailable".to_string());
    };

    let snapshot = {
        let mut guard = mgr.inner.lock().expect("floating ball lock");
        guard.drag = None;
        // Last update is serialized before end_drag, but the native frame may
        // not be committed yet. Snap the requested anchor, not the stale frame.

        apply_ball_geometry(&app, &ball, &mut guard);

        if let Some(data_dir) = guard.data_dir.as_deref() {
            save_persisted_placement(
                data_dir,
                &PersistedBallPlacement {
                    anchor_x: guard.anchor_x,
                    anchor_y: guard.anchor_y,
                    dock_side: guard.dock_side,
                    cocoa_points: cfg!(target_os = "macos"),
                },
            );
        }
        build_state_snapshot(&app, &guard)
    };

    let _ = app.emit("floating-ball-state", &snapshot);
    Ok(snapshot)
}

#[tauri::command]
pub fn floating_ball_set_capsule_expanded(
    app: AppHandle,
    expanded: bool,
    width: Option<f64>,
) -> Result<FloatingBallPlacementState, String> {
    let Some(mgr) = app.try_state::<FloatingBallManager>() else {
        return Err("Floating ball manager unavailable".to_string());
    };
    let Some(ball) = app.get_webview_window(FLOAT_BALL_LABEL) else {
        let guard = mgr.inner.lock().expect("floating ball lock");
        return Ok(build_state_snapshot(&app, &guard));
    };

    let snapshot = {
        let mut guard = mgr.inner.lock().expect("floating ball lock");
        if guard.drag.is_some() {
            return Ok(build_state_snapshot(&app, &guard));
        }
        guard.capsule_expanded = expanded;
        if let Some(w) = width {
            guard.capsule_width_logical =
                w.clamp(CAPSULE_MIN_WIDTH_LOGICAL, CAPSULE_MAX_WIDTH_LOGICAL);
        } else {
            guard.capsule_width_logical = CAPSULE_DEFAULT_WIDTH_LOGICAL;
        }
        apply_ball_geometry(&app, &ball, &mut guard);
        build_state_snapshot(&app, &guard)
    };

    let _ = app.emit("floating-ball-state", &snapshot);
    Ok(snapshot)
}

#[tauri::command]
pub fn floating_ball_toggle_panel(
    app: AppHandle,
    mode: Option<PanelViewMode>,
    force_visible: Option<bool>,
) -> Result<bool, String> {
    let Some(mgr) = app.try_state::<FloatingBallManager>() else {
        return Err("Floating ball manager unavailable".to_string());
    };
    let target_mode = mode.unwrap_or(PanelViewMode::Panel);

    let (should_show, anchor_x, anchor_y, ball_mode, expand_dir) = {
        let guard = mgr.inner.lock().expect("floating ball lock");
        if !guard.config.enabled {
            return Ok(false);
        }
        let next_visible = match force_visible {
            Some(v) => v,
            None => !(guard.panel_visible && guard.panel_mode == target_mode),
        };
        (
            next_visible,
            guard.anchor_x,
            guard.anchor_y,
            guard.config.mode,
            guard.expand_direction,
        )
    };

    if !should_show {
        hide_panel(&app);
        return Ok(false);
    }

    let panel = app
        .get_webview_window(FLOAT_PANEL_LABEL)
        .ok_or("Floating panel not ready")?;
    let work_area = select_monitor_for_point(&app, anchor_x, anchor_y)
        .unwrap_or_else(|| primary_or_fallback_work_area(&app));
    let scale = work_area.scale_factor;

    let panel_h_logical = match target_mode {
        PanelViewMode::Panel => PANEL_HEIGHT_LOGICAL,
        PanelViewMode::Drop => PANEL_DROP_HEIGHT_LOGICAL,
    };
    let base_w_phys = (ball_mode.base_width_logical() * scale).round() as i32;
    let base_h_phys = (ball_mode.base_height_logical() * scale).round() as i32;
    let panel_w_phys = (PANEL_WIDTH_LOGICAL * scale).round() as i32;
    let panel_h_phys = (panel_h_logical * scale).round() as i32;
    let gap_phys = (PANEL_GAP_LOGICAL * scale).round() as i32;

    let (px, py) = compute_panel_position(
        anchor_x,
        anchor_y,
        base_w_phys,
        base_h_phys,
        panel_w_phys,
        panel_h_phys,
        gap_phys,
        expand_dir,
        work_area,
    );

    let _ = panel.set_size(Size::Logical(LogicalSize::new(
        PANEL_WIDTH_LOGICAL,
        panel_h_logical,
    )));
    let _ = panel.set_position(desktop_position(px, py));

    match target_mode {
        PanelViewMode::Panel => {
            let _ = panel.set_focusable(true);
            let _ = panel.show();
            let _ = panel.set_focus();
        }
        PanelViewMode::Drop => {
            // Non-activating in file-drop mode so OS Finder/Explorer drag focus is uninterrupted.
            let _ = panel.set_focusable(false);
            let _ = show_non_activating(&panel);
        }
    }

    {
        let mut guard = mgr.inner.lock().expect("floating ball lock");
        guard.panel_visible = true;
        guard.panel_mode = target_mode;
    }

    let _ = app.emit("floating-panel-mode", target_mode);
    let _ = app.emit("floating-panel-visibility", true);
    Ok(true)
}

#[tauri::command]
pub fn floating_ball_hide_panel(app: AppHandle) -> Result<(), String> {
    hide_panel(&app);
    Ok(())
}

#[tauri::command]
pub fn floating_ball_show_context_menu(
    app: AppHandle,
    labels: FloatingContextMenuLabels,
) -> Result<(), String> {
    let Some(ball) = app.get_webview_window(FLOAT_BALL_LABEL) else {
        return Err("Floating ball window unavailable".to_string());
    };

    let open_main = MenuItem::with_id(
        &app,
        MENU_ID_OPEN_MAIN,
        &labels.open_main,
        true,
        None::<&str>,
    )
    .map_err(|e| e.to_string())?;
    let sep1 = PredefinedMenuItem::separator(&app).map_err(|e| e.to_string())?;
    let switch_mode = MenuItem::with_id(
        &app,
        MENU_ID_TOGGLE_MODE,
        &labels.switch_mode,
        true,
        None::<&str>,
    )
    .map_err(|e| e.to_string())?;
    let toggle_privacy = MenuItem::with_id(
        &app,
        MENU_ID_TOGGLE_PRIVACY,
        &labels.toggle_privacy,
        true,
        None::<&str>,
    )
    .map_err(|e| e.to_string())?;
    let sep2 = PredefinedMenuItem::separator(&app).map_err(|e| e.to_string())?;
    let send_clipboard = MenuItem::with_id(
        &app,
        MENU_ID_SEND_CLIPBOARD,
        &labels.send_clipboard,
        true,
        None::<&str>,
    )
    .map_err(|e| e.to_string())?;
    let open_otp = MenuItem::with_id(&app, MENU_ID_OPEN_OTP, &labels.open_otp, true, None::<&str>)
        .map_err(|e| e.to_string())?;
    let open_chat = MenuItem::with_id(
        &app,
        MENU_ID_OPEN_CHAT,
        &labels.open_chat,
        true,
        None::<&str>,
    )
    .map_err(|e| e.to_string())?;
    let sep3 = PredefinedMenuItem::separator(&app).map_err(|e| e.to_string())?;
    let hide_ball = MenuItem::with_id(
        &app,
        MENU_ID_HIDE_BALL,
        &labels.hide_ball,
        true,
        None::<&str>,
    )
    .map_err(|e| e.to_string())?;
    let quit_app = MenuItem::with_id(&app, MENU_ID_QUIT_APP, &labels.quit_app, true, None::<&str>)
        .map_err(|e| e.to_string())?;

    let menu = Menu::with_items(
        &app,
        &[
            &open_main,
            &sep1,
            &switch_mode,
            &toggle_privacy,
            &sep2,
            &send_clipboard,
            &open_otp,
            &open_chat,
            &sep3,
            &hide_ball,
            &quit_app,
        ],
    )
    .map_err(|e| e.to_string())?;

    ball.popup_menu(&menu).map_err(|e| e.to_string())
}

#[cfg(windows)]
mod windows_clipboard;

#[cfg(target_os = "macos")]
mod macos_pasteboard {
    use super::FloatingClipboardPayload;
    use objc::rc::autoreleasepool;
    use objc::runtime::{Object, BOOL, YES};
    use objc::{class, msg_send, sel, sel_impl};
    use std::ffi::CStr;
    use std::io::Cursor;
    use std::os::raw::c_char;
    use std::path::Path;

    const NS_UTF8_STRING_ENCODING: usize = 4;
    const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;
    const MAX_TIFF_BYTES: usize = 64 * 1024 * 1024;

    struct ObjcOwned {
        ptr: *mut Object,
    }

    impl ObjcOwned {
        unsafe fn nsstring(value: &str) -> Self {
            let alloc: *mut Object = msg_send![class!(NSString), alloc];
            if alloc.is_null() {
                return Self {
                    ptr: std::ptr::null_mut(),
                };
            }
            let ptr: *mut Object = msg_send![
                alloc,
                initWithBytes: value.as_ptr()
                length: value.len()
                encoding: NS_UTF8_STRING_ENCODING
            ];
            Self { ptr }
        }
    }

    impl Drop for ObjcOwned {
        fn drop(&mut self) {
            if !self.ptr.is_null() {
                unsafe {
                    let _: () = msg_send![self.ptr, release];
                }
            }
        }
    }

    pub fn write_text(text: &str) -> Result<(), String> {
        autoreleasepool(|| unsafe {
            let pb: *mut Object = msg_send![class!(NSPasteboard), generalPasteboard];
            if pb.is_null() {
                return Err("NSPasteboard unavailable".to_string());
            }
            let _: isize = msg_send![pb, clearContents];
            let ns_str = ObjcOwned::nsstring(text);
            let pb_type = ObjcOwned::nsstring("public.utf8-plain-text");
            if ns_str.ptr.is_null() || pb_type.ptr.is_null() {
                return Err("Failed to allocate NSString for pasteboard".to_string());
            }
            let ok: BOOL = msg_send![pb, setString: ns_str.ptr forType: pb_type.ptr];
            if ok == YES {
                Ok(())
            } else {
                Err("Failed to set string on NSPasteboard".to_string())
            }
        })
    }

    pub fn read_payload(plain_text_only: bool) -> Result<FloatingClipboardPayload, String> {
        autoreleasepool(|| unsafe {
            let pb: *mut Object = msg_send![class!(NSPasteboard), generalPasteboard];
            if pb.is_null() {
                return Err("NSPasteboard unavailable".to_string());
            }

            // 0. Never expose password manager / concealed / transient pasteboard entries.
            let types: *mut Object = msg_send![pb, types];
            if !types.is_null() {
                let count: usize = msg_send![types, count];
                for idx in 0..count {
                    let item: *mut Object = msg_send![types, objectAtIndex: idx];
                    if item.is_null() {
                        continue;
                    }
                    let utf8: *const c_char = msg_send![item, UTF8String];
                    if utf8.is_null() {
                        continue;
                    }
                    if let Ok(uti) = CStr::from_ptr(utf8).to_str() {
                        if crate::kvm::clipboard::is_macos_concealed_pasteboard_type(uti) {
                            return Ok(FloatingClipboardPayload::Empty);
                        }
                    }
                }
            }

            if !plain_text_only {
                // 1. Check copied Finder files first (before TIFF, as Finder also writes file icons as TIFF).
                let filenames_type = ObjcOwned::nsstring("NSFilenamesPboardType");
                if !filenames_type.ptr.is_null() {
                    let list: *mut Object = msg_send![pb, propertyListForType: filenames_type.ptr];
                    if !list.is_null() {
                        let count: usize = msg_send![list, count];
                        let mut paths = Vec::new();
                        for idx in 0..count {
                            let item: *mut Object = msg_send![list, objectAtIndex: idx];
                            if !item.is_null() {
                                let utf8: *const c_char = msg_send![item, UTF8String];
                                if !utf8.is_null() {
                                    let path_str =
                                        CStr::from_ptr(utf8).to_string_lossy().into_owned();
                                    if Path::new(&path_str).exists() {
                                        paths.push(path_str);
                                    }
                                }
                            }
                        }
                        if !paths.is_empty() {
                            return Ok(FloatingClipboardPayload::Files { paths });
                        }
                    }
                }

                // 2. Check PNG image bytes on pasteboard.
                let png_type = ObjcOwned::nsstring("public.png");
                if !png_type.ptr.is_null() {
                    let data: *mut Object = msg_send![pb, dataForType: png_type.ptr];
                    if !data.is_null() {
                        let len: usize = msg_send![data, length];
                        let bytes_ptr: *const u8 = msg_send![data, bytes];
                        if len > 0 && len <= MAX_IMAGE_BYTES && !bytes_ptr.is_null() {
                            let slice = std::slice::from_raw_parts(bytes_ptr, len);
                            let staged = crate::commands::write_staged_clipboard_image(
                                &engine::storage::temp_dir(),
                                slice,
                                Some("image/png"),
                            )?;
                            return Ok(FloatingClipboardPayload::Image {
                                path: staged.to_string_lossy().into_owned(),
                            });
                        }
                    }
                }

                // 3. Check TIFF image bytes (common for macOS screenshots / Preview copies) and transcode to PNG.
                let tiff_type = ObjcOwned::nsstring("public.tiff");
                if !tiff_type.ptr.is_null() {
                    let data: *mut Object = msg_send![pb, dataForType: tiff_type.ptr];
                    if !data.is_null() {
                        let len: usize = msg_send![data, length];
                        let bytes_ptr: *const u8 = msg_send![data, bytes];
                        if len > 0 && len <= MAX_TIFF_BYTES && !bytes_ptr.is_null() {
                            let slice = std::slice::from_raw_parts(bytes_ptr, len);
                            if let Ok(decoded) = image::load_from_memory(slice) {
                                let mut png_buf = Vec::new();
                                if decoded
                                    .write_to(
                                        &mut Cursor::new(&mut png_buf),
                                        image::ImageFormat::Png,
                                    )
                                    .is_ok()
                                    && png_buf.len() <= MAX_IMAGE_BYTES
                                {
                                    let staged = crate::commands::write_staged_clipboard_image(
                                        &engine::storage::temp_dir(),
                                        &png_buf,
                                        Some("image/png"),
                                    )?;
                                    return Ok(FloatingClipboardPayload::Image {
                                        path: staged.to_string_lossy().into_owned(),
                                    });
                                }
                            }
                        }
                    }
                }
            }

            // 4. Check UTF-8 plain text (fallback NSStringPboardType).
            let text_type = ObjcOwned::nsstring("public.utf8-plain-text");
            let mut ns_str: *mut Object = if !text_type.ptr.is_null() {
                msg_send![pb, stringForType: text_type.ptr]
            } else {
                std::ptr::null_mut()
            };
            if ns_str.is_null() {
                let legacy_type = ObjcOwned::nsstring("NSStringPboardType");
                if !legacy_type.ptr.is_null() {
                    ns_str = msg_send![pb, stringForType: legacy_type.ptr];
                }
            }
            if !ns_str.is_null() {
                let utf8: *const c_char = msg_send![ns_str, UTF8String];
                if !utf8.is_null() {
                    let text = CStr::from_ptr(utf8).to_string_lossy().into_owned();
                    if !text.trim().is_empty() {
                        return Ok(FloatingClipboardPayload::Text { text });
                    }
                }
            }

            Ok(FloatingClipboardPayload::Empty)
        })
    }
}

#[tauri::command]
pub async fn floating_ball_copy_text(app: AppHandle, text: String) -> Result<bool, String> {
    #[cfg(target_os = "macos")]
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        app.run_on_main_thread(move || {
            let _ = tx.send(macos_pasteboard::write_text(&text));
        })
        .map_err(|e| e.to_string())?;
        rx.await.map_err(|e| e.to_string())??;
        Ok(true)
    }

    #[cfg(windows)]
    {
        let window = app
            .get_webview_window("main")
            .ok_or("Main window unavailable")?;
        let hwnd = window.hwnd().map_err(|e| e.to_string())?;
        windows_clipboard::write_text(windows::Win32::Foundation::HWND(hwnd.0), &text)
            .map_err(|e| e.to_string())?;
        Ok(true)
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (app, text);
        Ok(false)
    }
}

#[tauri::command]
pub async fn floating_ball_read_clipboard(
    app: AppHandle,
    plain_text_only: Option<bool>,
) -> Result<FloatingClipboardPayload, String> {
    let plain_text_only = plain_text_only.unwrap_or(false);
    #[cfg(target_os = "macos")]
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        app.run_on_main_thread(move || {
            let _ = tx.send(macos_pasteboard::read_payload(plain_text_only));
        })
        .map_err(|e| e.to_string())?;
        rx.await.map_err(|e| e.to_string())?
    }

    #[cfg(windows)]
    {
        let _ = app;
        tokio::task::spawn_blocking(move || windows_clipboard::read(plain_text_only))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (app, plain_text_only);
        Ok(FloatingClipboardPayload::Fallback)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn primary_2x_area() -> WorkAreaRect {
        WorkAreaRect {
            x: 0,
            y: 50,
            width: 2880,
            height: 1700,
            scale_factor: 2.0,
        }
    }

    #[test]
    fn clamps_strictly_inside_work_area_to_prevent_dual_monitor_seam_bleed() {
        let area = primary_2x_area();
        // Attempting to drag 200px off the right edge onto a secondary monitor at x >= 2880:
        let (x, y, dock, expand) = clamp_and_snap_anchor(3080, 900, 128, 128, area, false);
        assert_eq!(x, 2880 - 128);
        assert_eq!(y, 900);
        assert_eq!(dock, DockSide::Right);
        assert_eq!(expand, ExpandDirection::Left);

        // Attempting to drag above top menu bar (y < 50):
        let (x2, y2, dock2, expand2) = clamp_and_snap_anchor(-40, 10, 128, 128, area, false);
        assert_eq!(x2, 0);
        assert_eq!(y2, 50);
        assert_eq!(dock2, DockSide::Left);
        assert_eq!(expand2, ExpandDirection::Right);
    }

    #[test]
    fn snaps_within_magnetic_threshold_and_floats_freely_outside_it() {
        let area = primary_2x_area(); // snap threshold = 36 * 2.0 = 72 phys px
                                      // 60px from left edge -> snaps to 0
        let (sx, _, dock, _) = clamp_and_snap_anchor(60, 500, 128, 128, area, false);
        assert_eq!(sx, 0);
        assert_eq!(dock, DockSide::Left);

        // 90px from left edge -> stays free at 90
        let (fx, _, fdock, fexp) = clamp_and_snap_anchor(90, 500, 128, 128, area, false);
        assert_eq!(fx, 90);
        assert_eq!(fdock, DockSide::None);
        assert_eq!(fexp, ExpandDirection::Right);
    }

    #[test]
    fn strip_mode_forces_snap_to_nearest_horizontal_edge() {
        let area = primary_2x_area();
        let (lx, _, ldock, _) = clamp_and_snap_anchor(900, 500, 88, 128, area, true);
        assert_eq!(lx, 0);
        assert_eq!(ldock, DockSide::Left);

        let (rx, _, rdock, _) = clamp_and_snap_anchor(1900, 500, 88, 128, area, true);
        assert_eq!(rx, 2880 - 88);
        assert_eq!(rdock, DockSide::Right);
    }

    #[test]
    fn capsule_expansion_keeps_orb_right_edge_anchored_without_drift() {
        let area = primary_2x_area();
        let base_w = 128;
        let anchor_x = 2880 - base_w; // 2752
        let target_w = 608;
        let (win_x, win_y) = compute_capsule_window_frame(
            anchor_x,
            600,
            base_w,
            target_w,
            128,
            ExpandDirection::Left,
            area,
        );
        // Right edge of expanded capsule window matches right edge of collapsed orb window!
        assert_eq!(win_x + target_w, anchor_x + base_w);
        assert_eq!(win_y, 600);
    }

    #[test]
    fn panel_quadrant_placement_stays_inside_work_area_in_all_corners() {
        let area = primary_2x_area();
        // Bottom-right corner ball -> panel opens to the left and aligns bottom edge
        let (px, py) = compute_panel_position(
            2752,
            1622,
            128,
            128,
            552,
            712,
            16,
            ExpandDirection::Left,
            area,
        );
        assert_eq!(px, 2752 - 16 - 552);
        assert_eq!(py + 712, 1622 + 128);
        assert!(px >= area.x && px + 552 <= area.x + area.width as i32);
        assert!(py >= area.y && py + 712 <= area.y + area.height as i32);
    }

    #[test]
    fn cocoa_adjacent_retina_and_standard_displays_have_distinct_anchor_spaces() {
        // Tao exposes the primary 1440pt display at 2x and the secondary
        // monitor's origin at 1x. A raw hit-test would put x=1600 in both.
        let primary = WorkAreaRect::from_native(0, 0, 2880, 1800, 2.0, true);
        let external = WorkAreaRect::from_native(1440, 0, 1920, 1080, 1.0, true);
        assert!(!primary.contains(1600, 100));
        assert!(external.contains(1600, 100));
        let (x, y, side, _) = clamp_and_snap_anchor(1444, 100, 64, 64, external, false);
        assert_eq!((x, y, side), (1440, 100, DockSide::Left));
        // Opening a panel on the external monitor must stay there even when
        // the panel was pre-warmed on the 2x monitor (position is in points).
        let (px, _) =
            compute_panel_position(x, y, 64, 64, 276, 356, 8, ExpandDirection::Right, external);
        assert_eq!(px, 1512);
        let standard_windows = WorkAreaRect::from_native(2880, 0, 1920, 1080, 1.5, false);
        assert_eq!(
            (standard_windows.x, standard_windows.scale_factor),
            (2880, 1.5)
        );
    }

    #[test]
    fn persisted_placement_round_trips_through_disk() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let original = PersistedBallPlacement {
            anchor_x: 1420,
            anchor_y: 680,
            cocoa_points: cfg!(target_os = "macos"),
            dock_side: DockSide::Right,
        };
        save_persisted_placement(tmp.path(), &original);
        let loaded = load_persisted_placement(tmp.path()).expect("loaded placement");
        assert_eq!(loaded.anchor_x, 1420);
        assert_eq!(loaded.anchor_y, 680);
        assert_eq!(loaded.dock_side, DockSide::Right);
    }
}
