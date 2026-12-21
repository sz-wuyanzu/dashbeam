//! Pure-Rust native Cross-Screen KVM (macOS ↔ Windows) over DashBeam's paired
//! Iroh QUIC transport (`KVM_ALPN = /dashbeam/kvm/1`).
//!
//! Architecture:
//! - Fixed topology: Controller (主控端) vs Controlled (被控端)
//! - Zero third-party C++/Qt dependencies (`core-graphics`/`objc` on macOS, `windows` crate on Windows)
//! - Strictly paired devices only; LAN direct by default with opt-in relay toggle
//! - First-time Controlled-side authorization dialog with permanent trust whitelist & one-click revoke
//! - Bidirectional plain-text clipboard sync (256 KiB cap, SHA-256 dedup, concealed item exclusion)
//! - 48px corner dead-zones, proportional magnetic canvas parity, Cmd↔Ctrl auto-swap, panic escape, 1.5s watchdog

pub mod backend;
pub mod clipboard;
pub mod commands;
pub mod edge_glow;
pub mod keymap;
pub mod layout;
pub mod manager;
pub mod trust;
pub mod types;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod stub;
#[cfg(target_os = "windows")]
mod windows;

pub use edge_glow::KVM_EDGE_GLOW_LABEL;
pub use manager::KvmManager;
pub use types::KvmSessionPhase;

/// Returns true if the current desktop OS supports DashBeam Cross-Screen KVM.
pub const fn is_kvm_platform_supported() -> bool {
    cfg!(any(target_os = "macos", target_os = "windows"))
}

pub const fn current_kvm_platform_name() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "macos"
    }
    #[cfg(target_os = "windows")]
    {
        "windows"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "unsupported"
    }
}

pub fn current_kvm_os() -> Option<engine::KvmOs> {
    #[cfg(target_os = "macos")]
    {
        Some(engine::KvmOs::Macos)
    }
    #[cfg(target_os = "windows")]
    {
        Some(engine::KvmOs::Windows)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        None
    }
}
