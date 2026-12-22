use std::collections::HashMap;

use engine::{KvmEdge, KvmOs, KvmScreenMetrics, KvmTransportPath};
use serde::{Deserialize, Serialize};

pub const DEFAULT_CORNER_DEAD_ZONE_PX: u32 = 48;
pub const DEFAULT_EDGE_DWELL_MS: u32 = 0;
pub const DEFAULT_CLIPBOARD_MAX_KB: u32 = 256;
pub const DEFAULT_QUICK_SWITCH_HOTKEY: &str = "Ctrl+Alt+S";
pub const DEFAULT_PANIC_HOTKEY: &str = "Ctrl+Alt+Shift+Esc";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum KvmRole {
    #[default]
    Controller,
    Controlled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum KvmEdgeFeedbackMode {
    #[default]
    Glow,
    Silent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum KvmResidualCursorMode {
    #[default]
    Park,
    Stay,
}

#[allow(dead_code)] // Exercised by shared TS↔Rust parity geometry tests in `kvm/layout.rs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KvmAlignDetent {
    Start,
    Center,
    End,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KvmPreferences {
    pub enabled: bool,
    pub role: KvmRole,
    pub allow_relay: bool,
    #[serde(default = "default_true")]
    pub allow_mobile_controller: bool,
    pub clipboard_sync: bool,
    pub clipboard_max_kb: u32,
    pub swap_cmd_ctrl: bool,
    pub edge_feedback_mode: KvmEdgeFeedbackMode,
    pub sync_floating_ball: bool,
    pub corner_dead_zone_px: u32,
    pub edge_dwell_ms: u32,
    pub quick_switch_hotkey: String,
    pub panic_hotkey: String,
    pub residual_cursor_mode: KvmResidualCursorMode,
    pub invert_scroll: bool,
    pub scroll_speed: f64,
}

impl Default for KvmPreferences {
    fn default() -> Self {
        Self {
            enabled: false,
            role: KvmRole::Controller,
            allow_relay: false,
            allow_mobile_controller: true,
            clipboard_sync: true,
            clipboard_max_kb: DEFAULT_CLIPBOARD_MAX_KB,
            swap_cmd_ctrl: true,
            edge_feedback_mode: KvmEdgeFeedbackMode::Glow,
            sync_floating_ball: true,
            corner_dead_zone_px: DEFAULT_CORNER_DEAD_ZONE_PX,
            edge_dwell_ms: DEFAULT_EDGE_DWELL_MS,
            quick_switch_hotkey: DEFAULT_QUICK_SWITCH_HOTKEY.to_string(),
            panic_hotkey: DEFAULT_PANIC_HOTKEY.to_string(),
            residual_cursor_mode: KvmResidualCursorMode::Park,
            invert_scroll: false,
            scroll_speed: 1.0,
        }
    }
}

impl KvmPreferences {
    pub fn sanitized(mut self) -> Self {
        self.clipboard_max_kb = self.clipboard_max_kb.clamp(16, DEFAULT_CLIPBOARD_MAX_KB);
        self.corner_dead_zone_px = self.corner_dead_zone_px.clamp(0, 160);
        self.edge_dwell_ms = DEFAULT_EDGE_DWELL_MS;
        self.scroll_speed = if self.scroll_speed.is_finite() {
            ((self.scroll_speed.clamp(0.5, 3.0)) * 100.0).round() / 100.0
        } else {
            1.0
        };
        if self.quick_switch_hotkey.trim().is_empty() {
            self.quick_switch_hotkey = DEFAULT_QUICK_SWITCH_HOTKEY.to_string();
        }
        if self.panic_hotkey.trim().is_empty() {
            self.panic_hotkey = DEFAULT_PANIC_HOTKEY.to_string();
        }
        self
    }

    pub fn clipboard_max_bytes(&self) -> usize {
        (self.clipboard_max_kb.clamp(16, DEFAULT_CLIPBOARD_MAX_KB) as usize) * 1024
    }
}

/// Persisted arrangement and cached display metrics for one paired remote screen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KvmRemoteLayoutEntry {
    pub edge: KvmEdge,
    pub offset: i32,
    pub enabled: bool,
    #[serde(default)]
    pub screen: KvmScreenMetrics,
    #[serde(default)]
    pub authorized: bool,
}

impl Default for KvmRemoteLayoutEntry {
    fn default() -> Self {
        Self {
            edge: KvmEdge::Right,
            offset: 0,
            enabled: true,
            screen: KvmScreenMetrics::default(),
            authorized: false,
        }
    }
}

/// Persisted trust record on the Controlled machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KvmTrustedControllerRecord {
    pub id: String,
    pub name: String,
    pub os: KvmOs,
    pub fingerprint: String,
    pub trusted_at_ms: u64,
    pub last_connected_at_ms: u64,
}

