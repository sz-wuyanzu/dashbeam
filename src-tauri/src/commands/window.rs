#[cfg(desktop)]
use tauri::Manager;

#[tauri::command]
#[cfg(desktop)]
pub async fn focus_main_window(app_handle: tauri::AppHandle) -> Result<(), String> {
    if let Some(window) = app_handle.get_webview_window("main") {
        window.show().map_err(|e| e.to_string())?;
        if window.is_minimized().map_err(|e| e.to_string())? {
            window.unminimize().map_err(|e| e.to_string())?;
        }
        window.set_focus().map_err(|e| e.to_string())?;
        return Ok(());
    }

    Err("No window available to focus".to_string())
}

/// Restart the desktop app cleanly through Tauri's built-in `request_restart`,
/// triggering `RunEvent::Exit` shutdown hooks without `tauri-plugin-process`.
#[cfg(desktop)]
#[tauri::command]
pub fn relaunch_app(app_handle: tauri::AppHandle) {
    app_handle.request_restart();
}

#[tauri::command]
pub async fn toggle_context_menu(
    enable: bool,
    #[allow(unused_variables)] allow_elevation: Option<bool>,
) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        if enable {
            crate::platform::windows::context_menu::register_context_menu()
                .map_err(|e| e.to_string())
        } else {
            crate::platform::windows::context_menu::unregister_context_menu(
                allow_elevation.unwrap_or(true),
            )
            .map_err(|e| e.to_string())
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = enable;
        Ok(())
    }
}

/// True when running the Windows no-install ZIP layout (`.portable` marker).
#[tauri::command]
pub fn is_windows_portable() -> bool {
    crate::platform::windows::portable::is_portable()
}

/// Show a desktop notification that stays as long as the OS allows. The Tauri
/// notification plugin exposes no timeout API and defaults to a couple of
/// seconds, so invite toasts go through notify-rust with `Timeout::Never`.
#[cfg(desktop)]
#[tauri::command]
pub fn show_system_notification(
    app: tauri::AppHandle,
    title: String,
    body: Option<String>,
    icon: Option<String>,
) -> Result<(), String> {
    let mut notification = notify_rust::Notification::new();
    let app_name = app
        .config()
        .product_name
        .clone()
        .unwrap_or_else(|| "DashBeam".into());
    notification.appname(&app_name);
    notification.summary(&title);
    if let Some(body) = body.as_deref() {
        notification.body(body);
    }
    if let Some(icon) = icon.as_deref() {
        notification.icon(icon);
    } else {
        notification.auto_icon();
    }
    notification.timeout(notify_rust::Timeout::Never);

    #[cfg(windows)]
    {
        let exe = tauri::utils::platform::current_exe().map_err(|e| e.to_string())?;
        let exe_dir = exe
            .parent()
            .ok_or_else(|| "failed to get exe directory".to_string())?;
        let curr_dir = exe_dir.display().to_string();
        let sep = std::path::MAIN_SEPARATOR;
        // AppUserModelID only when installed — matching tauri-plugin-notification.
        if !(curr_dir.ends_with(&format!("{sep}target{sep}debug"))
            || curr_dir.ends_with(&format!("{sep}target{sep}release")))
        {
            notification.app_id(&app.config().identifier);
        }
    }

    #[cfg(target_os = "macos")]
    {
        let identifier = app.config().identifier.clone();
        let _ = notify_rust::set_application(if tauri::is_dev() {
            "com.apple.Terminal"
        } else {
            &identifier
        });
    }

    notification.show().map_err(|e| e.to_string())?;
    Ok(())
}

/// Mirror the frontend's "keep running in the background" switch into the
/// process-wide flag the window-close handler reads.
#[cfg(desktop)]
#[tauri::command]
pub fn set_background_on_close(enabled: bool) {
    crate::tray::set_background_on_close(enabled);
}

/// Push translated tray strings from the frontend. Best-effort: a missing
/// tray (build failed, or not yet created) is a no-op.
#[cfg(desktop)]
#[tauri::command]
pub fn set_tray_labels(app_handle: tauri::AppHandle, labels: crate::tray::TrayLabels) {
    crate::tray::apply_labels(&app_handle, labels);
}

/// Whether the OS currently launches DashBeam at sign-in. The OS is the
/// source of truth — a user who removed the login item outside the app must
/// see the toggle turn itself off.
/// `null` means the platform cannot be asked (Flatpak) — the caller keeps
/// its cached value rather than prompting the user.
#[cfg(desktop)]
#[tauri::command]
pub fn autostart_is_enabled(app_handle: tauri::AppHandle) -> Result<Option<bool>, String> {
    crate::autostart::is_enabled(&app_handle)
}

/// Request an autostart change. Returns the state the OS ended up in, which may
/// differ from `enabled` when the platform or the user refuses.
///
/// `async` on purpose: the Flatpak path blocks on a portal consent dialog, and
/// Tauri runs synchronous commands on the main thread.
#[cfg(desktop)]
#[tauri::command]
pub async fn autostart_set(app_handle: tauri::AppHandle, enabled: bool) -> Result<bool, String> {
    crate::autostart::set(&app_handle, enabled).await
}
