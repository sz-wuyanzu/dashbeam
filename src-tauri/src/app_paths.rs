//! Unified application data, config, and log directory resolver.
//!
//! Policy (Option A):
//! - **Windows**: defaults to `<install_dir>/data` (alongside `DashBeam.exe`) so
//!   all user data (settings, chat history, identity, paired devices, mail
//!   watcher, KVM config, floating ball placement, hosts backups, logs) stays
//!   portable and survives installer upgrades cleanly. If `<install_dir>/data`
//!   is not writable (for example, a standard user running from
//!   `C:\Program Files\DashBeam`), it automatically falls back to the OS
//!   standard `app_data_dir()` / `app_config_dir()` / `app_log_dir()`.
//!   On first launch into an empty `<install_dir>/data`, existing legacy data
//!   from `%APPDATA%\com.dashbeam.desktop` is losslessly copied over once.
//! - **macOS / Linux / Android / iOS**: uses the OS standard app directories
//!   (`app_data_dir()`, `app_config_dir()`, `app_log_dir()`) so macOS `.app`
//!   code signatures and DMG drag-replace upgrades are never broken and mobile
//!   read-only sandboxes are respected.

use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::Manager as _;

const MIGRATION_SENTINEL: &str = ".migrated-v1";
const CORE_DATA_FILES: &[&str] = &[
    "identity.key",
    "chat-messages.json",
    "settings.json",
    "paired-devices.json",
    "device.json",
    "mail-watcher.json",
    "kvm_config.json",
    "floating_ball.json",
    "transfer-history.json",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DataDirMode {
    InstallData,
    FallbackFromReadOnlyInstall,
    SystemStandard,
}

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub data_dir: Option<PathBuf>,
    pub config_dir: Option<PathBuf>,
    pub log_dir: Option<PathBuf>,
    pub mode: DataDirMode,
    pub fallback_reason: Option<String>,
    pub migrated_from: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppDataDirInfo {
    pub data_dir: String,
    pub settings_path: String,
    pub log_dir: Option<String>,
    pub mode: DataDirMode,
    pub is_install_dir: bool,
    pub fallback_reason: Option<String>,
    pub migrated_from: Option<String>,
}

impl AppPaths {
    /// Resolves and initializes the application's storage directories once at startup.
    pub fn resolve(app: &tauri::AppHandle) -> Self {
        let system_data = app.path().app_data_dir().ok();
        let system_config = app.path().app_config_dir().ok();
        let system_log = app.path().app_log_dir().ok();

        #[cfg(target_os = "windows")]
        {
            if let Some(exe_dir) = current_exe_dir() {
                return resolve_windows_install_data_dir(
                    &exe_dir,
                    system_data.as_deref(),
                    system_config.as_deref(),
                    system_log.as_deref(),
                );
            }
        }

        Self {
            data_dir: system_data,
            config_dir: system_config,
            log_dir: system_log,
            mode: DataDirMode::SystemStandard,
            fallback_reason: None,
            migrated_from: None,
        }
    }

    pub fn info(&self) -> Result<AppDataDirInfo, String> {
        let data_dir = self
            .data_dir
            .as_ref()
            .ok_or_else(|| "Could not resolve app data directory".to_string())?;
        let settings_path = data_dir.join("settings.json");
        Ok(AppDataDirInfo {
            data_dir: data_dir.to_string_lossy().into_owned(),
            settings_path: settings_path.to_string_lossy().into_owned(),
            log_dir: self
                .log_dir
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
            mode: self.mode,
            is_install_dir: self.mode == DataDirMode::InstallData,
            fallback_reason: self.fallback_reason.clone(),
            migrated_from: self
                .migrated_from
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
        })
    }
}

/// Returns the managed unified data directory (falling back to Tauri's `app_data_dir()`).
pub fn data_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    if let Some(paths) = app.try_state::<Arc<AppPaths>>() {
        if let Some(dir) = paths.data_dir.as_ref() {
            return Ok(dir.clone());
        }
    }
    app.path()
        .app_data_dir()
        .map_err(|e| format!("Failed to resolve app data dir: {e}"))
}

/// Returns the managed unified config directory (falling back to Tauri's `app_config_dir()`).
pub fn config_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    if let Some(paths) = app.try_state::<Arc<AppPaths>>() {
        if let Some(dir) = paths.config_dir.as_ref() {
            return Ok(dir.clone());
        }
    }
    app.path()
        .app_config_dir()
        .map_err(|e| format!("Failed to resolve app config dir: {e}"))
}

/// Returns the managed unified log directory (falling back to Tauri's `app_log_dir()`).
pub fn log_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    if let Some(paths) = app.try_state::<Arc<AppPaths>>() {
        if let Some(dir) = paths.log_dir.as_ref() {
            return Ok(dir.clone());
        }
    }
    app.path()
        .app_log_dir()
        .map_err(|e| format!("Failed to resolve app log dir: {e}"))
}

