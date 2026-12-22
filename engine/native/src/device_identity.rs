use std::path::{Path, PathBuf};
use std::sync::{Mutex, RwLock};

use anyhow::Context;
use data_encoding::HEXLOWER;
use iroh::SecretKey;
use protocol::{
    default_device_type, default_display_name, detect_os, is_placeholder_display_name,
    is_valid_avatar_hash, normalize_display_name, DeviceMetaFile, PairedDevice, PairedDeviceList,
    PairingStatus,
};
use serde::{Deserialize, Serialize};

use crate::identity_store;

#[derive(Debug)]
pub struct DeviceIdentity {
    pub secret_key: SecretKey,
    meta: RwLock<DeviceMetaFile>,
    meta_path: PathBuf,
    /// Set when keychain identity differed from device.json on load.
    pub identity_rotated: bool,
    pub previous_endpoint_id: Option<String>,
}

impl DeviceIdentity {
    pub fn endpoint_id(&self) -> String {
        HEXLOWER.encode(self.secret_key.public().as_bytes())
    }

    pub fn display_name(&self) -> String {
        self.meta
            .read()
            .expect("device meta lock")
            .display_name
            .clone()
    }

    pub fn device_type(&self) -> String {
        self.meta
            .read()
            .expect("device meta lock")
            .device_type
            .clone()
    }

    pub fn os(&self) -> String {
        self.meta.read().expect("device meta lock").os.clone()
    }

    pub fn avatar_hash(&self) -> Option<String> {
        self.meta
            .read()
            .expect("device meta lock")
            .avatar_hash
            .clone()
    }

    pub fn avatar_updated_at(&self) -> Option<u64> {
        self.meta.read().expect("device meta lock").avatar_updated_at
    }

    pub fn profile_updated_at(&self) -> u64 {
        self.meta
            .read()
            .expect("device meta lock")
            .profile_updated_at
    }

    pub fn set_display_name(&self, name: &str) -> anyhow::Result<DeviceInfo> {
        let normalized = normalize_display_name(name).map_err(anyhow::Error::msg)?;
        {
            let now = protocol::identity::unix_now_ms();
            let mut meta = self.meta.write().expect("device meta lock");
            meta.display_name = normalized;
            meta.name_is_custom = true;
            meta.profile_updated_at = meta.profile_updated_at.saturating_add(1).max(now);
            meta.migrate();
            Self::write_meta(&self.meta_path, &meta)?;
        }
        Ok(DeviceInfo::from(self))
    }

    pub fn set_avatar_hash(&self, avatar_hash: Option<String>) -> anyhow::Result<DeviceInfo> {
        if let Some(ref hash) = avatar_hash {
            anyhow::ensure!(is_valid_avatar_hash(hash), "invalid avatar hash");
        }
        {
            let now = protocol::identity::unix_now_ms();
            let mut meta = self.meta.write().expect("device meta lock");
            meta.avatar_hash = avatar_hash;
            meta.avatar_updated_at = meta.avatar_hash.as_ref().map(|_| now);
            meta.profile_updated_at = meta.profile_updated_at.saturating_add(1).max(now);
            meta.migrate();
            Self::write_meta(&self.meta_path, &meta)?;
        }
        Ok(DeviceInfo::from(self))
    }
}

/// Outcome of applying an inbound `ProfileDigest` from a paired peer.
#[derive(Debug, Clone)]
pub struct RemoteProfileDigestResult {
    pub device: PairedDevice,
    pub changed: bool,
    pub needs_avatar_fetch: bool,
    pub avatar_cleared: bool,
}

pub struct PairedDeviceStore {
    path: PathBuf,
    /// Serializes all read-modify-write cycles so concurrent callers don't
    /// race on the shared `.tmp` rename path.
    file_lock: Mutex<()>,
}

