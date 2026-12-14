use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[cfg(not(target_arch = "wasm32"))]
pub trait EventEmitter: Send + Sync {
    fn emit_event(&self, event_name: &str) -> Result<(), String>;
    fn emit_event_with_payload(&self, event_name: &str, payload: &str) -> Result<(), String>;
}

#[cfg(target_arch = "wasm32")]
pub trait EventEmitter {
    fn emit_event(&self, event_name: &str) -> Result<(), String>;
    fn emit_event_with_payload(&self, event_name: &str, payload: &str) -> Result<(), String>;
}

/// Optional callback surface for transfer progress (Tauri events or JS callbacks).
pub type AppHandle = Option<Arc<dyn EventEmitter>>;

#[derive(Debug, Default)]
pub struct SendOptions {
    pub relay_mode: RelayModeOption,
    pub discovery_mode: DiscoveryModeOption,
    pub proxy_mode: ProxyModeOption,
    pub ticket_type: AddrInfoOptions,
    pub magic_ipv4_addr: Option<std::net::SocketAddrV4>,
    pub magic_ipv6_addr: Option<std::net::SocketAddrV6>,
}

#[derive(Debug, Default)]
pub struct ReceiveOptions {
    pub output_dir: Option<std::path::PathBuf>,
    pub relay_mode: RelayModeOption,
    pub discovery_mode: DiscoveryModeOption,
    pub proxy_mode: ProxyModeOption,
    pub magic_ipv4_addr: Option<std::net::SocketAddrV4>,
    pub magic_ipv6_addr: Option<std::net::SocketAddrV6>,
}

/// HTTP(S) proxy mode for iroh endpoint connections.
/// `System` (default) inspects environment variables and OS proxy settings;
/// `Direct` disables proxy detection; `Custom` uses a user-configured HTTP(S) proxy.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ProxyModeOption {
    #[default]
    System,
    Direct,
    Custom(url::Url),
}

#[derive(Clone, Debug, Default)]
pub enum RelayModeOption {
    Disabled,
    #[default]
    Default,
    Custom {
        urls: Vec<iroh::RelayUrl>,
        auth_token: Option<String>,
    },
}

const DEFAULT_N0_RELAY_URLS: [&str; 4] = [
    "https://use1-1.relay.n0.iroh.link",
    "https://usw1-1.relay.n0.iroh.link",
    "https://euc1-1.relay.n0.iroh.link",
    "https://aps1-1.relay.n0.iroh.link",
];

/// Returns n0's public relay map without trailing root dots on hostnames.
///
/// `iroh::RelayMode::Default` hardcodes trailing dots (e.g. `aps1-1.relay.n0.iroh.link.`),
/// which local HTTP `CONNECT` proxies (Clash/Mihomo/V2Ray/Surge) commonly reject or time out on.
pub fn default_n0_relay_mode() -> iroh::endpoint::RelayMode {
    let urls = DEFAULT_N0_RELAY_URLS.into_iter().map(|raw| {
        raw.parse::<iroh::RelayUrl>()
            .expect("valid default n0 relay URL")
    });
    iroh::endpoint::RelayMode::Custom(iroh::RelayMap::from_iter(urls))
}

/// Strips a trailing DNS root dot from a relay URL host if present.
pub fn normalize_relay_url(relay_url: &iroh::RelayUrl) -> iroh::RelayUrl {
    let mut url: url::Url = relay_url.clone().into();
    if let Some(host) = url.host_str() {
        if let Some(stripped) = host.strip_suffix('.') {
            let owned = stripped.to_string();
            let _ = url.set_host(Some(&owned));
            return iroh::RelayUrl::from(url);
        }
    }
    relay_url.clone()
}

/// Normalizes any trailing-dot relay URLs inside an [`iroh::EndpointAddr`] so
/// HTTP `CONNECT` proxies do not hang dialing FQDN-dot hosts advertised by peers.
pub fn normalize_endpoint_addr_relays(mut addr: iroh::EndpointAddr) -> iroh::EndpointAddr {
    use iroh::TransportAddr;
    addr.addrs = addr
        .addrs
        .into_iter()
        .map(|ta| match ta {
            TransportAddr::Relay(url) => TransportAddr::Relay(normalize_relay_url(&url)),
            other => other,
        })
        .collect();
    addr
}

