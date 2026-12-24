//! Tauri commands exposing local `hosts` management to the desktop frontend.

use super::store::{self, Error, Locations, Snapshot};
use super::system::{self, VerifyResult};
use super::{Entry, ValidationError};

/// Structured error returned to the frontend so it can localize validation
/// errors and treat cancelled elevation prompts gracefully.
#[derive(Debug, Clone, serde::Serialize)]
pub struct HostsCommandError {
    pub code: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

impl From<Error> for HostsCommandError {
    fn from(err: Error) -> Self {
        let message = err.to_string();
        match err {
            Error::Cancelled => Self {
                code: "cancelled",
                message,
                value: None,
            },
            Error::NeedsElevation => Self {
                code: "needs_elevation",
                message,
                value: None,
            },
            Error::Unsupported(_) => Self {
                code: "unsupported",
                message,
                value: None,
            },
            Error::Validation(v) => match v {
                ValidationError::InvalidAddress(val) => Self {
                    code: "invalid_address",
                    message,
                    value: Some(val),
                },
                ValidationError::ReservedHostname(val) => Self {
                    code: "reserved_hostname",
                    message,
                    value: Some(val),
                },
                ValidationError::InvalidHostname(val) => Self {
                    code: "invalid_hostname",
                    message,
                    value: Some(val),
                },
                ValidationError::DuplicateInList(val) => Self {
                    code: "duplicate_in_list",
                    message,
                    value: Some(val),
                },
                ValidationError::DefinedOutsideBlock(val) => Self {
                    code: "defined_outside_block",
                    message,
                    value: Some(val),
                },
            },
            Error::Message(_) => Self {
                code: "error",
                message,
                value: None,
            },
        }
    }
}

fn resolve_locations(app_handle: &tauri::AppHandle) -> Result<Locations, HostsCommandError> {
    let data_dir = crate::app_paths::data_dir(app_handle).map_err(|e| HostsCommandError {
        code: "error",
        message: format!("Could not resolve app data directory: {e}"),
        value: None,
    })?;
    Ok(Locations {
        data_dir,
        hosts_file: system::default_hosts_path(),
    })
}

fn require_supported() -> Result<(), HostsCommandError> {
    if system::is_supported() {
        Ok(())
    } else {
        Err(Error::Unsupported(
            "Hosts management is currently supported on macOS and Windows only.".to_string(),
        )
        .into())
    }
}

#[tauri::command]
pub async fn hosts_load(app_handle: tauri::AppHandle) -> Result<Snapshot, HostsCommandError> {
    let loc = resolve_locations(&app_handle)?;
    tokio::task::spawn_blocking(move || store::load(&loc))
        .await
        .map_err(|e| HostsCommandError {
            code: "error",
            message: format!("Task join error: {e}"),
            value: None,
        })?
        .map_err(Into::into)
}

#[tauri::command]
pub async fn hosts_save(
    app_handle: tauri::AppHandle,
    entries: Vec<Entry>,
) -> Result<Snapshot, HostsCommandError> {
    require_supported()?;
    let loc = resolve_locations(&app_handle)?;
    let data_dir = loc.data_dir.clone();
    tokio::task::spawn_blocking(move || {
        store::save_with(&loc, &entries, |path, text| {
            system::write_and_flush(&data_dir, path, text)
        })
    })
    .await
    .map_err(|e| HostsCommandError {
        code: "error",
        message: format!("Task join error: {e}"),
        value: None,
    })?
    .map_err(Into::into)
}

#[tauri::command]
pub async fn hosts_import(app_handle: tauri::AppHandle) -> Result<Snapshot, HostsCommandError> {
    require_supported()?;
    let loc = resolve_locations(&app_handle)?;
    let data_dir = loc.data_dir.clone();
    tokio::task::spawn_blocking(move || {
        store::import_with(&loc, |path, text| {
            system::write_and_flush(&data_dir, path, text)
        })
    })
    .await
    .map_err(|e| HostsCommandError {
        code: "error",
        message: format!("Task join error: {e}"),
        value: None,
    })?
    .map_err(Into::into)
}

#[tauri::command]
pub async fn hosts_restore(
    app_handle: tauri::AppHandle,
    backup: String,
) -> Result<Snapshot, HostsCommandError> {
    require_supported()?;
    let loc = resolve_locations(&app_handle)?;
    let data_dir = loc.data_dir.clone();
    tokio::task::spawn_blocking(move || {
        store::restore_with(&loc, &backup, |path, text| {
            system::write_and_flush(&data_dir, path, text)
        })
    })
    .await
    .map_err(|e| HostsCommandError {
        code: "error",
        message: format!("Task join error: {e}"),
        value: None,
    })?
    .map_err(Into::into)
}

#[tauri::command]
pub async fn hosts_accept_file(
    app_handle: tauri::AppHandle,
) -> Result<Snapshot, HostsCommandError> {
    let loc = resolve_locations(&app_handle)?;
    tokio::task::spawn_blocking(move || store::accept_file(&loc))
        .await
        .map_err(|e| HostsCommandError {
            code: "error",
            message: format!("Task join error: {e}"),
            value: None,
        })?
        .map_err(Into::into)
}

#[tauri::command]
pub async fn hosts_flush_dns() -> Result<(), HostsCommandError> {
    require_supported()?;
    tokio::task::spawn_blocking(system::flush_dns)
        .await
        .map_err(|e| HostsCommandError {
            code: "error",
            message: format!("Task join error: {e}"),
            value: None,
        })?
        .map_err(Into::into)
}

#[tauri::command]
pub async fn hosts_verify(entries: Vec<Entry>) -> Result<Vec<VerifyResult>, HostsCommandError> {
    Ok(system::verify_entries(entries).await)
}

#[tauri::command]
pub async fn hosts_open_location() -> Result<(), HostsCommandError> {
    let path = system::default_hosts_path();
    tauri_plugin_opener::reveal_item_in_dir(&path).map_err(|e| HostsCommandError {
        code: "error",
        message: format!("Failed to reveal hosts file: {e}"),
        value: None,
    })
}

const MAX_REMOTE_HOSTS_BYTES: usize = 1024 * 1024;
const REMOTE_HOSTS_TIMEOUT_SECS: u64 = 15;

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteHostsResponse {
    pub url: String,
    pub content: String,
    pub bytes: usize,
    pub fetched_at: u64,
}

fn is_blocked_ipv4(ip: std::net::Ipv4Addr) -> bool {
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_multicast()
}

fn is_blocked_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => is_blocked_ipv4(v4),
        std::net::IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_blocked_ipv4(v4);
            }
            let seg0 = v6.segments()[0];
            let is_link_local = (seg0 & 0xffc0) == 0xfe80;
            let is_unique_local = (seg0 & 0xfe00) == 0xfc00;
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || is_link_local
                || is_unique_local
        }
    }
}

