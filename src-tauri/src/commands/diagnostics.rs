use crate::state::AppStateMutex;
use engine::{
    build_proxy_mode, detect_system_proxy, diagnose_network as engine_diagnose_network,
    format_proxy_mode_redacted, get_relay_status_with_proxy as engine_get_relay_status_with_proxy,
    redact_proxy_url, verify_discovery_with_proxy as engine_verify_discovery_with_proxy,
    verify_relays_with_proxy as engine_verify_relays_with_proxy, DiscoveryConfigArg,
    NetworkDiagnosticsResponse, ProxyConfigArg, RelayConfigArg, RelayStatusResponse,
    VerifyDiscoveryResponse, VerifyRelaysResponse,
};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{Manager, State};

/// Check which relay the app can reach, with public fallback only when selected.
#[tauri::command]
pub async fn get_relay_status(
    relay: Option<RelayConfigArg>,
    proxy: Option<ProxyConfigArg>,
) -> Result<RelayStatusResponse, String> {
    let proxy_mode = build_proxy_mode(proxy)?;
    engine_get_relay_status_with_proxy(relay, proxy_mode).await
}

/// Diagnose local proxy detection, Fake-IP TUN interference, and relay connectivity.
#[tauri::command]
pub async fn diagnose_network(
    relay: Option<RelayConfigArg>,
    discovery: Option<DiscoveryConfigArg>,
    proxy: Option<ProxyConfigArg>,
) -> Result<NetworkDiagnosticsResponse, String> {
    engine_diagnose_network(relay, discovery, proxy).await
}

/// Verify connectivity to configured relay servers.
#[tauri::command]
pub async fn verify_relays(
    relay: RelayConfigArg,
    proxy: Option<ProxyConfigArg>,
) -> Result<VerifyRelaysResponse, String> {
    let proxy_mode = build_proxy_mode(proxy)?;
    engine_verify_relays_with_proxy(relay, proxy_mode).await
}

/// Verify reachability of a custom self-hosted discovery (pkarr) server.
#[tauri::command]
pub async fn verify_discovery(
    discovery: DiscoveryConfigArg,
    proxy: Option<ProxyConfigArg>,
) -> Result<VerifyDiscoveryResponse, String> {
    let proxy_mode = build_proxy_mode(proxy)?;
    engine_verify_discovery_with_proxy(discovery, proxy_mode).await
}

/// State of the debug-logging toggle. `enabled` is persisted;
/// `active_this_session` is whether the file sink was installed at launch —
/// they disagree between toggling and restarting, which drives the UI hint.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DebugLoggingState {
    pub enabled: bool,
    pub active_this_session: bool,
    pub log_dir: Option<String>,
}

fn app_config_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    crate::app_paths::config_dir(app)
}

fn app_log_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    crate::app_paths::log_dir(app)
}

#[tauri::command]
pub fn get_app_data_dir_info(
    app: tauri::AppHandle,
) -> Result<crate::app_paths::AppDataDirInfo, String> {
    if let Some(paths) = app.try_state::<Arc<crate::app_paths::AppPaths>>() {
        return paths.info();
    }
    crate::app_paths::AppPaths::resolve(&app).info()
}

#[cfg(desktop)]
#[tauri::command]
pub fn open_app_data_dir(app: tauri::AppHandle) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt as _;
    let dir = crate::app_paths::data_dir(&app)?;
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("Failed to prepare app data dir {}: {e}", dir.display()))?;
    app.opener()
        .open_path(dir.to_string_lossy().into_owned(), None::<&str>)
        .map_err(|e| format!("Failed to open app data dir {}: {e}", dir.display()))
}

#[tauri::command]
pub fn get_debug_logging(app: tauri::AppHandle) -> Result<DebugLoggingState, String> {
    let config_dir = app_config_dir(&app)?;
    Ok(DebugLoggingState {
        enabled: crate::logging::is_enabled(&config_dir),
        active_this_session: crate::logging::is_active(),
        log_dir: app_log_dir(&app)
            .ok()
            .map(|p| p.to_string_lossy().into_owned()),
    })
}

/// Takes effect next launch; the subscriber is never reconfigured while
/// running. Turning it off purges immediately, so "off" means the logs are gone
/// even if the app is never reopened.
#[tauri::command]
pub fn set_debug_logging(app: tauri::AppHandle, enabled: bool) -> Result<(), String> {
    let config_dir = app_config_dir(&app)?;
    crate::logging::set_enabled(&config_dir, enabled)
        .map_err(|e| format!("Failed to update debug logging: {e}"))?;

    if !enabled {
        if let Ok(log_dir) = app_log_dir(&app) {
            // Best-effort: the current session's file may still be open on
            // Windows, and startup pruning finishes the job.
            let _ = crate::logging::clear(&log_dir);
        }
    }

    Ok(())
}

#[tauri::command]
pub fn clear_debug_logs(app: tauri::AppHandle) -> Result<(), String> {
    let log_dir = app_log_dir(&app)?;
    crate::logging::clear(&log_dir).map_err(|e| format!("Failed to clear logs: {e}"))
}

/// Largest bundle we will write. Comfortably under GitHub's attachment limit.
const MAX_BUNDLE_BYTES: usize = 5 * 1024 * 1024;