impl PairedDeviceStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join("paired-devices.json"),
            file_lock: Mutex::new(()),
        }
    }

    /// The guard protects no in-memory state, so poisoning would only turn a
    /// one-off panic into a permanently unusable store.
    fn lock_file(&self) -> std::sync::MutexGuard<'_, ()> {
        self.file_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn list(&self) -> anyhow::Result<Vec<PairedDevice>> {
        let file = self.read_file()?;
        Ok(file.devices)
    }

    pub fn get(&self, endpoint_id: &str) -> anyhow::Result<Option<PairedDevice>> {
        let id = endpoint_id.to_lowercase();
        Ok(self
            .list()?
            .into_iter()
            .find(|d| d.endpoint_id.to_lowercase() == id))
    }

    pub fn remember(&self, device: PairedDevice) -> anyhow::Result<PairedDevice> {
        let _guard = self.lock_file();
        let mut file = self.read_file()?;
        let id = device.endpoint_id.to_lowercase();
        if let Some(existing) = file
            .devices
            .iter_mut()
            .find(|d| d.endpoint_id.to_lowercase() == id)
        {
            existing.display_name = device.display_name;
            existing.device_type = device.device_type;
            existing.os = device.os;
            existing.last_seen_at = device.last_seen_at;
            if device.relay_url.is_some() {
                existing.relay_url = device.relay_url;
            }
            if device.local_alias.is_some() {
                existing.local_alias = device.local_alias;
            }
            if device.avatar_hash.is_some() {
                existing.avatar_hash = device.avatar_hash;
                existing.avatar_updated_at = device.avatar_updated_at;
            }
            if device.profile_updated_at > existing.profile_updated_at {
                existing.profile_updated_at = device.profile_updated_at;
            }
            // Refreshing an already-active pairing preserves user trust, whereas
            // reactivating a remotely-unpaired or rotated peer must start untrusted
            // (matching forget + re-pair).
            if existing.pairing_status != PairingStatus::Active {
                existing.trusted = device.trusted;
            }
            existing.pairing_status = PairingStatus::Active;
            let saved = existing.clone();
            self.write_file(&file)?;

            return Ok(saved);
        }
        file.devices.push(device.clone());
        self.write_file(&file)?;

        Ok(device)
    }

    /// Sets a local remark (`local_alias`) for a paired peer without overwriting
    /// the peer's synced remote `display_name`.
    pub fn rename(&self, endpoint_id: &str, alias: &str) -> anyhow::Result<PairedDevice> {
        let normalized = normalize_display_name(alias).map_err(anyhow::Error::msg)?;
        let _guard = self.lock_file();
        let mut file = self.read_file()?;
        let id = endpoint_id.to_lowercase();
        let existing = file
            .devices
            .iter_mut()
            .find(|d| d.endpoint_id.to_lowercase() == id)
            .context("paired device not found")?;
        existing.local_alias = Some(normalized);
        let saved = existing.clone();
        self.write_file(&file)?;
        Ok(saved)
    }

    /// Clears the local remark (`local_alias`) so UI automatically follows the
    /// peer's synced remote `display_name`.
    pub fn clear_alias(&self, endpoint_id: &str) -> anyhow::Result<PairedDevice> {
        let _guard = self.lock_file();
        let mut file = self.read_file()?;
        let id = endpoint_id.to_lowercase();
        let existing = file
            .devices
            .iter_mut()
            .find(|d| d.endpoint_id.to_lowercase() == id)
            .context("paired device not found")?;
        existing.local_alias = None;
        let saved = existing.clone();
        self.write_file(&file)?;
        Ok(saved)
    }

    /// Applies an authenticated remote `ProfileDigest` to a paired device record.
    /// Never overwrites `local_alias`; only updates remote `display_name` and checks
    /// whether the avatar cache needs a fetch or clear.
    pub fn apply_remote_profile_digest(
        &self,
        endpoint_id: &str,
        remote_display_name: &str,
        remote_avatar_hash: Option<&str>,
        profile_updated_at: u64,
    ) -> anyhow::Result<Option<RemoteProfileDigestResult>> {
        let _guard = self.lock_file();
        let mut file = self.read_file()?;
        let id = endpoint_id.to_lowercase();
        let Some(existing) = file
            .devices
            .iter_mut()
            .find(|d| d.endpoint_id.to_lowercase() == id)
        else {
            return Ok(None);
        };

        if existing.profile_updated_at > 0
            && profile_updated_at > 0
            && profile_updated_at < existing.profile_updated_at
        {
            return Ok(Some(RemoteProfileDigestResult {
                device: existing.clone(),
                changed: false,
                needs_avatar_fetch: false,
                avatar_cleared: false,
            }));
        }

        let mut changed = false;
        let mut dirty = false;

        if let Ok(normalized_name) = normalize_display_name(remote_display_name) {
            if existing.display_name != normalized_name {
                existing.display_name = normalized_name;
                changed = true;
                dirty = true;
            }
        }

        let mut needs_avatar_fetch = false;
        let mut avatar_cleared = false;
        match remote_avatar_hash {
            Some(hash) if is_valid_avatar_hash(hash) => {
                if existing.avatar_hash.as_deref() != Some(hash) {
                    needs_avatar_fetch = true;
                }
            }
            None => {
                if existing.avatar_hash.is_some() {
                    existing.avatar_hash = None;
                    existing.avatar_updated_at = None;
                    avatar_cleared = true;
                    changed = true;
                    dirty = true;
                }
            }
            Some(_) => {
                // Ignore malformed hash from peer.
            }
        }

        if profile_updated_at > existing.profile_updated_at {
            existing.profile_updated_at = profile_updated_at;
            dirty = true;
        }

        let saved = existing.clone();
        if dirty {
            self.write_file(&file)?;
        }

        Ok(Some(RemoteProfileDigestResult {
            device: saved,
            changed,
            needs_avatar_fetch,
            avatar_cleared,
        }))
    }

    /// Commits a peer's verified avatar hash after its image file is persisted (or cleared).
    pub fn set_peer_avatar_hash(
        &self,
        endpoint_id: &str,
        avatar_hash: Option<String>,
        avatar_updated_at: Option<u64>,
    ) -> anyhow::Result<Option<PairedDevice>> {
        if let Some(ref hash) = avatar_hash {
            anyhow::ensure!(is_valid_avatar_hash(hash), "invalid peer avatar hash");
        }
        let _guard = self.lock_file();
        let mut file = self.read_file()?;
        let id = endpoint_id.to_lowercase();
        let Some(existing) = file
            .devices
            .iter_mut()
            .find(|d| d.endpoint_id.to_lowercase() == id)
        else {
            return Ok(None);
        };
        existing.avatar_hash = avatar_hash;
        existing.avatar_updated_at = avatar_updated_at;
        let saved = existing.clone();
        self.write_file(&file)?;
        Ok(Some(saved))
    }

    pub fn trust_paired_device(
        &self,
        endpoint_id: &str,
        trust: bool,
    ) -> anyhow::Result<PairedDevice> {
        let _guard = self.lock_file();
        let mut file = self.read_file()?;
        let id = endpoint_id.to_lowercase();
        let existing = file
            .devices
            .iter_mut()
            .find(|d| d.endpoint_id.to_lowercase() == id)
            .context("paired device not found")?;
        existing.trusted = trust;
        let saved = existing.clone();
        self.write_file(&file)?;
        Ok(saved)
    }

    pub fn forget(&self, endpoint_id: &str) -> anyhow::Result<()> {
        let _guard = self.lock_file();
        let mut file = self.read_file()?;
        let id = endpoint_id.to_lowercase();
        file.devices
            .retain(|d| d.endpoint_id.to_lowercase() != id);
        self.write_file(&file)?;
        Ok(())
    }

    pub fn touch(&self, endpoint_id: &str, last_seen_at: u64) -> anyhow::Result<()> {
        let _guard = self.lock_file();
        let mut file = self.read_file()?;
        let id = endpoint_id.to_lowercase();
        if let Some(existing) = file
            .devices
            .iter_mut()
            .find(|d| d.endpoint_id.to_lowercase() == id)
        {
            existing.last_seen_at = last_seen_at;
            self.write_file(&file)?;
        }
        Ok(())
    }

    pub fn mark_unpaired_remotely(&self, endpoint_id: &str) -> anyhow::Result<Option<PairedDevice>> {
        let _guard = self.lock_file();
        let mut file = self.read_file()?;
        let id = endpoint_id.to_lowercase();
        let saved = if let Some(existing) = file
            .devices
            .iter_mut()
            .find(|d| d.endpoint_id.to_lowercase() == id)
        {
            existing.pairing_status = PairingStatus::UnpairedRemotely;
            existing.trusted = false;
            Some(existing.clone())
        } else {
            None
        };
        if saved.is_some() {
            self.write_file(&file)?;
        }
        Ok(saved)
    }

    pub fn mark_stale_after_local_identity_rotation(&self) -> anyhow::Result<usize> {
        let _guard = self.lock_file();
        let mut file = self.read_file()?;
        let mut updated = 0usize;
        for device in &mut file.devices {
            if device.pairing_status == PairingStatus::Active {
                device.pairing_status = PairingStatus::StaleLocalIdentity;
                device.trusted = false;
                updated += 1;
            } else if device.trusted {
                device.trusted = false;
                updated += 1;
            }
        }
        if updated > 0 {
            self.write_file(&file)?;

        }
        Ok(updated)
    }

    fn read_file(&self) -> anyhow::Result<PairedDeviceList> {
        if !self.path.exists() {
            return Ok(PairedDeviceList::default());
        }
        let raw = std::fs::read_to_string(&self.path)
            .with_context(|| format!("read {}", self.path.display()))?;
        Ok(serde_json::from_str(&raw).unwrap_or_default())
    }

    fn write_file(&self, list: &PairedDeviceList) -> anyhow::Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(list)?)?;
        std::fs::rename(&tmp, &self.path)?;
        Ok(())
    }
}

