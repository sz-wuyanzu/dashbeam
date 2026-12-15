use crate::discovery::{build_discovery_mode, DiscoveryConfigArg};
use crate::relay::{
    get_relay_status_with_proxy, RelayConfigArg, RelayStatusResponse,
};
use crate::types::{DiscoveryModeOption, ProxyModeOption};
use serde::{Deserialize, Serialize};

#[cfg(not(target_arch = "wasm32"))]
use crate::time_compat::{timeout, Duration, Instant};
#[cfg(not(target_arch = "wasm32"))]
use iroh::endpoint::Builder;

const MAX_PROXY_URL_LENGTH: usize = 2048;

#[derive(Debug, Clone, Deserialize, Serialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProxyConfigArg {
    #[serde(default = "default_proxy_mode")]
    pub mode: String,
    #[serde(default)]
    pub url: Option<String>,
}

fn default_proxy_mode() -> String {
    "system".to_string()
}

/// Validates and normalizes an HTTP(S) proxy URL for iroh's relay transport.
///
/// `iroh` only supports HTTP `CONNECT` tunneling over `http://` and `https://`
/// proxies, so `socks5://` / `socks4://` URLs are rejected with an actionable message.
pub fn parse_proxy_url(raw: &str) -> Result<url::Url, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Proxy URL must not be empty".to_string());
    }
    if trimmed.len() > MAX_PROXY_URL_LENGTH {
        return Err("Proxy URL is too long".to_string());
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() || c.is_whitespace())
    {
        return Err("Proxy URL must not contain whitespace or control characters".to_string());
    }

    let parsed = url::Url::parse(trimmed).map_err(|_| "Invalid proxy URL".to_string())?;
    let host = parsed
        .host_str()
        .ok_or_else(|| "Proxy URL must include a host".to_string())?;
    if host.is_empty() {
        return Err("Proxy URL must include a host".to_string());
    }

    match parsed.scheme().to_ascii_lowercase().as_str() {
        "http" | "https" => Ok(parsed),
        "socks" | "socks4" | "socks4a" | "socks5" | "socks5h" => Err(
            "SOCKS proxies are not supported directly by iroh; enter an HTTP proxy URL (e.g. http://127.0.0.1:7890) or enable TUN mode".to_string(),
        ),
        _ => Err("Proxy URL must use http:// or https://".to_string()),
    }
}

/// Strip any embedded `username:password@` credentials from a proxy URL before
/// logging, returning diagnostics, or exporting a debug bundle.
pub fn redact_proxy_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Ok(mut parsed) = url::Url::parse(trimmed) {
        if parsed.has_authority() {
            if !parsed.username().is_empty() || parsed.password().is_some() {
                let _ = parsed.set_username("redacted");
                let _ = parsed.set_password(None);
                return parsed.to_string();
            }
            return trimmed.to_string();
        }
    }
    // Fallback for malformed URLs that still embed credentials like `user:pass@host:7890`.
    if let Some((prefix, rest)) = trimmed.split_once("://") {
        let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, tail) = rest.split_at(authority_end);
        if let Some((_, host)) = authority.rsplit_once('@') {
            return format!("{prefix}://redacted@{host}{tail}");
        }
    } else if let Some((_, host)) = trimmed.rsplit_once('@') {
        return format!("redacted@{host}");
    }
    trimmed.to_string()
}

pub fn format_proxy_mode_redacted(mode: &ProxyModeOption) -> String {
    match mode {
        ProxyModeOption::System => "System".to_string(),
        ProxyModeOption::Direct => "Direct".to_string(),
        ProxyModeOption::Custom(url) => format!("Custom({})", redact_proxy_url(url.as_str())),
    }
}

pub fn build_proxy_mode(arg: Option<ProxyConfigArg>) -> Result<ProxyModeOption, String> {
    match arg {
        None => Ok(ProxyModeOption::System),
        Some(arg) => match arg.mode.trim().to_ascii_lowercase().as_str() {
            "" | "system" => Ok(ProxyModeOption::System),
            "direct" => Ok(ProxyModeOption::Direct),
            "custom" => {
                let raw = arg
                    .url
                    .as_deref()
                    .ok_or_else(|| "A proxy URL is required for custom proxy mode".to_string())?;
                Ok(ProxyModeOption::Custom(parse_proxy_url(raw)?))
            }
            other => Err(format!("Invalid proxy mode: {other}")),
        },
    }
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemProxyInfo {
    pub http_proxy_url: Option<String>,
    pub socks_only_proxy: Option<String>,
    pub source: Option<String>,
}

#[cfg(not(target_arch = "wasm32"))]
fn parse_proxy_env_value(raw: &str) -> Option<(Option<url::Url>, Option<String>)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    };
    let parsed = url::Url::parse(&with_scheme).ok()?;
    let _ = parsed.host_str()?;
    match parsed.scheme().to_ascii_lowercase().as_str() {
        "http" | "https" => Some((Some(parsed), None)),
        "socks" | "socks4" | "socks4a" | "socks5" | "socks5h" => {
            Some((None, Some(parsed.to_string())))
        }
        _ => None,
    }
}