fn validate_remote_hosts_url(raw: &str) -> Result<reqwest::Url, HostsCommandError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(HostsCommandError {
            code: "error",
            message: "Remote hosts URL must not be empty.".to_string(),
            value: None,
        });
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(HostsCommandError {
            code: "error",
            message: "Remote hosts URL contains invalid whitespace or control characters."
                .to_string(),
            value: None,
        });
    }

    let url = reqwest::Url::parse(trimmed).map_err(|e| HostsCommandError {
        code: "error",
        message: format!("Invalid remote hosts URL: {e}"),
        value: None,
    })?;

    if url.scheme() != "https" {
        return Err(HostsCommandError {
            code: "error",
            message: "Only https:// URLs are allowed for remote hosts subscriptions.".to_string(),
            value: Some(url.scheme().to_string()),
        });
    }

    if !url.username().is_empty() || url.password().is_some() {
        return Err(HostsCommandError {
            code: "error",
            message: "Remote hosts URLs must not include embedded credentials.".to_string(),
            value: None,
        });
    }

    let host_raw = url.host_str().ok_or_else(|| HostsCommandError {
        code: "error",
        message: "Remote hosts URL must include a hostname.".to_string(),
        value: None,
    })?;
    let host_norm = host_raw
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase();

    if host_norm.is_empty() || host_norm == "localhost" || host_norm.ends_with(".localhost") {
        return Err(HostsCommandError {
            code: "error",
            message: "Localhost URLs are not allowed for remote hosts subscriptions.".to_string(),
            value: Some(host_norm),
        });
    }

    if let Ok(ip) = host_norm.parse::<std::net::IpAddr>() {
        if is_blocked_ip(ip) {
            return Err(HostsCommandError {
                code: "error",
                message: "Private, loopback, and link-local IP addresses are not allowed."
                    .to_string(),
                value: Some(host_norm),
            });
        }
    }

    Ok(url)
}