impl DeviceIdentity {
    fn write_meta(path: &Path, meta: &DeviceMetaFile) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(meta)?)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }
}

pub fn load_or_create_identity(data_dir: &Path) -> anyhow::Result<DeviceIdentity> {
    std::fs::create_dir_all(data_dir)?;
    let meta_path = data_dir.join("device.json");

    let outcome = identity_store::load_or_create_secret(data_dir)?;
    let secret = outcome.secret;
    // Node identity is only for the persistent control endpoint. Share/receive
    // sessions use ephemeral keys via get_or_create_secret() so they do not
    // collide with this endpoint on the relay.
    let endpoint_id = HEXLOWER.encode(secret.public().as_bytes());

    if matches!(
        outcome.source,
        identity_store::SecretSource::KeychainMigrated | identity_store::SecretSource::Generated
    ) {

    }

    let mut identity_rotated = false;
    let mut previous_endpoint_id = None;
    let mut meta = if meta_path.exists() {
        let raw = std::fs::read_to_string(&meta_path)?;
        let mut meta: DeviceMetaFile =
            serde_json::from_str(&raw).context("invalid device.json")?;
        if meta.endpoint_id.to_lowercase() != endpoint_id {
            identity_rotated = true;
            previous_endpoint_id = Some(meta.endpoint_id.clone());
            tracing::warn!("device.json endpoint_id mismatch; syncing to persisted identity");


            meta.endpoint_id = endpoint_id;
        }
        meta.migrate();
        // Refresh auto-detected hostname only when the user has not renamed.
        if !meta.name_is_custom {
            let detected = default_display_name();
            if is_placeholder_display_name(&meta.display_name) {
                meta.display_name = detected;
            }
        }
        if meta.os.trim().is_empty() {
            meta.os = detect_os();
        }
        // Re-detect form factor on load (not user-editable yet) so older
        // Linux/Windows installs that were hard-coded as "desktop" self-heal.
        meta.device_type = default_device_type();
        meta
    } else {
        DeviceMetaFile::new(endpoint_id, default_display_name(), default_device_type())
    };

    meta.migrate();
    DeviceIdentity::write_meta(&meta_path, &meta)?;

    Ok(DeviceIdentity {
        secret_key: secret,
        meta: RwLock::new(meta),
        meta_path,
        identity_rotated,
        previous_endpoint_id,
    })
}

