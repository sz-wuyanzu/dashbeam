//! Atomic JSON persistence for KVM preferences, per-device screen layout, and
//! Controlled-side trusted controller whitelist (`kvm_config.json`).

use std::fs;
use std::path::{Path, PathBuf};

use engine::KvmOs;

use super::types::{KvmPersistedConfig, KvmTrustedControllerRecord};

const KVM_CONFIG_FILENAME: &str = "kvm_config.json";

#[derive(Debug, Clone)]
pub struct KvmConfigStore {
    path: PathBuf,
}

impl KvmConfigStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join(KVM_CONFIG_FILENAME),
        }
    }

    pub fn load(&self) -> KvmPersistedConfig {
        match fs::read_to_string(&self.path) {
            Ok(raw) => match serde_json::from_str::<KvmPersistedConfig>(&raw) {
                Ok(mut cfg) => {
                    cfg.preferences = cfg.preferences.sanitized();
                    cfg
                }
                Err(err) => {
                    tracing::warn!(%err, path = %self.path.display(), "corrupt kvm_config.json; falling back to defaults");
                    KvmPersistedConfig::default()
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => KvmPersistedConfig::default(),
            Err(err) => {
                tracing::warn!(%err, path = %self.path.display(), "failed to read kvm_config.json; using defaults");
                KvmPersistedConfig::default()
            }
        }
    }

    pub fn save(&self, config: &KvmPersistedConfig) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create KVM config dir: {e}"))?;
        }
        let mut sanitized = config.clone();
        sanitized.preferences = sanitized.preferences.sanitized();

        let serialized = serde_json::to_string_pretty(&sanitized)
            .map_err(|e| format!("failed to serialize KVM config: {e}"))?;
        let tmp_path = self.path.with_extension("json.tmp");
        fs::write(&tmp_path, serialized)
            .map_err(|e| format!("failed to write temporary KVM config: {e}"))?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600));
        }

        fs::rename(&tmp_path, &self.path)
            .map_err(|e| format!("failed to replace KVM config file: {e}"))?;
        Ok(())
    }
}

pub fn is_trusted_controller(config: &KvmPersistedConfig, peer_id: &str) -> bool {
    config
        .trusted_controllers
        .iter()
        .any(|c| c.id.eq_ignore_ascii_case(peer_id))
}

pub fn upsert_trusted_controller(
    config: &mut KvmPersistedConfig,
    peer_id: &str,
    name: &str,
    os: KvmOs,
    fingerprint: &str,
    now_ms: u64,
) {
    if let Some(existing) = config
        .trusted_controllers
        .iter_mut()
        .find(|c| c.id.eq_ignore_ascii_case(peer_id))
    {
        existing.name = name.to_string();
        existing.os = os;
        existing.fingerprint = fingerprint.to_string();
        existing.last_connected_at_ms = now_ms;
        return;
    }

    config.trusted_controllers.push(KvmTrustedControllerRecord {
        id: peer_id.to_string(),
        name: name.to_string(),
        os,
        fingerprint: fingerprint.to_string(),
        trusted_at_ms: now_ms,
        last_connected_at_ms: now_ms,
    });
}

pub fn touch_trusted_controller(
    config: &mut KvmPersistedConfig,
    peer_id: &str,
    now_ms: u64,
) -> bool {
    if let Some(existing) = config
        .trusted_controllers
        .iter_mut()
        .find(|c| c.id.eq_ignore_ascii_case(peer_id))
    {
        existing.last_connected_at_ms = now_ms;
        true
    } else {
        false
    }
}

pub fn revoke_trusted_controller(config: &mut KvmPersistedConfig, peer_id: &str) -> bool {
    let before = config.trusted_controllers.len();
    config
        .trusted_controllers
        .retain(|c| !c.id.eq_ignore_ascii_case(peer_id));
    config.trusted_controllers.len() != before
}

pub fn format_relative_timestamp_iso(ts_ms: u64) -> String {
    if ts_ms == 0 {
        return String::new();
    }
    ts_ms.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kvm::types::KvmRole;

    #[test]
    fn persists_and_reloads_preferences_and_trusted_controllers() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = KvmConfigStore::new(dir.path());

        let mut cfg = store.load();
        assert!(!cfg.preferences.enabled);
        assert_eq!(cfg.preferences.role, KvmRole::Controller);
        assert!(!cfg.preferences.allow_relay);

        cfg.preferences.enabled = true;
        cfg.preferences.role = KvmRole::Controlled;
        cfg.preferences.edge_dwell_ms = 999; // fixed to 0 ms (not user-configurable)
        upsert_trusted_controller(
            &mut cfg,
            "peer-1",
            "MacBook Pro",
            KvmOs::Macos,
            "ABCD · 1234",
            1_700_000_000_000,
        );
        store.save(&cfg).expect("save config");

        let reloaded = store.load();
        assert!(reloaded.preferences.enabled);
        assert_eq!(reloaded.preferences.role, KvmRole::Controlled);
        assert_eq!(reloaded.preferences.edge_dwell_ms, 0);
        assert!(is_trusted_controller(&reloaded, "PEER-1"));

        let mut updated = reloaded;
        assert!(revoke_trusted_controller(&mut updated, "peer-1"));
        assert!(!is_trusted_controller(&updated, "peer-1"));
    }

    #[test]
    fn corrupt_json_falls_back_gracefully() {
        let dir = tempfile::tempdir().expect("tempdir");
        fs::write(dir.path().join(KVM_CONFIG_FILENAME), "{not valid json").expect("write");
        let store = KvmConfigStore::new(dir.path());
        let cfg = store.load();
        assert_eq!(cfg, KvmPersistedConfig::default());
    }
}
