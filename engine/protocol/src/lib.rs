pub mod control;
pub mod discovery;
pub mod identity;
pub mod kvm;
pub mod nearby;
pub mod pairing;
pub mod pairing_auth;
pub mod progress;
pub mod proxy;
pub mod receive;
pub mod relay;
pub mod send;
pub mod time_compat;
pub mod tls_config;
pub mod types;

pub use control::{
    ChatAttachmentKind, ChatGroupMemberWire, ChatGroupWire, ChatInviteAttachment, ControlMessage,
    GroupSyncAction, InviteResponse, PairingTicket, RememberVote, CHAT_GROUP_MAX_MEMBERS,
    CHAT_GROUP_MAX_NAME_BYTES, CHAT_INVITE_MAX_NAME_BYTES, CHAT_INVITE_MAX_THUMBNAIL_BYTES,
    CHAT_MAX_TEXT_BYTES, CONTROL_ALPN, PROFILE_AVATAR_MAX_BASE64_BYTES, PROFILE_AVATAR_MAX_BYTES,
    PROFILE_AVATAR_MAX_DIMENSION,
};
pub use kvm::{
    read_kvm_message, sha256_hex, write_kvm_message, KvmClipboardPayload, KvmControlMessage,
    KvmEdge, KvmInputEvent, KvmMouseButton, KvmOs, KvmScreenMetrics, KvmTransportPath, KVM_ALPN,
    KVM_KEEPALIVE_INTERVAL_MS, KVM_MAX_CLIPBOARD_BYTES, KVM_MAX_CONTROL_FRAME_BYTES,
    KVM_MAX_FRAME_BYTES, KVM_MAX_IMAGE_CLIPBOARD_BYTES, KVM_MAX_INPUT_BATCH_LEN,
    KVM_MAX_TEXT_FIELD_BYTES, KVM_MAX_TEXT_INPUT_BYTES, KVM_PROTOCOL_VERSION,
    KVM_WATCHDOG_TIMEOUT_MS,
};
pub use identity::{
    default_device_type, default_display_name, detect_os, device_type_from_chassis,
    device_type_from_mac_model, is_placeholder_display_name, is_valid_avatar_hash,
    normalize_display_name, sanitize_folder_name, DeviceMetaFile, PairedDevice, PairedDeviceList,
    PairingStatus,
};
pub use pairing::{
    pairing_host_is_persistent, PAIRING_VOTE_TIMEOUT_SECS, PAIRED_INVITE_WAIT_SECS,
    PAIRED_RECONNECT_MAX_SECS, PAIRED_RECONNECT_MIN_SECS, PRESENCE_CONNECT_TIMEOUT_SECS,
    RECENT_PAIRING_GRACE_MS, SETTLING_PAIRING_RETRY_SECS,
};
pub use pairing_auth::{export_connection_keying_material, sign_challenge, verify_challenge};
pub use nearby::{
    allows_unpaired_control, should_answer_identity, should_publish_mdns,
    should_run_background_presence, unpaired_message_allowed, Discoverability,
};
pub use progress::duration_ms;
pub use receive::{
    download_to_store, download_to_store_with_limit, fetch_metadata, DownloadToStoreResult,
};
pub use relay::{
    build_relay_mode, get_relay_status, get_relay_status_with_proxy, is_public_relay_url,
    relay_fallback_policy, resolve_relay_mode_with_fallback,
    resolve_relay_mode_with_fallback_and_proxy, verify_relays, verify_relays_with_proxy,
    RelayConfigArg, RelayFallbackPolicy, RelayStatusResponse, VerifyRelaysResponse,
};
pub use discovery::{
    build_discovery_mode, parse_dns_origin, parse_pkarr_relay_url, DiscoveryConfigArg,
    VerifyDiscoveryResponse,
};
#[cfg(not(target_arch = "wasm32"))]
pub use discovery::{verify_discovery, verify_discovery_with_proxy};
pub use proxy::{
    build_proxy_mode, format_proxy_mode_redacted, parse_proxy_url, redact_proxy_url, ProxyConfigArg,
};
#[cfg(not(target_arch = "wasm32"))]
pub use proxy::{
    apply_proxy_to_builder, detect_system_proxy, diagnose_network, NetworkDiagnosticsResponse,
    SystemProxyInfo,
};
pub use tls_config::{uses_custom_infra, with_system_ca_if_custom};
pub use control::{read_message, write_message};
pub use send::{run_share_on_endpoint, run_share_session, MetadataProtocol, ShareSessionOutcome, METADATA_ALPN};
pub use types::*;

/// Reserved `iroh-blobs` collection entry name storing empty directory relative paths.
pub const EMPTY_DIRS_MANIFEST_NAME: &str = ".dashbeam-empty-dirs.json";

#[cfg(target_arch = "wasm32")]
pub use types::set_wasm_secret_key;