/// Serializable paired device for the frontend, including ephemeral presence.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairedDeviceInfo {
    pub endpoint_id: String,
    pub display_name: String,
    pub device_type: String,
    pub os: String,
    pub paired_at: u64,
    pub last_seen_at: u64,
    #[serde(default)]
    pub relay_url: Option<String>,
    #[serde(default)]
    pub pairing_status: PairingStatus,
    #[serde(default)]
    pub trusted: bool,
    #[serde(default)]
    pub local_alias: Option<String>,
    #[serde(default)]
    pub avatar_hash: Option<String>,
    #[serde(default)]
    pub avatar_updated_at: Option<u64>,
    #[serde(default)]
    pub profile_updated_at: u64,
    pub online: bool,
}

impl PairedDeviceInfo {
    pub fn from_device(device: PairedDevice, online: bool) -> Self {
        Self {
            endpoint_id: device.endpoint_id,
            display_name: device.display_name,
            device_type: device.device_type,
            os: device.os,
            paired_at: device.paired_at,
            last_seen_at: device.last_seen_at,
            relay_url: device.relay_url,
            pairing_status: device.pairing_status,
            trusted: device.trusted,
            local_alias: device.local_alias,
            avatar_hash: device.avatar_hash,
            avatar_updated_at: device.avatar_updated_at,
            profile_updated_at: device.profile_updated_at,
            online,
        }
    }