#[cfg(target_os = "macos")]
fn parse_scutil_proxy_output(output: &str) -> SystemProxyInfo {
    let mut http_enable = false;
    let mut http_host: Option<String> = None;
    let mut http_port: Option<u16> = None;
    let mut https_enable = false;
    let mut https_host: Option<String> = None;
    let mut https_port: Option<u16> = None;
    let mut socks_enable = false;
    let mut socks_host: Option<String> = None;
    let mut socks_port: Option<u16> = None;

    for line in output.lines() {
        let trimmed = line.trim();
        let Some((key, val)) = trimmed.split_once(" : ") else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();
        match key {
            "HTTPEnable" => http_enable = val == "1",
            "HTTPProxy" if !val.is_empty() => http_host = Some(val.to_string()),
            "HTTPPort" => http_port = val.parse::<u16>().ok(),
            "HTTPSEnable" => https_enable = val == "1",
            "HTTPSProxy" if !val.is_empty() => https_host = Some(val.to_string()),
            "HTTPSPort" => https_port = val.parse::<u16>().ok(),
            "SOCKSEnable" => socks_enable = val == "1",
            "SOCKSProxy" if !val.is_empty() => socks_host = Some(val.to_string()),
            "SOCKSPort" => socks_port = val.parse::<u16>().ok(),
            _ => {}
        }
    }

    // macOS "Web Proxy (HTTP)" and "Secure Web Proxy (HTTPS)" both expose plain
    // HTTP CONNECT listeners in Clash/Surge/V2Ray setups.
    if https_enable {
        if let (Some(host), Some(port)) = (https_host.as_deref(), https_port) {
            return SystemProxyInfo {
                http_proxy_url: Some(format!("http://{host}:{port}")),
                socks_only_proxy: None,
                source: Some("macos-system".to_string()),
            };
        }
    }
    if http_enable {
        if let (Some(host), Some(port)) = (http_host.as_deref(), http_port) {
            return SystemProxyInfo {
                http_proxy_url: Some(format!("http://{host}:{port}")),
                socks_only_proxy: None,
                source: Some("macos-system".to_string()),
            };
        }
    }
    if socks_enable {
        if let (Some(host), Some(port)) = (socks_host.as_deref(), socks_port) {
            return SystemProxyInfo {
                http_proxy_url: None,
                socks_only_proxy: Some(format!("socks5://{host}:{port}")),
                source: Some("macos-system".to_string()),
            };
        }
    }

    SystemProxyInfo::default()
}

#[cfg(any(target_os = "windows", test))]
#[allow(dead_code)]
fn parse_windows_proxy_server(raw: &str) -> SystemProxyInfo {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return SystemProxyInfo::default();
    }

    if !trimmed.contains('=') {
        let candidate = if trimmed.contains("://") {
            trimmed.to_string()
        } else {
            format!("http://{trimmed}")
        };
        if let Ok(parsed) = url::Url::parse(&candidate) {
            if parsed.host_str().is_some() {
                match parsed.scheme().to_ascii_lowercase().as_str() {
                    "http" | "https" => {
                        return SystemProxyInfo {
                            http_proxy_url: Some(parsed.to_string()),
                            socks_only_proxy: None,
                            source: Some("windows-system".to_string()),
                        };
                    }
                    "socks" | "socks4" | "socks5" => {
                        return SystemProxyInfo {
                            http_proxy_url: None,
                            socks_only_proxy: Some(parsed.to_string()),
                            source: Some("windows-system".to_string()),
                        };
                    }
                    _ => {}
                }
            }
        }
        return SystemProxyInfo::default();
    }

    let mut http_entry: Option<String> = None;
    let mut https_entry: Option<String> = None;
    let mut socks_entry: Option<String> = None;

    for part in trimmed.split(';') {
        let Some((scheme, addr)) = part.trim().split_once('=') else {
            continue;
        };
        let addr = addr.trim();
        if addr.is_empty() {
            continue;
        }
        match scheme.trim().to_ascii_lowercase().as_str() {
            "https" => https_entry = Some(format!("http://{addr}")),
            "http" => http_entry = Some(format!("http://{addr}")),
            "socks" | "socks5" => socks_entry = Some(format!("socks5://{addr}")),
            _ => {}
        }
    }

    if let Some(url) = https_entry.or(http_entry) {
        return SystemProxyInfo {
            http_proxy_url: Some(url),
            socks_only_proxy: None,
            source: Some("windows-system".to_string()),
        };
    }
    if let Some(socks) = socks_entry {
        return SystemProxyInfo {
            http_proxy_url: None,
            socks_only_proxy: Some(socks),
            source: Some("windows-system".to_string()),
        };
    }
    SystemProxyInfo::default()
}