/// Write a metadata header plus captured logs to `dest_path`. Assembled here
/// rather than in the frontend so a partly broken UI still produces a full file.
#[tauri::command]
pub async fn export_debug_bundle(
    app: tauri::AppHandle,
    dest_path: String,
    relay: Option<RelayConfigArg>,
    proxy: Option<ProxyConfigArg>,
    #[allow(unused_variables)] state: State<'_, AppStateMutex>,
) -> Result<(), String> {
    let log_dir = app_log_dir(&app)?;

    let mut out = String::new();
    out.push_str("DashBeam diagnostics\n");
    out.push_str("====================\n\n");
    out.push_str(&format!(
        "App version: {}\n",
        crate::version::get_app_version()
    ));
    // `std::env::consts::OS` gives "macos" with no version.
    out.push_str(&format!(
        "OS: {} {} ({})\n",
        tauri_plugin_os::platform(),
        tauri_plugin_os::version(),
        std::env::consts::ARCH
    ));
    out.push_str(&format!(
        "Debug logging active this session: {}\n",
        crate::logging::is_active()
    ));

    // Only the frontend knows which relay the user selected.
    match relay.as_ref() {
        Some(config) => {
            out.push_str(&format!("Relay mode: {}\n", config.mode));
            if !config.urls.iter().all(|u| u.trim().is_empty()) {
                out.push_str(&format!("Relay URLs: {}\n", config.urls.join(", ")));
            }
            if let Some(fallback) = config.fallback.as_ref() {
                out.push_str(&format!("Relay fallback: {fallback}\n"));
            }
            out.push_str(&format!(
                "Relay auth token configured: {}\n",
                config.auth_token.as_ref().is_some_and(|t| !t.is_empty())
            ));
        }
        None => out.push_str("Relay mode: unknown (not reported by the UI)\n"),
    }

    let proxy_mode = build_proxy_mode(proxy).unwrap_or_default();
    let sys_proxy = detect_system_proxy();
    out.push_str(&format!(
        "Proxy config: {} (system_http={}, system_socks={})\n",
        format_proxy_mode_redacted(&proxy_mode),
        sys_proxy
            .http_proxy_url
            .as_deref()
            .map(redact_proxy_url)
            .unwrap_or_else(|| "-".to_string()),
        sys_proxy
            .socks_only_proxy
            .as_deref()
            .map(redact_proxy_url)
            .unwrap_or_else(|| "-".to_string()),
    ));

    match engine_get_relay_status_with_proxy(relay, proxy_mode).await {
        Ok(status) => out.push_str(&format!(
            "Relay reachable: {} (kind={}, url={}, fell_back_to_public={})\n",
            status.connected,
            status.kind,
            status.url.unwrap_or_else(|| "-".to_string()),
            status.fell_back_to_public
        )),
        Err(error) => out.push_str(&format!("Relay status check failed: {error}\n")),
    }

    for (label, key) in [
        ("Session type", "XDG_SESSION_TYPE"),
        ("Wayland display", "WAYLAND_DISPLAY"),
        ("AppImage", "APPIMAGE"),
        ("Flatpak", "FLATPAK_ID"),
    ] {
        if let Ok(value) = std::env::var(key) {
            out.push_str(&format!("{label}: {value}\n"));
        }
    }

    #[cfg(any(desktop, target_os = "android", target_os = "ios"))]
    {
        let (node, init_error) = {
            let guard = state.lock().await;
            (guard.node.clone(), guard.node_init_error.clone())
        };
        match node {
            Some(node) => {
                let info = node.device_info();
                out.push_str(&format!("Device name: {}\n", info.display_name));
                out.push_str(&format!("Device type: {}\n", info.device_type));
                out.push_str(&format!("Device OS: {}\n", info.os));
                out.push_str(&format!("Endpoint ID: {}\n", info.endpoint_id));
            }
            None => {
                out.push_str("Device node: unavailable\n");
                if let Some(error) = init_error.as_ref() {
                    out.push_str(&format!("Device node error: {error}\n"));
                }
            }
        }
    }

    out.push_str("\n--- logs ---\n\n");
    let remaining = MAX_BUNDLE_BYTES.saturating_sub(out.len());
    match crate::logging::read_logs(&log_dir, remaining) {
        Ok(logs) if logs.is_empty() => {
            out.push_str("(no logs captured — enable debug mode and restart)\n");
        }
        Ok(logs) => out.push_str(&logs),
        Err(error) => out.push_str(&format!("(failed to read logs: {error})\n")),
    }

    write_bundle(&app, dest_path, out)
}

/// Android's save dialog runs `ACTION_CREATE_DOCUMENT`, which creates the file
/// and hands back a `content://` URI — not a path. Writing it with `std::fs`
/// fails and leaves the 0-byte document the dialog just created.
#[allow(unused_variables)]
fn write_bundle(app: &tauri::AppHandle, dest_path: String, contents: String) -> Result<(), String> {
    #[cfg(target_os = "android")]
    if dest_path.starts_with("content://") {
        use tauri_plugin_native_utils::{NativeUtilsExt, WriteTextToUriArgs};

        return app
            .native_utils()
            .write_text_to_uri(WriteTextToUriArgs {
                uri: dest_path,
                contents,
            })
            .map_err(|e| format!("Failed to write diagnostics: {e}"));
    }

    std::fs::write(&dest_path, contents).map_err(|e| format!("Failed to write {dest_path}: {e}"))
}

/// Android cannot use the desktop updater plugin (it is `#[cfg(desktop)]`, and
/// a Play build may not update itself), so this only reports a newer release
/// and the UI hands the user to the release page.
///
/// The fetch goes through the Android plugin rather than `reqwest`: rustls
/// verifies certificates via `rustls-platform-verifier`, which needs a JVM
/// handshake this app never performs.
#[cfg(target_os = "android")]
#[tauri::command]
pub async fn check_android_update(
    app: tauri::AppHandle,
) -> Result<Option<crate::android_update::AndroidUpdate>, String> {
    use tauri_plugin_native_utils::NativeUtilsExt;

    let body = app
        .native_utils()
        .fetch_update_manifest()
        .map_err(|e| format!("Could not reach the update server: {e}"))?;

    crate::android_update::parse_manifest(&body, &crate::version::get_app_version())
}