    pub fn effective_display_name(&self) -> &str {
        self.local_alias
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(self.display_name.as_str())
    }
}

/// Online/total counts across *actively* paired devices, for the tray summary.
/// Peers that unpaired remotely — or whose local identity went stale — are
/// excluded from both counts: the tray must not advertise a device the user
/// cannot actually reach.
pub fn presence_summary(devices: &[PairedDeviceInfo]) -> (usize, usize) {
    let active = devices.iter().filter(|d| d.pairing_status.is_active());
    let total = active.clone().count();
    let online = active.filter(|d| d.online).count();
    (online, total)
}

/// Serializable device info for the frontend.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub endpoint_id: String,
    pub display_name: String,
    pub device_type: String,
    pub os: String,
    #[serde(default)]
    pub avatar_hash: Option<String>,
    #[serde(default)]
    pub avatar_updated_at: Option<u64>,
    #[serde(default)]
    pub profile_updated_at: u64,
}

impl From<&DeviceIdentity> for DeviceInfo {
    fn from(id: &DeviceIdentity) -> Self {
        Self {
            endpoint_id: id.endpoint_id(),
            display_name: id.display_name(),
            device_type: id.device_type(),
            os: id.os(),
            avatar_hash: id.avatar_hash(),
            avatar_updated_at: id.avatar_updated_at(),
            profile_updated_at: id.profile_updated_at(),
        }
    }
}

#[cfg(test)]
mod presence_summary_tests {
    use super::*;
    use protocol::identity::PairingStatus;

    fn info(endpoint_id: &str, online: bool, status: PairingStatus) -> PairedDeviceInfo {
        PairedDeviceInfo {
            endpoint_id: endpoint_id.to_string(),
            display_name: "Device".to_string(),
            device_type: "laptop".to_string(),
            os: "macos".to_string(),
            paired_at: 0,
            last_seen_at: 0,
            relay_url: None,
            pairing_status: status,
            trusted: false,
            local_alias: None,
            avatar_hash: None,
            avatar_updated_at: None,
            profile_updated_at: 0,
            online,
        }
    }

    #[test]
    fn counts_only_actively_paired_devices() {
        let devices = vec![
            info("a", true, PairingStatus::Active),
            info("b", false, PairingStatus::Active),
            info("c", true, PairingStatus::Active),
        ];
        assert_eq!(presence_summary(&devices), (2, 3));
    }

    #[test]
    fn excludes_inactive_pairings_from_both_counts() {
        // An unpaired-remotely peer must not be advertised in the tray, even
        // if a stale presence entry still says it is online.
        let devices = vec![
            info("a", true, PairingStatus::Active),
            info("b", true, PairingStatus::UnpairedRemotely),
            info("c", false, PairingStatus::StaleLocalIdentity),
        ];
        assert_eq!(presence_summary(&devices), (1, 1));
    }

    #[test]
    fn empty_list_is_zero_of_zero() {
        assert_eq!(presence_summary(&[]), (0, 0));
    }
}

#[cfg(test)]
mod trust_flag_tests {
    use super::{PairedDeviceInfo, PairedDeviceStore};
    use protocol::identity::{PairedDevice, PairingStatus};

    fn device(endpoint_id: &str) -> PairedDevice {
        PairedDevice {
            endpoint_id: endpoint_id.to_string(),
            display_name: "Studio Mac".to_string(),
            device_type: "desktop".to_string(),
            os: "macos".to_string(),
            paired_at: 1,
            last_seen_at: 1,
            relay_url: None,
            pairing_status: PairingStatus::Active,
            trusted: false,
            local_alias: None,
            avatar_hash: None,
            avatar_updated_at: None,
            profile_updated_at: 0,
        }
    }