#[cfg(target_os = "windows")]
fn current_exe_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let canonical = dunce::canonicalize(&exe).unwrap_or(exe);
    canonical.parent().map(PathBuf::from)
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn probe_dir_writable(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let probe_name = format!(
        ".dashbeam_write_probe_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    );
    let probe_path = dir.join(probe_name);
    std::fs::write(&probe_path, b"ok")?;
    std::fs::remove_file(&probe_path)?;
    Ok(())
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn has_any_core_data(dir: &Path) -> bool {
    CORE_DATA_FILES.iter().any(|name| dir.join(name).is_file())
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn copy_dir_missing_files(src: &Path, dst: &Path) -> std::io::Result<usize> {
    std::fs::create_dir_all(dst)?;
    let mut copied = 0usize;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let file_name = entry.file_name();
        let Some(name_str) = file_name.to_str() else {
            continue;
        };
        // Skip transient lock/probe/temp artifacts.
        if name_str.ends_with(".tmp")
            || name_str.starts_with(".dashbeam_write_probe_")
            || name_str.starts_with(".sendme_write_test_")
            || name_str == MIGRATION_SENTINEL
        {
            continue;
        }
        let src_path = entry.path();
        let dst_path = dst.join(&file_name);
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            copied += copy_dir_missing_files(&src_path, &dst_path)?;
        } else if file_type.is_file() && !dst_path.exists() {
            std::fs::copy(&src_path, &dst_path)?;
            copied += 1;
        }
    }
    Ok(copied)
}

/// Losslessly copies legacy `%APPDATA%` files into `<install_dir>/data` once
/// when upgrading from an older build. Never overwrites existing files in
/// `target_data_dir` and never deletes `legacy_data_dir`.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn migrate_legacy_data_if_needed(
    target_data_dir: &Path,
    legacy_data_dir: &Path,
    legacy_config_dir: Option<&Path>,
) -> std::io::Result<bool> {
    let sentinel = target_data_dir.join(MIGRATION_SENTINEL);
    if sentinel.is_file() {
        return Ok(false);
    }
    if target_data_dir == legacy_data_dir {
        let _ = std::fs::write(&sentinel, b"same-dir\n");
        return Ok(false);
    }
    // If the target already contains core user data, do not merge legacy files on top.
    if has_any_core_data(target_data_dir) {
        let _ = std::fs::write(&sentinel, b"existing-target\n");
        return Ok(false);
    }
    if !legacy_data_dir.is_dir() || !has_any_core_data(legacy_data_dir) {
        let _ = std::fs::write(&sentinel, b"no-legacy-data\n");
        return Ok(false);
    }

    let mut copied = copy_dir_missing_files(legacy_data_dir, target_data_dir)?;
    if let Some(cfg_dir) = legacy_config_dir {
        if cfg_dir != legacy_data_dir && cfg_dir.is_dir() {
            let legacy_log_cfg = cfg_dir.join("logging.json");
            let target_log_cfg = target_data_dir.join("logging.json");
            if legacy_log_cfg.is_file() && !target_log_cfg.exists() {
                if std::fs::copy(&legacy_log_cfg, &target_log_cfg).is_ok() {
                    copied += 1;
                }
            }
        }
    }

    let note = format!(
        "migrated_from={}\ncopied_files={copied}\n",
        legacy_data_dir.display()
    );
    let _ = std::fs::write(&sentinel, note);
    Ok(copied > 0)
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn resolve_windows_install_data_dir(
    exe_dir: &Path,
    legacy_data_dir: Option<&Path>,
    legacy_config_dir: Option<&Path>,
    legacy_log_dir: Option<&Path>,
) -> AppPaths {
    let candidate = exe_dir.join("data");
    match probe_dir_writable(&candidate) {
        Ok(()) => {
            let migrated_from = legacy_data_dir.and_then(|legacy| {
                match migrate_legacy_data_if_needed(&candidate, legacy, legacy_config_dir) {
                    Ok(true) => Some(legacy.to_path_buf()),
                    Ok(false) => None,
                    Err(err) => {
                        eprintln!(
                            "warning: failed to migrate legacy app data from {} to {}: {err}",
                            legacy.display(),
                            candidate.display()
                        );
                        None
                    }
                }
            });
            let log_dir = candidate.join("logs");
            let _ = std::fs::create_dir_all(&log_dir);
            AppPaths {
                data_dir: Some(candidate.clone()),
                config_dir: Some(candidate),
                log_dir: Some(log_dir),
                mode: DataDirMode::InstallData,
                fallback_reason: None,
                migrated_from,
            }
        }
        Err(err) => AppPaths {
            data_dir: legacy_data_dir.map(Path::to_path_buf),
            config_dir: legacy_config_dir.map(Path::to_path_buf),
            log_dir: legacy_log_dir.map(Path::to_path_buf),
            mode: DataDirMode::FallbackFromReadOnlyInstall,
            fallback_reason: Some(format!(
                "Install data directory {} is not writable: {err}",
                candidate.display()
            )),
            migrated_from: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn resolves_install_data_dir_and_migrates_legacy_once() {
        let root = tempdir().unwrap();
        let exe_dir = root.path().join("install");
        let legacy_data = root.path().join("roaming");
        let legacy_cfg = root.path().join("config");
        let legacy_logs = root.path().join("logs");
        std::fs::create_dir_all(&exe_dir).unwrap();
        std::fs::create_dir_all(&legacy_data).unwrap();
        std::fs::create_dir_all(&legacy_cfg).unwrap();

        std::fs::write(legacy_data.join("identity.key"), b"secret-key").unwrap();
        std::fs::write(
            legacy_data.join("chat-messages.json"),
            br#"{"version":2,"groups":{"g1":{"id":"g1"}}}"#,
        )
        .unwrap();
        std::fs::write(legacy_data.join("chat-messages.tmp"), b"skip-me").unwrap();
        std::fs::create_dir_all(legacy_data.join("hosts-backups")).unwrap();
        std::fs::write(legacy_data.join("hosts-backups/b1.bak"), b"hosts").unwrap();
        std::fs::write(legacy_cfg.join("logging.json"), br#"{"enabled":true}"#).unwrap();

        let resolved = resolve_windows_install_data_dir(
            &exe_dir,
            Some(&legacy_data),
            Some(&legacy_cfg),
            Some(&legacy_logs),
        );
        assert_eq!(resolved.mode, DataDirMode::InstallData);
        assert_eq!(resolved.data_dir, Some(exe_dir.join("data")));
        assert_eq!(resolved.config_dir, Some(exe_dir.join("data")));
        assert_eq!(resolved.log_dir, Some(exe_dir.join("data").join("logs")));
        assert_eq!(resolved.migrated_from, Some(legacy_data.clone()));

        // Core files & subdirs copied, temp files skipped, legacy preserved untouched.
        assert_eq!(
            std::fs::read(exe_dir.join("data/identity.key")).unwrap(),
            b"secret-key"
        );
        assert!(exe_dir.join("data/chat-messages.json").is_file());
        assert!(exe_dir.join("data/hosts-backups/b1.bak").is_file());
        assert!(exe_dir.join("data/logging.json").is_file());
        assert!(!exe_dir.join("data/chat-messages.tmp").exists());
        assert!(legacy_data.join("identity.key").is_file());

        // Subsequent launch is idempotent and never overwrites updated install data.
        std::fs::write(exe_dir.join("data/identity.key"), b"updated-key").unwrap();
        let second = resolve_windows_install_data_dir(
            &exe_dir,
            Some(&legacy_data),
            Some(&legacy_cfg),
            Some(&legacy_logs),
        );
        assert_eq!(second.mode, DataDirMode::InstallData);
        assert_eq!(second.migrated_from, None);
        assert_eq!(
            std::fs::read(exe_dir.join("data/identity.key")).unwrap(),
            b"updated-key"
        );
    }

    #[test]
    fn skips_migration_when_install_data_already_has_core_files() {
        let root = tempdir().unwrap();
        let exe_dir = root.path().join("install");
        let target_data = exe_dir.join("data");
        let legacy_data = root.path().join("roaming");
        std::fs::create_dir_all(&target_data).unwrap();
        std::fs::create_dir_all(&legacy_data).unwrap();

        std::fs::write(target_data.join("identity.key"), b"new-identity").unwrap();
        std::fs::write(legacy_data.join("identity.key"), b"old-identity").unwrap();
        std::fs::write(legacy_data.join("settings.json"), b"{}").unwrap();

        let resolved = resolve_windows_install_data_dir(&exe_dir, Some(&legacy_data), None, None);
        assert_eq!(resolved.mode, DataDirMode::InstallData);
        assert_eq!(resolved.migrated_from, None);
        assert_eq!(
            std::fs::read(target_data.join("identity.key")).unwrap(),
            b"new-identity"
        );
        assert!(!target_data.join("settings.json").exists());
    }

    #[test]
    fn falls_back_when_install_data_path_is_blocked_by_file() {
        let root = tempdir().unwrap();
        let exe_dir = root.path().join("install");
        let legacy_data = root.path().join("roaming");
        let legacy_cfg = root.path().join("config");
        let legacy_logs = root.path().join("logs");
        std::fs::create_dir_all(&exe_dir).unwrap();
        // Blocking `data` with a regular file simulates an unwritable install dir cleanly across OSes.
        std::fs::write(exe_dir.join("data"), b"blocker").unwrap();

        let resolved = resolve_windows_install_data_dir(
            &exe_dir,
            Some(&legacy_data),
            Some(&legacy_cfg),
            Some(&legacy_logs),
        );
        assert_eq!(resolved.mode, DataDirMode::FallbackFromReadOnlyInstall);
        assert_eq!(resolved.data_dir, Some(legacy_data));
        assert_eq!(resolved.config_dir, Some(legacy_cfg));
        assert_eq!(resolved.log_dir, Some(legacy_logs));
        assert!(resolved.fallback_reason.is_some());
    }
}
