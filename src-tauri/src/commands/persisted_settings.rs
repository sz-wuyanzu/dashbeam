#[cfg(any(desktop, target_os = "android", target_os = "ios", test))]
use engine::{
    build_relay_mode, relay_fallback_policy, resolve_relay_mode_with_fallback_and_proxy,
    Discoverability, DiscoveryConfigArg, ProxyConfigArg, ProxyModeOption, RelayConfigArg,
    RelayFallbackPolicy, RelayModeOption,
};

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
use engine::build_proxy_mode;

/// Reads `discoverability` out of the raw `settings.json` the frontend's
/// `useAppSettingStore` writes (zustand `persist` envelope under
/// `app_settings`). `None` when missing or malformed — callers default.
#[cfg(any(desktop, target_os = "android", target_os = "ios", test))]
pub(super) fn parse_persisted_discoverability(raw: &str) -> Option<Discoverability> {
    let file: serde_json::Value = serde_json::from_str(raw).ok()?;
    let envelope: serde_json::Value =
        serde_json::from_str(file.get("app_settings")?.as_str()?).ok()?;
    serde_json::from_value(envelope.get("state")?.get("discoverability")?.clone()).ok()
}

/// iOS drops the raw multicast socket mDNS uses unless the app holds the
/// Apple-approved com.apple.developer.networking.multicast entitlement, so
/// Nearby stays off there whatever was persisted or requested. The frontend
/// hides it to match (`IS_NEARBY_CAPABLE`).
#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
pub(super) fn effective_discoverability(setting: Discoverability) -> Discoverability {
    if cfg!(target_os = "ios") {
        Discoverability::Off
    } else {
        setting
    }
}

/// Reads the persisted discoverability choice before `NodeService::start`, so
/// an `Off` install never registers mDNS even briefly (`DeviceNodeSync`
/// re-applies it once the webview loads).
///
/// A raw file read, not `StoreExt::store`: loading the store Rust-side would
/// register it without the frontend's `LazyStore` options, and the plugin
/// reuses whichever instance registered first.
#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
pub(super) fn load_persisted_discoverability(app_handle: &tauri::AppHandle) -> Discoverability {
    let Ok(data_dir) = crate::app_paths::data_dir(app_handle) else {
        return Discoverability::default();
    };
    let Ok(raw) = std::fs::read_to_string(data_dir.join("settings.json")) else {
        return Discoverability::default();
    };
    parse_persisted_discoverability(&raw).unwrap_or_default()
}

/// Reads `minimizeToTray` out of `settings.json` — same envelope and same
/// raw-read reasoning as `parse_persisted_discoverability`.
#[cfg(any(desktop, test))]
fn parse_persisted_minimize_to_tray(raw: &str) -> Option<bool> {
    let file: serde_json::Value = serde_json::from_str(raw).ok()?;
    let envelope: serde_json::Value =
        serde_json::from_str(file.get("app_settings")?.as_str()?).ok()?;
    envelope.get("state")?.get("minimizeToTray")?.as_bool()
}

/// The "keep running in the background" choice, read before the first window
/// close. Defaults to `true` — every existing install already closes to tray.
#[cfg(desktop)]
pub fn load_persisted_minimize_to_tray(app_handle: &tauri::AppHandle) -> bool {
    let Ok(data_dir) = crate::app_paths::data_dir(app_handle) else {
        return true;
    };
    let Ok(raw) = std::fs::read_to_string(data_dir.join("settings.json")) else {
        return true;
    };
    parse_persisted_minimize_to_tray(&raw).unwrap_or(true)
}

