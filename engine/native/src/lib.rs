pub mod chat;
pub mod device_identity;
pub mod export;
pub mod history;
pub mod identity_store;
pub mod import;
pub mod lan_discovery;
pub mod nearby;
pub mod node;
pub mod paired_connections;
mod pairing_host;
pub mod pairing_util;
mod rate_limit;
pub mod receive;
pub mod runtime;
pub mod secret_store;
pub mod send;
pub mod staged_stores;
pub mod storage;
pub mod types;

pub use protocol::{
    apply_options, build_discovery_mode, build_proxy_mode, detect_system_proxy, diagnose_network,
    fetch_metadata, format_proxy_mode_redacted, get_or_create_secret, parse_proxy_url,
    redact_proxy_url, verify_discovery, verify_discovery_with_proxy, AddrInfoOptions, AppHandle,
    ChatAttachmentKind, ChatInviteAttachment, DiscoveryConfigArg, DiscoveryModeOption,
    EventEmitter, FileMetadata, FilePreviewItem, NetworkDiagnosticsResponse, ProxyConfigArg,
    ProxyModeOption, ReceiveOptions, RelayModeOption, SendOptions, SystemProxyInfo,
    VerifyDiscoveryResponse,
};
pub use chat::{
    ChatAttachment, ChatConversationSummary, ChatDeliveryStatus, ChatDirection, ChatMessageKind,
    ChatMessageRecord, ChatStore, MAX_MESSAGES_PER_PEER,
};
pub use device_identity::{
    load_or_create_identity, DeviceIdentity, DeviceInfo, PairedDeviceInfo, PairedDeviceStore,
};
pub use history::{
    is_reclaimable_partial, partial_store_hash, reclaim_partial, TransferDirection,
    TransferHistoryStore, TransferPathType, TransferPeer, TransferRecord, TransferStatus,
};
pub use staged_stores::StagedStores;
pub use nearby::{NearbyDevice, NearbyRegistry, ObserveOutcome};
pub use node::NodeService;
pub use receive::download;
pub use send::{start_share, start_share_items};
pub use types::{ReceiveResult, SendResult};