impl From<RelayModeOption> for iroh::endpoint::RelayMode {
    fn from(value: RelayModeOption) -> Self {
        match value {
            RelayModeOption::Disabled => iroh::endpoint::RelayMode::Disabled,
            RelayModeOption::Default => default_n0_relay_mode(),
            RelayModeOption::Custom { urls, auth_token } => {
                let normalized = urls.iter().map(normalize_relay_url);
                let map = iroh::RelayMap::from_iter(normalized);
                let map = match auth_token {
                    Some(token) if !token.is_empty() => map.with_auth_token(token),
                    _ => map,
                };
                iroh::endpoint::RelayMode::Custom(map)
            }
        }
    }
}

/// Discovery (pkarr) mode. `Default` keeps iroh's n0 discovery; `Custom` publishes
/// and resolves against a self-hosted pkarr relay over HTTPS. When `dns_origin`
/// is set, resolve also uses real DNS (`DnsAddressLookup`) under that origin.
#[derive(Clone, Debug, Default)]
pub enum DiscoveryModeOption {
    #[default]
    Default,
    Custom {
        pkarr_relay_url: url::Url,
        dns_origin: Option<String>,
    },
}

#[cfg(test)]
mod relay_mode_tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn custom_relay_mode_builds_relay_map() {
        let url = iroh::RelayUrl::from_str("https://relay.example.com").unwrap();
        let mode = RelayModeOption::Custom {
            urls: vec![url],
            auth_token: None,
        };
        let relay_mode: iroh::endpoint::RelayMode = mode.into();
        assert!(matches!(relay_mode, iroh::endpoint::RelayMode::Custom(_)));
    }

    #[test]
    fn custom_relay_mode_with_auth_token() {
        let url = iroh::RelayUrl::from_str("https://relay.example.com").unwrap();
        let mode = RelayModeOption::Custom {
            urls: vec![url],
            auth_token: Some("secret-token".to_string()),
        };
        let relay_mode: iroh::endpoint::RelayMode = mode.into();
        assert!(matches!(relay_mode, iroh::endpoint::RelayMode::Custom(_)));
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FilePreviewItem {
    pub file_name: String,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileMetadata {
    pub file_name: String,
    pub item_count: u32,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<FilePreviewItem>>,
}

#[derive(
    Copy,
    Clone,
    PartialEq,
    Eq,
    Default,
    Debug,
    derive_more::Display,
    derive_more::FromStr,
    serde::Serialize,
    serde::Deserialize,
)]
pub enum AddrInfoOptions {
    #[default]
    Id,
    RelayAndAddresses,
    Relay,
    Addresses,
}

pub fn apply_options(addr: &mut iroh::EndpointAddr, opts: AddrInfoOptions) {
    use iroh::TransportAddr;
    match opts {
        AddrInfoOptions::Id => {
            addr.addrs.clear();
        }
        AddrInfoOptions::RelayAndAddresses => {}
        AddrInfoOptions::Relay => {
            addr.addrs
                .retain(|transport_addr| matches!(transport_addr, TransportAddr::Relay(_)));
        }
        AddrInfoOptions::Addresses => {
            addr.addrs
                .retain(|transport_addr| matches!(transport_addr, TransportAddr::Ip(_)));
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
use anyhow::Context;
#[cfg(not(target_arch = "wasm32"))]
use std::str::FromStr;

#[cfg(target_arch = "wasm32")]
mod wasm_secret {
    use std::sync::{Mutex, OnceLock};

    static SECRET: OnceLock<Mutex<Option<iroh::SecretKey>>> = OnceLock::new();

    pub fn get_or_create() -> anyhow::Result<iroh::SecretKey> {
        let slot = SECRET.get_or_init(|| Mutex::new(None));
        let mut guard = slot.lock().expect("wasm secret mutex poisoned");
        if let Some(key) = guard.as_ref() {
            return Ok(key.clone());
        }
        let key = iroh::SecretKey::generate();
        *guard = Some(key.clone());
        Ok(key)
    }

    pub fn set(key: iroh::SecretKey) {
        let slot = SECRET.get_or_init(|| Mutex::new(None));
        *slot.lock().expect("wasm secret mutex poisoned") = Some(key);
    }
}

pub fn get_or_create_secret() -> anyhow::Result<iroh::SecretKey> {
    #[cfg(target_arch = "wasm32")]
    {
        return wasm_secret::get_or_create();
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        match std::env::var("IROH_SECRET") {
            Ok(secret) => iroh::SecretKey::from_str(&secret).context("invalid secret"),
            Err(_) => Ok(iroh::SecretKey::generate()),
        }
    }
}

/// Persist the node secret key for browser sessions (survives page reload when set from JS).
#[cfg(target_arch = "wasm32")]
pub fn set_wasm_secret_key(key: iroh::SecretKey) {
    wasm_secret::set(key);
}