/// Root JSON configuration saved atomically at `<app_data_dir>/kvm_config.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct KvmPersistedConfig {
    #[serde(default)]
    pub preferences: KvmPreferences,
    #[serde(default)]
    pub remote_layouts: HashMap<String, KvmRemoteLayoutEntry>,
    #[serde(default)]
    pub trusted_controllers: Vec<KvmTrustedControllerRecord>,
}

/// Screen item DTO matching `frontend/src/lib/kvm-types.ts` `KvmScreen`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KvmScreenDto {
    pub id: String,
    pub name: String,
    pub os: KvmOs,
    pub is_local: bool,
    pub width_px: u32,
    pub height_px: u32,
    pub scale_factor: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edge: Option<KvmEdge>,
    pub offset: i32,
    pub online: bool,
    pub transport: KvmTransportPath,
    pub latency_ms: Option<f64>,
    pub authorized: bool,
    pub enabled: bool,
}

/// Trusted controller DTO matching `frontend/src/lib/kvm-types.ts` `KvmTrustedController`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KvmTrustedControllerDto {
    pub id: String,
    pub name: String,
    pub os: KvmOs,
    pub fingerprint: String,
    pub trusted_at: String,
    pub last_connected_at: String,
    pub transport: KvmTransportPath,
    pub latency_ms: Option<f64>,
    pub online: bool,
}

/// Pending Controlled-side first-time authorization dialog DTO.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KvmPendingAuthRequestDto {
    pub id: String,
    pub name: String,
    pub os: KvmOs,
    pub fingerprint: String,
    pub transport: KvmTransportPath,
    pub latency_ms: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KvmPermissionStatus {
    pub supported: bool,
    pub platform: String,
    pub accessibility_granted: bool,
    pub input_monitoring_granted: bool,
    pub needs_restart_hint: bool,
    #[serde(default)]
    pub elevated: bool,
    #[serde(default)]
    pub secure_input_enabled: bool,
    #[serde(default)]
    pub secure_input_app: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum KvmSessionPhase {
    #[default]
    Idle,
    Connecting,
    Controlling,
    Controlled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KvmActiveSessionStatus {
    pub phase: KvmSessionPhase,
    pub peer_id: Option<String>,
    pub peer_name: Option<String>,
    pub peer_os: Option<KvmOs>,
    pub transport: KvmTransportPath,
    pub latency_ms: Option<f64>,
    pub entry_edge: Option<KvmEdge>,
    pub detail: Option<String>,
}

impl Default for KvmActiveSessionStatus {
    fn default() -> Self {
        Self {
            phase: KvmSessionPhase::Idle,
            peer_id: None,
            peer_name: None,
            peer_os: None,
            transport: KvmTransportPath::Offline,
            latency_ms: None,
            entry_edge: None,
            detail: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KvmEdgeGlowEventDto {
    pub id: u64,
    pub edge: KvmEdge,
    pub anchor_percent: f64,
    pub target_name: String,
    pub direction: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KvmStateSnapshot {
    pub supported: bool,
    pub platform: String,
    pub permissions: KvmPermissionStatus,
    pub local_screen: KvmScreenDto,
    pub remotes: Vec<KvmScreenDto>,
    pub preferences: KvmPreferences,
    pub trusted_controllers: Vec<KvmTrustedControllerDto>,
    pub pending_auth: Option<KvmPendingAuthRequestDto>,
    pub session: KvmActiveSessionStatus,
    pub runtime_error: Option<String>,
}