/// Reads `floatingBallEnabled`, `floatingBallMode`, and `floatingBallPrivacy`
/// out of `settings.json` before WebView hydration so the desktop floating ball
/// launches immediately in its persisted configuration without flashing.
#[cfg(desktop)]
fn parse_persisted_floating_ball_config(
    raw: &str,
) -> Option<crate::floating_ball::FloatingBallConfigInput> {
    let file: serde_json::Value = serde_json::from_str(raw).ok()?;
    let envelope: serde_json::Value =
        serde_json::from_str(file.get("app_settings")?.as_str()?).ok()?;
    let state = envelope.get("state")?.as_object()?;
    let defaults = crate::floating_ball::FloatingBallConfigInput::default();
    let enabled = state
        .get("floatingBallEnabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(defaults.enabled);
    let mode = state
        .get("floatingBallMode")
        .and_then(|v| v.as_str())
        .and_then(crate::floating_ball::FloatingBallMode::from_setting_str)
        .unwrap_or(defaults.mode);
    let privacy = state
        .get("floatingBallPrivacy")
        .and_then(|v| v.as_bool())
        .unwrap_or(defaults.privacy);
    Some(crate::floating_ball::FloatingBallConfigInput {
        enabled,
        mode,
        privacy,
    })
}

#[cfg(desktop)]
pub fn load_persisted_floating_ball_config(
    app_handle: &tauri::AppHandle,
) -> crate::floating_ball::FloatingBallConfigInput {
    let Ok(data_dir) = crate::app_paths::data_dir(app_handle) else {
        return Default::default();
    };
    let Ok(raw) = std::fs::read_to_string(data_dir.join("settings.json")) else {
        return Default::default();
    };
    parse_persisted_floating_ball_config(&raw).unwrap_or_default()
}

/// Reads `proxyMode` and `proxyUrl` out of `settings.json` — same envelope
/// as `parse_persisted_discoverability`.
#[cfg(any(desktop, target_os = "android", target_os = "ios", test))]
fn parse_persisted_proxy(raw: &str) -> Option<ProxyConfigArg> {
    let file: serde_json::Value = serde_json::from_str(raw).ok()?;
    let envelope: serde_json::Value =
        serde_json::from_str(file.get("app_settings")?.as_str()?).ok()?;
    let state = envelope.get("state")?;
    let mode = state.get("proxyMode")?.as_str()?.to_string();
    let url = state
        .get("proxyUrl")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    Some(ProxyConfigArg { mode, url })
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
pub(super) fn load_persisted_proxy(app_handle: &tauri::AppHandle) -> ProxyModeOption {
    let Ok(data_dir) = crate::app_paths::data_dir(app_handle) else {
        return ProxyModeOption::System;
    };
    let Ok(raw) = std::fs::read_to_string(data_dir.join("settings.json")) else {
        return ProxyModeOption::System;
    };
    parse_persisted_proxy(&raw)
        .and_then(|arg| build_proxy_mode(Some(arg)).ok())
        .unwrap_or(ProxyModeOption::System)
}

/// Reads `relayMode`, `relayUrls`, `relayAuthToken`, and `relayFallback` out of
/// `settings.json` so `init_node_service` respects custom/disabled relays before
/// ever opening a connection to the public relay pool.
#[cfg(any(desktop, target_os = "android", target_os = "ios", test))]
fn parse_persisted_relay(raw: &str) -> Option<RelayConfigArg> {
    let file: serde_json::Value = serde_json::from_str(raw).ok()?;
    let envelope: serde_json::Value =
        serde_json::from_str(file.get("app_settings")?.as_str()?).ok()?;
    let state = envelope.get("state")?;
    let mode = state
        .get("relayMode")?
        .as_str()?
        .trim()
        .to_ascii_lowercase();
    let fallback = state
        .get("relayFallback")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    match mode.as_str() {
        "default" | "disabled" => Some(RelayConfigArg {
            mode,
            urls: Vec::new(),
            auth_token: None,
            fallback,
        }),
        "custom" => {
            let urls: Vec<String> = state
                .get("relayUrls")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let auth_token = state
                .get("relayAuthToken")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            Some(RelayConfigArg {
                mode,
                urls,
                auth_token,
                fallback,
            })
        }
        _ => None,
    }
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
pub(super) fn load_persisted_relay(app_handle: &tauri::AppHandle) -> Option<RelayConfigArg> {
    let data_dir = crate::app_paths::data_dir(app_handle).ok()?;
    let raw = std::fs::read_to_string(data_dir.join("settings.json")).ok()?;
    parse_persisted_relay(&raw)
}

/// Resolves the relay mode for cold-start `init_node_service`:
/// - `disabled` and `default` apply directly without touching the network.
/// - `custom` + `strict` binds directly to the custom relay (never falls back to
///   public relays and never blocks startup or bricks `NodeService` if the custom
///   relay is transiently offline).
/// - `custom` + `public` probes the custom relay and falls back to public when
///   unreachable.
#[cfg(any(desktop, target_os = "android", target_os = "ios", test))]
pub(super) async fn resolve_startup_relay_mode(
    persisted: Option<RelayConfigArg>,
    proxy_mode: &ProxyModeOption,
) -> RelayModeOption {
    let Some(arg) = persisted else {
        return RelayModeOption::Default;
    };

    match arg.mode.as_str() {
        "disabled" => RelayModeOption::Disabled,
        "default" => RelayModeOption::Default,
        "custom" => {
            if arg.urls.is_empty() {
                return RelayModeOption::Default;
            }
            let fallback = relay_fallback_policy(&arg).unwrap_or(RelayFallbackPolicy::Strict);
            match fallback {
                RelayFallbackPolicy::Public => {
                    match resolve_relay_mode_with_fallback_and_proxy(Some(arg), proxy_mode.clone())
                        .await
                    {
                        Ok((mode, _)) => mode,
                        Err(error) => {
                            tracing::warn!(
                                %error,
                                "persisted custom relay (public fallback) invalid at startup; using default"
                            );
                            RelayModeOption::Default
                        }
                    }
                }
                RelayFallbackPolicy::Strict => match build_relay_mode(Some(arg)) {
                    Ok(mode) => mode,
                    Err(error) => {
                        tracing::warn!(
                            %error,
                            "persisted strict custom relay invalid at startup; disabling relay instead of using public"
                        );
                        RelayModeOption::Disabled
                    }
                },
            }
        }
        _ => RelayModeOption::Default,
    }
}

/// Reads `discoveryMode`, `pkarrRelayUrl`, and `dnsOrigin` out of `settings.json`
/// so `init_node_service` respects custom discovery before binding the node.
#[cfg(any(desktop, target_os = "android", target_os = "ios", test))]
fn parse_persisted_discovery(raw: &str) -> Option<DiscoveryConfigArg> {
    let file: serde_json::Value = serde_json::from_str(raw).ok()?;
    let envelope: serde_json::Value =
        serde_json::from_str(file.get("app_settings")?.as_str()?).ok()?;
    let state = envelope.get("state")?;
    let mode = state
        .get("discoveryMode")?
        .as_str()?
        .trim()
        .to_ascii_lowercase();

    match mode.as_str() {
        "default" => Some(DiscoveryConfigArg {
            mode,
            pkarr_relay_url: None,
            dns_origin: None,
        }),
        "custom" => {
            let pkarr_relay_url = state
                .get("pkarrRelayUrl")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)?;
            let dns_origin = state
                .get("dnsOrigin")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            Some(DiscoveryConfigArg {
                mode,
                pkarr_relay_url: Some(pkarr_relay_url),
                dns_origin,
            })
        }
        _ => None,
    }
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
pub(super) fn load_persisted_discovery(
    app_handle: &tauri::AppHandle,
) -> Option<DiscoveryConfigArg> {
    let data_dir = crate::app_paths::data_dir(app_handle).ok()?;
    let raw = std::fs::read_to_string(data_dir.join("settings.json")).ok()?;
    parse_persisted_discovery(&raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Locks the seam with the frontend's `useAppSettingStore`, which writes
    /// this `settings.json` layout.
    #[test]
    fn parse_persisted_discoverability_reads_the_zustand_envelope() {
        let envelope = serde_json::json!({ "state": { "discoverability": "off", "darkMode": true }, "version": 0 });
        let file = serde_json::json!({ "app_settings": envelope.to_string() }).to_string();
        assert_eq!(
            parse_persisted_discoverability(&file),
            Some(Discoverability::Off)
        );

        let envelope = serde_json::json!({ "state": { "discoverability": "paired-only" } });
        let file = serde_json::json!({ "app_settings": envelope.to_string() }).to_string();
        assert_eq!(
            parse_persisted_discoverability(&file),
            Some(Discoverability::PairedOnly)
        );
    }

    #[test]
    fn parse_persisted_discoverability_tolerates_missing_or_malformed_data() {
        assert_eq!(parse_persisted_discoverability("not json"), None);
        assert_eq!(parse_persisted_discoverability("{}"), None);
        let file = serde_json::json!({ "app_settings": "{\"state\":{}}" }).to_string();
        assert_eq!(parse_persisted_discoverability(&file), None);
        let envelope = serde_json::json!({ "state": { "discoverability": "bogus" } });
        let file = serde_json::json!({ "app_settings": envelope.to_string() }).to_string();
        assert_eq!(parse_persisted_discoverability(&file), None);
    }

    #[test]
    fn parse_persisted_minimize_to_tray_reads_the_zustand_envelope() {
        let envelope = serde_json::json!({ "state": { "minimizeToTray": false, "darkMode": true }, "version": 0 });
        let file = serde_json::json!({ "app_settings": envelope.to_string() }).to_string();
        assert_eq!(parse_persisted_minimize_to_tray(&file), Some(false));

        let envelope = serde_json::json!({ "state": { "minimizeToTray": true } });
        let file = serde_json::json!({ "app_settings": envelope.to_string() }).to_string();
        assert_eq!(parse_persisted_minimize_to_tray(&file), Some(true));
    }

    #[test]
    fn parse_persisted_minimize_to_tray_tolerates_missing_or_malformed_data() {
        assert_eq!(parse_persisted_minimize_to_tray("not json"), None);
        assert_eq!(parse_persisted_minimize_to_tray("{}"), None);
        let file = serde_json::json!({ "app_settings": "{\"state\":{}}" }).to_string();
        assert_eq!(parse_persisted_minimize_to_tray(&file), None);
        // Wrong type must not panic or coerce.
        let envelope = serde_json::json!({ "state": { "minimizeToTray": "yes" } });
        let file = serde_json::json!({ "app_settings": envelope.to_string() }).to_string();
        assert_eq!(parse_persisted_minimize_to_tray(&file), None);
    }

    #[cfg(desktop)]
    #[test]
    fn parse_persisted_floating_ball_config_reads_envelope_and_defaults_partial_fields() {
        let envelope = serde_json::json!({
            "state": {
                "floatingBallEnabled": false,
                "floatingBallMode": "strip",
                "floatingBallPrivacy": true
            }
        });
        let file = serde_json::json!({ "app_settings": envelope.to_string() }).to_string();
        let parsed = parse_persisted_floating_ball_config(&file).expect("valid config");
        assert!(!parsed.enabled);
        assert_eq!(parsed.mode, crate::floating_ball::FloatingBallMode::Strip);
        assert!(parsed.privacy);

        // Existing install upgrading with no floatingBall* keys falls back to defaults.
        let legacy = serde_json::json!({ "state": { "minimizeToTray": true } });
        let legacy_file = serde_json::json!({ "app_settings": legacy.to_string() }).to_string();
        let defaults = parse_persisted_floating_ball_config(&legacy_file).expect("legacy defaults");
        assert!(defaults.enabled);
        assert_eq!(defaults.mode, crate::floating_ball::FloatingBallMode::Orb);
        assert!(!defaults.privacy);

        assert!(parse_persisted_floating_ball_config("not json").is_none());
        assert!(parse_persisted_floating_ball_config("{}").is_none());
    }

    #[test]
    fn parse_persisted_proxy_reads_the_zustand_envelope() {
        let envelope = serde_json::json!({
            "state": {
                "proxyMode": "custom",
                "proxyUrl": "http://127.0.0.1:7890"
            }
        });
        let file = serde_json::json!({ "app_settings": envelope.to_string() }).to_string();
        assert_eq!(
            parse_persisted_proxy(&file),
            Some(ProxyConfigArg {
                mode: "custom".to_string(),
                url: Some("http://127.0.0.1:7890".to_string()),
            })
        );
    }

    #[test]
    fn parses_persisted_relay_and_discovery_settings() {
        let custom_json = serde_json::json!({
            "app_settings": serde_json::json!({
                "state": {
                    "relayMode": "custom",
                    "relayUrls": [" https://relay.internal:3340 ", ""],
                    "relayAuthToken": " secret-token ",
                    "relayFallback": "strict",
                    "discoveryMode": "custom",
                    "pkarrRelayUrl": " https://pkarr.internal/pkarr ",
                    "dnsOrigin": " mesh.internal "
                }
            }).to_string()
        })
        .to_string();

        let relay = parse_persisted_relay(&custom_json).expect("custom relay");
        assert_eq!(relay.mode, "custom");
        assert_eq!(relay.urls, vec!["https://relay.internal:3340"]);
        assert_eq!(relay.auth_token.as_deref(), Some("secret-token"));
        assert_eq!(relay.fallback.as_deref(), Some("strict"));

        let discovery = parse_persisted_discovery(&custom_json).expect("custom discovery");
        assert_eq!(discovery.mode, "custom");
        assert_eq!(
            discovery.pkarr_relay_url.as_deref(),
            Some("https://pkarr.internal/pkarr")
        );
        assert_eq!(discovery.dns_origin.as_deref(), Some("mesh.internal"));

        let disabled_json = serde_json::json!({
            "app_settings": serde_json::json!({
                "state": {
                    "relayMode": "disabled",
                    "relayUrls": ["https://ignored.example"],
                    "relayAuthToken": "ignored",
                    "discoveryMode": "custom",
                    "pkarrRelayUrl": "   "
                }
            }).to_string()
        })
        .to_string();

        let disabled = parse_persisted_relay(&disabled_json).expect("disabled relay");
        assert_eq!(disabled.mode, "disabled");
        assert!(disabled.urls.is_empty());
        assert!(disabled.auth_token.is_none());
        assert!(parse_persisted_discovery(&disabled_json).is_none());

        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let strict_custom =
                resolve_startup_relay_mode(Some(relay), &engine::ProxyModeOption::Direct).await;
            assert!(matches!(
                strict_custom,
                engine::RelayModeOption::Custom { .. }
            ));

            let strict_invalid = resolve_startup_relay_mode(
                Some(RelayConfigArg {
                    mode: "custom".to_string(),
                    urls: vec!["http://insecure.example.com".to_string()],
                    auth_token: None,
                    fallback: Some("strict".to_string()),
                }),
                &engine::ProxyModeOption::Direct,
            )
            .await;
            assert!(matches!(strict_invalid, engine::RelayModeOption::Disabled));

            let disabled_mode =
                resolve_startup_relay_mode(Some(disabled), &engine::ProxyModeOption::Direct).await;
            assert!(matches!(disabled_mode, engine::RelayModeOption::Disabled));
        });
    }
}
