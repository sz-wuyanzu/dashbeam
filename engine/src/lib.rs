//! # `engine` — stable public API for Tauri and integration tests
//!
//! ## Canonical imports
//!
//! ```ignore
//! use engine::{
//!     download, fetch_metadata, get_or_create_secret, start_share_items,
//!     FileMetadata, ReceiveOptions, SendOptions, SendResult,
//! };
//! ```
//!
//! Desktop/mobile builds use the `native` platform crate (re-exported here).
//! Browser transfer logic lives in `wasm-io` and is reached via the root-level
//! `wasm-bridge` crate, not through this facade.
//!
//! Workspace layout: `protocol` (shared P2P logic) · `native` (disk I/O) · `wasm-io` (memory I/O).

#[cfg(not(target_arch = "wasm32"))]
pub use native::*;

#[cfg(target_arch = "wasm32")]
pub use wasm_io::*;

pub use protocol::identity::unix_now_ms;
/// Shared protocol helpers not re-exported by the platform crates.
pub use protocol::{
    allows_unpaired_control, build_relay_mode, download_to_store, get_relay_status,
    get_relay_status_with_proxy, pairing_host_is_persistent, read_kvm_message,
    relay_fallback_policy, resolve_relay_mode_with_fallback,
    resolve_relay_mode_with_fallback_and_proxy, run_share_session, sanitize_folder_name,
    sha256_hex, should_answer_identity, should_publish_mdns, should_run_background_presence,
    sign_challenge, unpaired_message_allowed, verify_challenge, verify_relays,
    verify_relays_with_proxy, write_kvm_message, ControlMessage, Discoverability,
    DownloadToStoreResult, KvmClipboardPayload, KvmControlMessage, KvmEdge, KvmInputEvent,
    KvmMouseButton, KvmOs, KvmScreenMetrics, KvmTransportPath, PairedDevice, PairingStatus,
    PairingTicket, RelayConfigArg, RelayFallbackPolicy, RelayStatusResponse, ShareSessionOutcome,
    VerifyRelaysResponse, CHAT_MAX_TEXT_BYTES, KVM_ALPN, KVM_KEEPALIVE_INTERVAL_MS,
    KVM_MAX_CLIPBOARD_BYTES, KVM_MAX_CONTROL_FRAME_BYTES, KVM_MAX_FRAME_BYTES,
    KVM_MAX_IMAGE_CLIPBOARD_BYTES, KVM_MAX_INPUT_BATCH_LEN, KVM_MAX_TEXT_FIELD_BYTES,
    KVM_MAX_TEXT_INPUT_BYTES, KVM_PROTOCOL_VERSION, KVM_WATCHDOG_TIMEOUT_MS, METADATA_ALPN,
    PROFILE_AVATAR_MAX_BASE64_BYTES, PROFILE_AVATAR_MAX_BYTES, PROFILE_AVATAR_MAX_DIMENSION,
};