    #[test]
    fn trust_persists_and_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let store = PairedDeviceStore::new(dir.path());
        store.remember(device("aaaa")).unwrap();

        let saved = store.trust_paired_device("aaaa", true).unwrap();
        assert!(saved.trusted);

        // A fresh store reads the same file back from disk.
        let reopened = PairedDeviceStore::new(dir.path());
        assert!(reopened.get("aaaa").unwrap().unwrap().trusted);
    }

    #[test]
    fn trusting_an_unknown_device_errors() {
        let dir = tempfile::tempdir().unwrap();
        let store = PairedDeviceStore::new(dir.path());
        assert!(store.trust_paired_device("missing", true).is_err());
    }

    #[test]
    fn remember_preserves_trust_on_an_existing_row() {
        let dir = tempfile::tempdir().unwrap();
        let store = PairedDeviceStore::new(dir.path());
        store.remember(device("aaaa")).unwrap();
        store.trust_paired_device("aaaa", true).unwrap();

        // Re-pairing or a presence refresh must not silently untrust.
        let mut refreshed = device("aaaa");
        refreshed.display_name = "Renamed".to_string();
        refreshed.last_seen_at = 99;
        store.remember(refreshed).unwrap();

        let stored = store.get("aaaa").unwrap().unwrap();
        assert!(stored.trusted);
        assert_eq!(stored.display_name, "Renamed");
    }

    #[test]
    fn forget_drops_trust_with_the_pairing() {
        let dir = tempfile::tempdir().unwrap();
        let store = PairedDeviceStore::new(dir.path());
        store.remember(device("aaaa")).unwrap();
        store.trust_paired_device("aaaa", true).unwrap();

        store.forget("aaaa").unwrap();
        assert!(store.get("aaaa").unwrap().is_none());

        // Re-pairing the same peer starts untrusted.
        store.remember(device("aaaa")).unwrap();
        assert!(!store.get("aaaa").unwrap().unwrap().trusted);
    }

    #[test]
    fn legacy_file_without_the_field_reads_as_untrusted() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("paired-devices.json"),
            r#"{"devices":[{"endpoint_id":"aaaa","display_name":"Old","device_type":"laptop","os":"linux","paired_at":1,"last_seen_at":2}]}"#,
        )
        .unwrap();

        let store = PairedDeviceStore::new(dir.path());
        let stored = store.get("aaaa").unwrap().unwrap();
        assert!(!stored.trusted);
        assert_eq!(stored.display_name, "Old");
    }

    #[test]
    fn paired_device_info_carries_trust_to_the_frontend() {
        let mut d = device("aaaa");
        d.trusted = true;
        assert!(PairedDeviceInfo::from_device(d, true).trusted);
    }

    #[test]
    fn mark_unpaired_remotely_revokes_trust() {
        let dir = tempfile::tempdir().unwrap();
        let store = PairedDeviceStore::new(dir.path());
        store.remember(device("aaaa")).unwrap();
        store.trust_paired_device("aaaa", true).unwrap();

        let updated = store.mark_unpaired_remotely("aaaa").unwrap().unwrap();
        assert_eq!(updated.pairing_status, PairingStatus::UnpairedRemotely);
        assert!(!updated.trusted);

        // Re-pairing the peer after a remote unpair must start untrusted.
        let repaired = store.remember(device("aaaa")).unwrap();
        assert_eq!(repaired.pairing_status, PairingStatus::Active);
        assert!(!repaired.trusted);
    }

    #[test]
    fn mark_stale_after_local_identity_rotation_revokes_trust() {
        let dir = tempfile::tempdir().unwrap();
        let store = PairedDeviceStore::new(dir.path());
        store.remember(device("aaaa")).unwrap();
        store.trust_paired_device("aaaa", true).unwrap();

        let count = store.mark_stale_after_local_identity_rotation().unwrap();
        assert_eq!(count, 1);
        let stale = store.get("aaaa").unwrap().unwrap();
        assert_eq!(stale.pairing_status, PairingStatus::StaleLocalIdentity);
        assert!(!stale.trusted);

        // Re-pairing after rotation also starts untrusted.
        let repaired = store.remember(device("aaaa")).unwrap();
        assert_eq!(repaired.pairing_status, PairingStatus::Active);
        assert!(!repaired.trusted);
    }

    #[test]
    fn remember_resets_trust_when_reactivating_inactive_row() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("paired-devices.json"),
            r#"{"devices":[{"endpoint_id":"aaaa","display_name":"Old","device_type":"laptop","os":"linux","paired_at":1,"last_seen_at":2,"pairing_status":"unpaired_remotely","trusted":true}]}"#,
        )
        .unwrap();

        let store = PairedDeviceStore::new(dir.path());
        let repaired = store.remember(device("aaaa")).unwrap();
        assert_eq!(repaired.pairing_status, PairingStatus::Active);
        assert!(!repaired.trusted);
    }

    #[test]
    fn rename_sets_local_alias_and_clear_restores_remote_display_name() {
        let dir = tempfile::tempdir().unwrap();
        let store = PairedDeviceStore::new(dir.path());
        store.remember(device("aaaa")).unwrap();

        let aliased = store.rename("aaaa", "My Office Mac").unwrap();
        assert_eq!(aliased.display_name, "Studio Mac");
        assert_eq!(aliased.local_alias.as_deref(), Some("My Office Mac"));
        assert_eq!(aliased.effective_display_name(), "My Office Mac");

        // Remote digest updates `display_name`, while `local_alias` remains intact.
        let res = store
            .apply_remote_profile_digest("aaaa", "Alice Studio", None, 100)
            .unwrap()
            .unwrap();
        assert!(res.changed);
        assert_eq!(res.device.display_name, "Alice Studio");
        assert_eq!(res.device.local_alias.as_deref(), Some("My Office Mac"));
        assert_eq!(res.device.effective_display_name(), "My Office Mac");

        // Clearing local alias restores automatic display of remote `display_name`.
        let cleared = store.clear_alias("aaaa").unwrap();
        assert_eq!(cleared.local_alias, None);
        assert_eq!(cleared.display_name, "Alice Studio");
        assert_eq!(cleared.effective_display_name(), "Alice Studio");
    }

    #[test]
    fn apply_remote_profile_digest_guards_monotonic_clock_and_avatar_hash() {
        let dir = tempfile::tempdir().unwrap();
        let store = PairedDeviceStore::new(dir.path());
        store.remember(device("aaaa")).unwrap();

        let hash_v1 = "a".repeat(64);
        let res1 = store
            .apply_remote_profile_digest("aaaa", "Peer v1", Some(&hash_v1), 500)
            .unwrap()
            .unwrap();
        assert!(res1.changed);
        assert!(res1.needs_avatar_fetch);
        assert!(!res1.avatar_cleared);
        // Avatar hash is not committed until avatar bytes are fetched & saved.
        assert_eq!(res1.device.avatar_hash, None);

        // Stale timestamp must be ignored.
        let stale = store
            .apply_remote_profile_digest("aaaa", "Old Name", None, 400)
            .unwrap()
            .unwrap();
        assert!(!stale.changed);
        assert!(!stale.needs_avatar_fetch);
        assert_eq!(stale.device.display_name, "Peer v1");

        // Commit fetched avatar hash.
        let committed = store
            .set_peer_avatar_hash("aaaa", Some(hash_v1.clone()), Some(501))
            .unwrap()
            .unwrap();
        assert_eq!(committed.avatar_hash.as_deref(), Some(hash_v1.as_str()));

        // Same hash on reconnect does not trigger re-fetch.
        let same = store
            .apply_remote_profile_digest("aaaa", "Peer v1", Some(&hash_v1), 500)
            .unwrap()
            .unwrap();
        assert!(!same.changed);
        assert!(!same.needs_avatar_fetch);

        // Remote clears avatar -> `avatar_cleared = true` and `avatar_hash = None`.
        let cleared = store
            .apply_remote_profile_digest("aaaa", "Peer v2", None, 600)
            .unwrap()
            .unwrap();
        assert!(cleared.changed);
        assert!(cleared.avatar_cleared);
        assert!(!cleared.needs_avatar_fetch);
        assert_eq!(cleared.device.avatar_hash, None);
        assert_eq!(cleared.device.display_name, "Peer v2");
    }
}