#[cfg(target_os = "windows")]
fn detect_os_proxy() -> SystemProxyInfo {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let Ok(settings) =
        hkcu.open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings")
    else {
        return SystemProxyInfo::default();
    };
    let enabled: u32 = settings.get_value("ProxyEnable").unwrap_or(0);
    if enabled == 0 {
        return SystemProxyInfo::default();
    }
    let server: String = settings.get_value("ProxyServer").unwrap_or_default();
    parse_windows_proxy_server(&server)
}

#[cfg(target_os = "macos")]
fn detect_os_proxy() -> SystemProxyInfo {
    let Ok(output) = std::process::Command::new("scutil").arg("--proxy").output() else {
        return SystemProxyInfo::default();
    };
    if !output.status.success() {
        return SystemProxyInfo::default();
    }
    let text = String::from_utf8_lossy(&output.stdout);
    parse_scutil_proxy_output(&text)
}

#[cfg(all(
    not(target_arch = "wasm32"),
    not(target_os = "macos"),
    not(target_os = "windows")
))]
fn detect_os_proxy() -> SystemProxyInfo {
    SystemProxyInfo::default()
}

/// Detect active HTTP(S) or SOCKS-only proxy from environment variables and OS settings.
#[cfg(not(target_arch = "wasm32"))]
pub fn detect_system_proxy() -> SystemProxyInfo {
    let mut socks_fallback: Option<String> = None;
    for key in [
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
        "ALL_PROXY",
        "all_proxy",
    ] {
        if let Ok(val) = std::env::var(key) {
            if let Some((http_url, socks_url)) = parse_proxy_env_value(&val) {
                if let Some(url) = http_url {
                    return SystemProxyInfo {
                        http_proxy_url: Some(url.to_string()),
                        socks_only_proxy: None,
                        source: Some(format!("env:{key}")),
                    };
                }
                if socks_fallback.is_none() {
                    socks_fallback = socks_url;
                }
            }
        }
    }

    let os_info = detect_os_proxy();
    if os_info.http_proxy_url.is_some() {
        return os_info;
    }

    if let Some(socks) = os_info.socks_only_proxy.or(socks_fallback) {
        return SystemProxyInfo {
            http_proxy_url: None,
            socks_only_proxy: Some(socks),
            source: os_info.source.or_else(|| Some("env".to_string())),
        };
    }

    SystemProxyInfo::default()
}