#[tauri::command]
pub async fn hosts_fetch_remote(url: String) -> Result<RemoteHostsResponse, HostsCommandError> {
    let parsed = validate_remote_hosts_url(&url)?;
    let host = parsed
        .host_str()
        .ok_or_else(|| HostsCommandError {
            code: "error",
            message: "Remote hosts URL must include a hostname.".to_string(),
            value: None,
        })?
        .to_string();
    let host_for_lookup = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string();
    let port = parsed.port_or_known_default().unwrap_or(443);

    // Resolve and validate targets up front, then pin reqwest to those
    // validated socket addresses to prevent DNS rebinding / SSRF to private nets.
    let addrs: Vec<std::net::SocketAddr> =
        if let Ok(ip) = host_for_lookup.parse::<std::net::IpAddr>() {
            vec![std::net::SocketAddr::new(ip, port)]
        } else {
            tokio::net::lookup_host((host_for_lookup.as_str(), port))
                .await
                .map_err(|e| HostsCommandError {
                    code: "error",
                    message: format!("Failed to resolve remote hosts domain: {e}"),
                    value: Some(host.clone()),
                })?
                .collect()
        };

    if addrs.is_empty() {
        return Err(HostsCommandError {
            code: "error",
            message: "Remote hosts domain did not resolve to any address.".to_string(),
            value: Some(host.clone()),
        });
    }
    if addrs.iter().any(|addr| is_blocked_ip(addr.ip())) {
        return Err(HostsCommandError {
            code: "error",
            message: "Remote hosts domain resolved to a blocked private or local IP address."
                .to_string(),
            value: Some(host.clone()),
        });
    }

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(REMOTE_HOSTS_TIMEOUT_SECS))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("DashBeam-Hosts/1.0")
        .resolve_to_addrs(&host_for_lookup, &addrs)
        .build()
        .map_err(|e| HostsCommandError {
            code: "error",
            message: format!("Failed to create HTTP client: {e}"),
            value: None,
        })?;

    let mut response = client
        .get(parsed.clone())
        .send()
        .await
        .map_err(|e| HostsCommandError {
            code: "error",
            message: format!("Failed to fetch remote hosts: {e}"),
            value: None,
        })?;

    if !response.status().is_success() {
        return Err(HostsCommandError {
            code: "error",
            message: format!("Remote server returned HTTP {}", response.status()),
            value: Some(response.status().as_u16().to_string()),
        });
    }

    if let Some(len) = response.content_length() {
        if len > MAX_REMOTE_HOSTS_BYTES as u64 {
            return Err(HostsCommandError {
                code: "error",
                message: format!(
                    "Remote hosts file exceeds maximum allowed size of {} bytes.",
                    MAX_REMOTE_HOSTS_BYTES
                ),
                value: None,
            });
        }
    }

    let mut buf: Vec<u8> = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| HostsCommandError {
        code: "error",
        message: format!("Failed to read remote hosts response: {e}"),
        value: None,
    })? {
        if buf.len().saturating_add(chunk.len()) > MAX_REMOTE_HOSTS_BYTES {
            return Err(HostsCommandError {
                code: "error",
                message: format!(
                    "Remote hosts file exceeds maximum allowed size of {} bytes.",
                    MAX_REMOTE_HOSTS_BYTES
                ),
                value: None,
            });
        }
        buf.extend_from_slice(&chunk);
    }

    let bytes = buf.len();
    let content = String::from_utf8(buf).map_err(|_| HostsCommandError {
        code: "error",
        message: "Remote hosts file is not valid UTF-8 text.".to_string(),
        value: None,
    })?;

    let fetched_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();

    Ok(RemoteHostsResponse {
        url: parsed.to_string(),
        content,
        bytes,
        fetched_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn command_error_codes_match_shared_parity_fixture() {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Fixture {
            command_error_codes: Vec<String>,
        }

        let fixture: Fixture = serde_json::from_str(include_str!(
            "../../../frontend/src/lib/hosts-parity-vectors.json"
        ))
        .expect("parse shared parity fixture");

        let cases: Vec<(Error, Option<&str>)> = vec![
            (Error::Cancelled, None),
            (Error::NeedsElevation, None),
            (Error::Unsupported("linux".into()), None),
            (
                Error::Validation(ValidationError::InvalidAddress("999.1.1.1".into())),
                Some("999.1.1.1"),
            ),
            (
                Error::Validation(ValidationError::ReservedHostname("localhost".into())),
                Some("localhost"),
            ),
            (
                Error::Validation(ValidationError::InvalidHostname("bad host".into())),
                Some("bad host"),
            ),
            (
                Error::Validation(ValidationError::DuplicateInList("dup.example".into())),
                Some("dup.example"),
            ),
            (
                Error::Validation(ValidationError::DefinedOutsideBlock("ext.example".into())),
                Some("ext.example"),
            ),
            (Error::new("boom"), None),
        ];

        let mut emitted_codes = BTreeSet::new();
        for (err, expected_value) in cases {
            let cmd_err = HostsCommandError::from(err);
            assert!(
                !cmd_err.message.is_empty(),
                "error message must not be empty"
            );
            assert_eq!(cmd_err.value.as_deref(), expected_value);
            emitted_codes.insert(cmd_err.code.to_string());

            let json = serde_json::to_value(&cmd_err).unwrap();
            assert_eq!(json["code"], cmd_err.code);
            assert!(json["message"].is_string());
            if let Some(val) = expected_value {
                assert_eq!(json["value"], val);
            } else {
                assert!(
                    json.get("value").is_none(),
                    "None value must be omitted from wire JSON for code {}",
                    cmd_err.code
                );
            }
        }

        let fixture_codes: BTreeSet<String> = fixture.command_error_codes.into_iter().collect();
        assert_eq!(
            emitted_codes, fixture_codes,
            "Rust HostsCommandError codes and shared parity fixture must match 1-to-1"
        );
    }

    #[test]
    fn snapshot_and_verify_result_json_wire_contract_matches_frontend() {
        let tmp = tempfile::tempdir().unwrap();
        let loc = Locations {
            data_dir: tmp.path().join("data"),
            hosts_file: tmp.path().join("hosts"),
        };
        std::fs::write(
            &loc.hosts_file,
            "127.0.0.1 localhost\n10.0.0.1 legacy.example\n",
        )
        .unwrap();

        let snap = store::load(&loc).unwrap();
        let snap_json = serde_json::to_value(&snap).unwrap();
        let snap_obj = snap_json
            .as_object()
            .expect("Snapshot must serialize as JSON object");
        for required_key in [
            "entries",
            "pending_import",
            "outside_hosts",
            "external_modified",
            "backups",
            "hosts_path",
            "last_applied_at",
            "supported",
        ] {
            assert!(
                snap_obj.contains_key(required_key),
                "Snapshot wire contract missing key `{required_key}`"
            );
        }
        assert_eq!(snap_json["pending_import"][0]["host"], "legacy.example");
        assert_eq!(snap_json["outside_hosts"][0], "legacy.example");

        let verify = VerifyResult {
            host: "app.local.test".into(),
            expected_ip: "127.0.0.1".into(),
            resolved_ips: vec!["127.0.0.1".into()],
            matched: true,
            error: None,
        };
        let verify_json = serde_json::to_value(&verify).unwrap();
        let verify_obj = verify_json.as_object().unwrap();
        for required_key in ["host", "expected_ip", "resolved_ips", "matched", "error"] {
            assert!(
                verify_obj.contains_key(required_key),
                "VerifyResult wire contract missing key `{required_key}`"
            );
        }
    }

    #[test]
    fn async_spawn_blocking_pipeline_maps_success_and_validation_errors() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let tmp = tempfile::tempdir().unwrap();
            let loc = Locations {
                data_dir: tmp.path().join("data"),
                hosts_file: tmp.path().join("hosts"),
            };
            std::fs::write(&loc.hosts_file, "127.0.0.1 localhost\n").unwrap();

            // Mirror hosts_save's async spawn_blocking + HostsCommandError mapping.
            let bad_entries = vec![Entry {
                ip: "127.0.0.1".into(),
                host: "localhost".into(),
                note: String::new(),
                group: String::new(),
                enabled: true,
                imported: false,
            }];
            let loc_clone = loc.clone();
            let err = tokio::task::spawn_blocking(move || {
                store::save_with(&loc_clone, &bad_entries, |p, text| {
                    std::fs::write(p, text).map_err(|e| Error::new(e.to_string()))
                })
            })
            .await
            .unwrap()
            .map_err(HostsCommandError::from)
            .unwrap_err();
            assert_eq!(err.code, "reserved_hostname");
            assert_eq!(err.value.as_deref(), Some("localhost"));

            let ok_entries = vec![Entry {
                ip: "127.0.0.1".into(),
                host: "api.local.test".into(),
                note: "dev".into(),
                group: "local".into(),
                enabled: true,
                imported: false,
            }];
            let loc_clone2 = loc.clone();
            let snap = tokio::task::spawn_blocking(move || {
                store::save_with(&loc_clone2, &ok_entries, |p, text| {
                    std::fs::write(p, text).map_err(|e| Error::new(e.to_string()))
                })
            })
            .await
            .unwrap()
            .map_err(HostsCommandError::from)
            .unwrap();
            assert_eq!(snap.entries.len(), 1);
            assert_eq!(snap.entries[0].host, "api.local.test");
            assert!(snap.last_applied_at.is_some());
        });
    }

    #[test]
    fn remote_hosts_url_validation_accepts_https_and_blocks_ssrf_targets() {
        assert!(validate_remote_hosts_url("https://example.com/hosts").is_ok());
        assert!(validate_remote_hosts_url(
            "https://raw.githubusercontent.com/user/repo/main/hosts"
        )
        .is_ok());
        assert!(validate_remote_hosts_url("https://example.com:8443/list.txt?v=1").is_ok());

        let rejected = [
            "",
            "   ",
            "https://example.com/a b",
            "not-a-url",
            "http://example.com/hosts",
            "file:///etc/hosts",
            "data:text/plain,127.0.0.1%20a.b",
            "javascript:alert(1)",
            "https://user:pass@example.com/hosts",
            "https://user@example.com/hosts",
            "https://localhost/hosts",
            "https://sub.localhost/hosts",
            "https://LOCALHOST./hosts",
            "https://127.0.0.1/x",
            "https://127.255.255.1/x",
            "https://0.0.0.0/x",
            "https://[::1]/x",
            "https://[::]/x",
            "https://[fe80::1]/x",
            "https://[fc00::1]/x",
            "https://[fd12:3456::1]/x",
            "https://[::ffff:127.0.0.1]/x",
            "https://[::ffff:10.0.0.1]/x",
            "https://169.254.169.254/latest/meta-data/",
            "https://10.0.0.1/x",
            "https://172.16.0.1/x",
            "https://172.31.255.255/x",
            "https://192.168.1.1/x",
        ];

        for raw in rejected {
            assert!(
                validate_remote_hosts_url(raw).is_err(),
                "expected URL to be rejected: {raw}"
            );
        }

        // Public IP literals outside private/loopback/link-local ranges are allowed.
        assert!(validate_remote_hosts_url("https://172.32.0.1/hosts").is_ok());
        assert!(validate_remote_hosts_url("https://93.184.216.34/hosts").is_ok());

        // Wire contract serialization check (camelCase).
        let resp = RemoteHostsResponse {
            url: "https://example.com/hosts".into(),
            content: "127.0.0.1 app.local\n".into(),
            bytes: 20,
            fetched_at: 1_700_000_000,
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["fetchedAt"], 1_700_000_000);
        assert!(json.get("fetched_at").is_none());
    }
}
