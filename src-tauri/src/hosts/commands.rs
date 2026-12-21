//! Tauri commands exposing local `hosts` management to the desktop frontend.

use super::store::{self, Error, Locations, Snapshot};
use super::system::{self, VerifyResult};
use super::{Entry, ValidationError};
use tauri::Manager;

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
    let data_dir = app_handle
        .path()
        .app_data_dir()
        .map_err(|e| HostsCommandError {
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
}