#[cfg(not(target_arch = "wasm32"))]
pub fn apply_proxy_to_builder(builder: Builder, proxy_mode: &ProxyModeOption) -> Builder {
    match proxy_mode {
        ProxyModeOption::Direct => builder,
        ProxyModeOption::Custom(url) => builder.proxy_url(url.clone()),
        ProxyModeOption::System => {
            let detected = detect_system_proxy();
            if let Some(raw_url) = detected.http_proxy_url {
                if let Ok(url) = url::Url::parse(&raw_url) {
                    return builder.proxy_url(url);
                }
            }
            builder
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkDiagnosticsResponse {
    pub configured_proxy_mode: String,
    pub effective_proxy_url: Option<String>,
    pub proxy_source: Option<String>,
    pub socks_only_proxy: Option<String>,
    pub fake_ip_hosts: Vec<String>,
    pub relay_connected: bool,
    pub relay_kind: String,
    pub relay_url: Option<String>,
    pub relay_latency_ms: Option<u64>,
    pub warnings: Vec<String>,
}

/// Returns true for RFC 2544 benchmarking block `198.18.0.0/15`, widely used
/// by Clash / Mihomo / Surge TUN Fake-IP DNS modes.
pub fn is_fake_ip_v4(ip: std::net::Ipv4Addr) -> bool {
    let octets = ip.octets();
    octets[0] == 198 && (octets[1] == 18 || octets[1] == 19)
}

#[cfg(not(target_arch = "wasm32"))]
async fn host_resolves_to_fake_ip(host: &str) -> bool {
    let Ok(Ok(addrs)) = timeout(
        Duration::from_secs(2),
        tokio::net::lookup_host((host, 443)),
    )
    .await
    else {
        return false;
    };
    addrs.into_iter().any(|addr| match addr.ip() {
        std::net::IpAddr::V4(v4) => is_fake_ip_v4(v4),
        std::net::IpAddr::V6(_) => false,
    })
}

/// Diagnose proxy detection, Fake-IP TUN interference, and relay reachability.
#[cfg(not(target_arch = "wasm32"))]
pub async fn diagnose_network(
    relay: Option<RelayConfigArg>,
    discovery: Option<DiscoveryConfigArg>,
    proxy: Option<ProxyConfigArg>,
) -> Result<NetworkDiagnosticsResponse, String> {
    let configured_proxy_mode = proxy
        .as_ref()
        .map(|p| p.mode.trim().to_ascii_lowercase())
        .filter(|m| !m.is_empty())
        .unwrap_or_else(|| "system".to_string());

    let mut warnings = Vec::new();
    let proxy_mode = match build_proxy_mode(proxy.clone()) {
        Ok(mode) => mode,
        Err(err) => {
            warnings.push("custom_proxy_invalid".to_string());
            tracing::warn!("Invalid custom proxy during diagnostics: {err}");
            ProxyModeOption::Direct
        }
    };

    let system_info = detect_system_proxy();
    let (effective_proxy_url, proxy_source, socks_only_proxy) = match &proxy_mode {
        ProxyModeOption::System => (
            system_info
                .http_proxy_url
                .as_deref()
                .map(redact_proxy_url),
            system_info.source.clone(),
            system_info
                .socks_only_proxy
                .as_deref()
                .map(redact_proxy_url),
        ),
        ProxyModeOption::Direct => (None, Some("direct".to_string()), None),
        ProxyModeOption::Custom(url) => (
            Some(redact_proxy_url(url.as_str())),
            Some("custom".to_string()),
            None,
        ),
    };

    if matches!(proxy_mode, ProxyModeOption::System)
        && effective_proxy_url.is_none()
        && socks_only_proxy.is_some()
    {
        warnings.push("socks_proxy_unsupported".to_string());
    }

    let mut hosts_to_check: Vec<String> = Vec::new();
    if let Some(ref r) = relay {
        if r.mode == "custom" {
            for raw in &r.urls {
                if let Ok(parsed) = url::Url::parse(raw.trim()) {
                    if let Some(host) = parsed.host_str() {
                        if !hosts_to_check.iter().any(|h| h == host) {
                            hosts_to_check.push(host.to_string());
                        }
                    }
                }
            }
        }
    }
    if hosts_to_check.is_empty() {
        hosts_to_check.push("use1-1.relay.n0.iroh.link".to_string());
        hosts_to_check.push("dns.iroh.link".to_string());
    }
    if let Ok(DiscoveryModeOption::Custom {
        pkarr_relay_url, ..
    }) = build_discovery_mode(discovery)
    {
        if let Some(host) = pkarr_relay_url.host_str() {
            if !hosts_to_check.iter().any(|h| h == host) {
                hosts_to_check.push(host.to_string());
            }
        }
    }

    let mut fake_ip_hosts = Vec::new();
    for host in hosts_to_check {
        if host_resolves_to_fake_ip(&host).await {
            fake_ip_hosts.push(host);
        }
    }
    if !fake_ip_hosts.is_empty() {
        warnings.push("fake_ip_detected".to_string());
    }

    let started = Instant::now();
    let relay_status: RelayStatusResponse =
        get_relay_status_with_proxy(relay, proxy_mode).await?;
    let relay_latency_ms = if relay_status.connected {
        Some(started.elapsed().as_millis() as u64)
    } else {
        None
    };

    if !relay_status.connected && relay_status.kind != "disabled" {
        warnings.push("relay_unreachable".to_string());
    }

    Ok(NetworkDiagnosticsResponse {
        configured_proxy_mode,
        effective_proxy_url,
        proxy_source,
        socks_only_proxy,
        fake_ip_hosts,
        relay_connected: relay_status.connected,
        relay_kind: relay_status.kind,
        relay_url: relay_status.url,
        relay_latency_ms,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_proxy_url_accepts_http_and_https_and_rejects_socks() {
        let http = parse_proxy_url("http://127.0.0.1:7890").expect("http proxy should parse");
        assert_eq!(http.scheme(), "http");

        let https = parse_proxy_url("https://proxy.example.com:8443").expect("https proxy");
        assert_eq!(https.scheme(), "https");

        let socks_err = parse_proxy_url("socks5://127.0.0.1:1080").expect_err("socks rejected");
        assert!(socks_err.contains("SOCKS"));
    }

    #[test]
    fn build_proxy_mode_handles_modes() {
        assert_eq!(build_proxy_mode(None).unwrap(), ProxyModeOption::System);
        assert_eq!(
            build_proxy_mode(Some(ProxyConfigArg {
                mode: "direct".to_string(),
                url: None,
            }))
            .unwrap(),
            ProxyModeOption::Direct
        );
        let custom = build_proxy_mode(Some(ProxyConfigArg {
            mode: "custom".to_string(),
            url: Some("http://127.0.0.1:7890".to_string()),
        }))
        .unwrap();
        assert!(matches!(custom, ProxyModeOption::Custom(_)));
    }

    #[test]
    fn parses_windows_proxy_server_formats() {
        let plain = parse_windows_proxy_server("127.0.0.1:7890");
        assert_eq!(plain.http_proxy_url.as_deref(), Some("http://127.0.0.1:7890/"));

        let keyed = parse_windows_proxy_server(
            "http=127.0.0.1:7890;https=127.0.0.1:7890;socks=127.0.0.1:7891",
        );
        assert_eq!(keyed.http_proxy_url.as_deref(), Some("http://127.0.0.1:7890"));

        let socks_only = parse_windows_proxy_server("socks=127.0.0.1:1080");
        assert!(socks_only.http_proxy_url.is_none());
        assert_eq!(
            socks_only.socks_only_proxy.as_deref(),
            Some("socks5://127.0.0.1:1080")
        );
    }

    #[test]
    fn detects_fake_ip_v4_range() {
        assert!(is_fake_ip_v4("198.18.0.1".parse().unwrap()));
        assert!(is_fake_ip_v4("198.19.255.254".parse().unwrap()));
        assert!(!is_fake_ip_v4("198.20.0.1".parse().unwrap()));
        assert!(!is_fake_ip_v4("1.1.1.1".parse().unwrap()));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn parses_macos_scutil_proxy_output() {
        let sample = r#"
<dictionary> {
  HTTPEnable : 1
  HTTPPort : 7890
  HTTPProxy : 127.0.0.1
  HTTPSEnable : 1
  HTTPSPort : 7890
  HTTPSProxy : 127.0.0.1
  SOCKSEnable : 1
  SOCKSPort : 7891
  SOCKSProxy : 127.0.0.1
}
"#;
        let info = parse_scutil_proxy_output(sample);
        assert_eq!(info.http_proxy_url.as_deref(), Some("http://127.0.0.1:7890"));
        assert!(info.socks_only_proxy.is_none());

        let socks_only = r#"
<dictionary> {
  HTTPEnable : 0
  HTTPSEnable : 0
  SOCKSEnable : 1
  SOCKSPort : 1080
  SOCKSProxy : 127.0.0.1
}
"#;
        let info2 = parse_scutil_proxy_output(socks_only);
        assert!(info2.http_proxy_url.is_none());
        assert_eq!(
            info2.socks_only_proxy.as_deref(),
            Some("socks5://127.0.0.1:1080")
        );
    }

    #[test]
    fn redacts_proxy_credentials_without_altering_plain_urls() {
        assert_eq!(
            redact_proxy_url("http://alice:supersecret@proxy.example.com:7890"),
            "http://redacted@proxy.example.com:7890/"
        );
        assert_eq!(
            redact_proxy_url("http://alice@proxy.example.com:7890"),
            "http://redacted@proxy.example.com:7890/"
        );
        assert_eq!(
            redact_proxy_url("http://:supersecret@proxy.example.com:7890"),
            "http://redacted@proxy.example.com:7890/"
        );
        assert_eq!(
            redact_proxy_url("socks5://user:pass@127.0.0.1:1080"),
            "socks5://redacted@127.0.0.1:1080"
        );
        assert_eq!(
            redact_proxy_url("http://127.0.0.1:7890"),
            "http://127.0.0.1:7890"
        );
        assert_eq!(
            redact_proxy_url("user:pass@not a url/path"),
            "redacted@not a url/path"
        );
        let custom = ProxyModeOption::Custom(
            url::Url::parse("http://alice:supersecret@127.0.0.1:7890").unwrap(),
        );
        let formatted = format_proxy_mode_redacted(&custom);
        assert!(!formatted.contains("supersecret"));
        assert!(!formatted.contains("alice"));
        assert!(formatted.contains("redacted@127.0.0.1:7890"));
    }
}
