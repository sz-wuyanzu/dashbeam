//! Persistent configuration and local encrypted credential storage for the
//! desktop multi-mailbox OTP watcher.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use aes_gcm::{
    aead::{rand_core::RngCore, Aead, KeyInit, OsRng, Payload},
    Aes256Gcm, Nonce,
};
use anyhow::Context;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde::{Deserialize, Serialize};

pub const MAIL_WATCHER_FILE: &str = "mail-watcher.json";
const MAIL_SECRETS_FILE: &str = "mail-watcher.secrets.json";
const MAIL_KEY_FILE: &str = ".mail-watcher.key";

fn default_imap_port() -> u16 {
    993
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProxyType {
    #[default]
    None,
    Http,
    Socks5,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailProxyConfig {
    #[serde(default)]
    pub proxy_type: ProxyType,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub username: String,
}

impl MailProxyConfig {
    pub fn is_enabled(&self) -> bool {
        self.proxy_type != ProxyType::None
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailProxyInput {
    pub proxy_type: Option<ProxyType>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub username: Option<String>,
    pub password: Option<String>,
    #[serde(default)]
    pub clear_password: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MailProxyView {
    pub proxy_type: ProxyType,
    pub host: String,
    pub port: Option<u16>,
    pub username: String,
    pub has_password: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailAccountConfig {
    pub id: String,
    pub label: String,
    pub imap_host: String,
    #[serde(default = "default_imap_port")]
    pub imap_port: u16,
    pub username: String,
    #[serde(default = "default_true")]
    pub use_tls: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub proxy: MailProxyConfig,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailAccountInput {
    pub id: Option<String>,
    pub label: String,
    pub imap_host: String,
    pub imap_port: Option<u16>,
    pub username: String,
    pub password: Option<String>,
    pub use_tls: Option<bool>,
    pub enabled: Option<bool>,
    pub proxy: Option<MailProxyInput>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MailAccountView {
    pub id: String,
    pub label: String,
    pub imap_host: String,
    pub imap_port: u16,
    pub username: String,
    pub use_tls: bool,
    pub enabled: bool,
    pub has_password: bool,
    pub proxy: MailProxyView,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OtpFilterRules {
    #[serde(default)]
    pub sender_allowlist: Vec<String>,
    #[serde(default)]
    pub custom_regexes: Vec<String>,
    #[serde(default = "default_true")]
    pub enable_builtin_fallback: bool,
}

impl Default for OtpFilterRules {
    fn default() -> Self {
        Self {
            sender_allowlist: Vec::new(),
            custom_regexes: Vec::new(),
            enable_builtin_fallback: true,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailWatcherConfig {
    #[serde(default)]
    pub accounts: Vec<MailAccountConfig>,
    #[serde(default)]
    pub rules: OtpFilterRules,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MailAccountStatus {
    pub account_id: String,
    /// `"stopped" | "connecting" | "listening" | "polling" | "error"`
    pub state: String,
    /// `"IDLE" | "POLL"` when active
    pub mode: Option<String>,
    pub last_error: Option<String>,
    /// `None` when no proxy is configured, otherwise `"unknown" | "ok" | "error"`
    pub proxy_state: Option<String>,
    pub proxy_error: Option<String>,
    pub updated_at: u64,
}

impl MailAccountStatus {
    pub fn stopped(account_id: &str, has_proxy: bool) -> Self {
        Self {
            account_id: account_id.to_string(),
            state: "stopped".to_string(),
            mode: None,
            last_error: None,
            proxy_state: has_proxy.then(|| "unknown".to_string()),
            proxy_error: None,
            updated_at: now_ms(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OtpReceivedEvent {
    pub id: String,
    pub account_id: String,
    pub account_label: String,
    pub sender_email: String,
    pub service: String,
    pub code: String,
    pub received_at: u64,
    pub expires_at: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestConnectionResult {
    pub ok: bool,
    pub supports_idle: bool,
    pub uid_next: Option<u32>,
    pub message: String,
    pub proxy_ok: Option<bool>,
    pub proxy_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SandboxTestResult {
    pub matched: bool,
    pub code: Option<String>,
    pub matched_by: String,
    pub service: String,
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn normalize_rules(rules: &OtpFilterRules) -> Result<OtpFilterRules, String> {
    let sender_allowlist: Vec<String> = rules
        .sender_allowlist
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    let mut custom_regexes = Vec::new();
    for raw in &rules.custom_regexes {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        regex::Regex::new(trimmed)
            .map_err(|e| format!("Invalid custom regex `{trimmed}`: {e}"))?;
        custom_regexes.push(trimmed.to_string());
    }

    Ok(OtpFilterRules {
        sender_allowlist,
        custom_regexes,
        enable_builtin_fallback: rules.enable_builtin_fallback,
    })
}

pub fn validate_account_fields(host: &str, port: u16, username: &str) -> Result<(), String> {
    if host.trim().is_empty() {
        return Err("IMAP host is required".to_string());
    }
    if host.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("IMAP host contains invalid whitespace".to_string());
    }
    if port == 0 {
        return Err("IMAP port must be between 1 and 65535".to_string());
    }
    if username.trim().is_empty() {
        return Err("Email username is required".to_string());
    }
    Ok(())
}

pub fn normalize_and_validate_proxy(
    input: Option<&MailProxyInput>,
    proxy_password: Option<&str>,
) -> Result<MailProxyConfig, String> {
    let Some(raw) = input else {
        return Ok(MailProxyConfig::default());
    };
    let proxy_type = raw.proxy_type.unwrap_or(ProxyType::None);
    if proxy_type == ProxyType::None {
        return Ok(MailProxyConfig::default());
    }

    let host = raw.host.as_deref().unwrap_or("").trim().to_string();
    if host.is_empty() {
        return Err("Proxy host is required when proxy is enabled".to_string());
    }
    if host.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("Proxy host contains invalid whitespace".to_string());
    }
    let port = raw.port.unwrap_or(match proxy_type {
        ProxyType::Http => 7890,
        ProxyType::Socks5 => 1080,
        ProxyType::None => 0,
    });
    if port == 0 {
        return Err("Proxy port must be between 1 and 65535".to_string());
    }

    let username = raw.username.as_deref().unwrap_or("").trim().to_string();
    if proxy_type == ProxyType::Socks5 {
        if username.len() > 255 {
            return Err("SOCKS5 proxy username exceeds 255 bytes".to_string());
        }
        if proxy_password.is_some_and(|p| p.len() > 255) {
            return Err("SOCKS5 proxy password exceeds 255 bytes".to_string());
        }
    }

    Ok(MailProxyConfig {
        proxy_type,
        host,
        port: Some(port),
        username,
    })
}

fn proxy_secret_key(account_id: &str) -> String {
    format!("{account_id}:proxy")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct EncryptedSecretEntry {
    nonce: String,
    ciphertext: String,
}

#[derive(Clone)]
pub struct MailWatcherConfigStore {
    path: PathBuf,
    secrets_path: PathBuf,
    key_path: PathBuf,
    file_lock: Arc<Mutex<()>>,
    secrets_lock: Arc<Mutex<()>>,
}

impl MailWatcherConfigStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join(MAIL_WATCHER_FILE),
            secrets_path: data_dir.join(MAIL_SECRETS_FILE),
            key_path: data_dir.join(MAIL_KEY_FILE),
            file_lock: Arc::new(Mutex::new(())),
            secrets_lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn save_mail_password(&self, account_id: &str, password: &str) -> anyhow::Result<()> {
        self.save_secret(account_id, password)
    }

    pub fn load_mail_password(&self, account_id: &str) -> anyhow::Result<Option<String>> {
        self.load_secret(account_id)
    }

    pub fn delete_mail_password(&self, account_id: &str) -> anyhow::Result<()> {
        self.delete_secret(account_id)
    }

    pub fn save_mail_proxy_password(&self, account_id: &str, password: &str) -> anyhow::Result<()> {
        self.save_secret(&proxy_secret_key(account_id), password)
    }

    pub fn load_mail_proxy_password(&self, account_id: &str) -> anyhow::Result<Option<String>> {
        self.load_secret(&proxy_secret_key(account_id))
    }

    pub fn delete_mail_proxy_password(&self, account_id: &str) -> anyhow::Result<()> {
        self.delete_secret(&proxy_secret_key(account_id))
    }

    fn save_secret(&self, key_id: &str, secret: &str) -> anyhow::Result<()> {
        let _guard = self
            .secrets_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let master = self.ensure_master_key_unlocked()?;
        let cipher = aes_cipher(&master)?;
        let mut nonce_bytes = [0u8; 12];
        OsRng.fill_bytes(&mut nonce_bytes);
        let ciphertext = cipher
            .encrypt(
                Nonce::from_slice(&nonce_bytes),
                Payload {
                    msg: secret.as_bytes(),
                    aad: key_id.as_bytes(),
                },
            )
            .map_err(|_| anyhow::anyhow!("failed to encrypt mail secret"))?;

        let mut map = self.read_secrets_unlocked();
        map.insert(
            key_id.to_string(),
            EncryptedSecretEntry {
                nonce: BASE64.encode(nonce_bytes),
                ciphertext: BASE64.encode(ciphertext),
            },
        );
        self.write_private_json_unlocked(&self.secrets_path, &map)
    }

    fn load_secret(&self, key_id: &str) -> anyhow::Result<Option<String>> {
        let _guard = self
            .secrets_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let map = self.read_secrets_unlocked();
        let Some(entry) = map.get(key_id) else {
            return Ok(None);
        };
        let Ok(master) = std::fs::read(&self.key_path) else {
            return Ok(None);
        };
        if master.len() != 32 {
            anyhow::bail!("invalid mail master key length");
        }
        let nonce_bytes = BASE64
            .decode(&entry.nonce)
            .context("decode encrypted secret nonce")?;
        let ciphertext = BASE64
            .decode(&entry.ciphertext)
            .context("decode encrypted secret ciphertext")?;
        if nonce_bytes.len() != 12 {
            anyhow::bail!("invalid encrypted secret nonce length");
        }
        let cipher = aes_cipher(&master)?;
        let plaintext = cipher
            .decrypt(
                Nonce::from_slice(&nonce_bytes),
                Payload {
                    msg: &ciphertext,
                    aad: key_id.as_bytes(),
                },
            )
            .map_err(|_| anyhow::anyhow!("failed to decrypt stored credential"))?;
        let text = String::from_utf8(plaintext).context("stored credential is not UTF-8")?;
        Ok(Some(text))
    }

    fn delete_secret(&self, key_id: &str) -> anyhow::Result<()> {
        let _guard = self
            .secrets_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !self.secrets_path.exists() {
            return Ok(());
        }
        let mut map = self.read_secrets_unlocked();
        if map.remove(key_id).is_some() {
            self.write_private_json_unlocked(&self.secrets_path, &map)?;
        }
        Ok(())
    }

    fn ensure_master_key_unlocked(&self) -> anyhow::Result<[u8; 32]> {
        if let Ok(existing) = std::fs::read(&self.key_path) {
            if existing.len() == 32 {
                let mut key = [0u8; 32];
                key.copy_from_slice(&existing);
                return Ok(key);
            }
        }
        let mut key = [0u8; 32];
        OsRng.fill_bytes(&mut key);
        write_private_bytes_atomic(&self.key_path, &key)?;
        Ok(key)
    }

    fn read_secrets_unlocked(&self) -> HashMap<String, EncryptedSecretEntry> {
        let Ok(raw) = std::fs::read_to_string(&self.secrets_path) else {
            return HashMap::new();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    fn write_private_json_unlocked<T: Serialize>(
        &self,
        target: &Path,
        value: &T,
    ) -> anyhow::Result<()> {
        let bytes = serde_json::to_vec_pretty(value)?;
        write_private_bytes_atomic(target, &bytes)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ()> {
        self.file_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn load(&self) -> MailWatcherConfig {
        let _guard = self.lock();
        self.read_unlocked()
    }

    #[cfg(test)]
    pub fn save(&self, config: &MailWatcherConfig) -> anyhow::Result<()> {
        let _guard = self.lock();
        self.write_unlocked(config)
    }

    pub fn update<F, R>(&self, f: F) -> anyhow::Result<R>
    where
        F: FnOnce(&mut MailWatcherConfig) -> anyhow::Result<R>,
    {
        let _guard = self.lock();
        let mut cfg = self.read_unlocked();
        let result = f(&mut cfg)?;
        self.write_unlocked(&cfg)?;
        Ok(result)
    }

    fn read_unlocked(&self) -> MailWatcherConfig {
        let Ok(raw) = std::fs::read_to_string(&self.path) else {
            return MailWatcherConfig::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    fn write_unlocked(&self, cfg: &MailWatcherConfig) -> anyhow::Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(cfg)?)
            .with_context(|| format!("write {}", tmp.display()))?;
        std::fs::rename(&tmp, &self.path)
            .with_context(|| format!("rename {}", self.path.display()))?;
        Ok(())
    }
}

fn aes_cipher(key: &[u8]) -> anyhow::Result<Aes256Gcm> {
    Aes256Gcm::new_from_slice(key).map_err(|_| anyhow::anyhow!("invalid AES-256-GCM key length"))
}

fn write_private_bytes_atomic(target: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = target.with_file_name(format!(
        "{}.tmp",
        target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("secret")
    ));
    std::fs::write(&tmp, bytes).with_context(|| format!("write {}", tmp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))
            .with_context(|| format!("chmod 0600 {}", tmp.display()))?;
    }
    std::fs::rename(&tmp, target).with_context(|| format!("rename {}", target.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn config_round_trips_on_disk() {
        let dir = TempDir::new().unwrap();
        let store = MailWatcherConfigStore::new(dir.path());

        let mut cfg = store.load();
        assert!(cfg.accounts.is_empty());
        assert!(cfg.rules.enable_builtin_fallback);

        cfg.accounts.push(MailAccountConfig {
            id: "acc-1".to_string(),
            label: "Work".to_string(),
            imap_host: "imap.example.com".to_string(),
            imap_port: 993,
            username: "me@example.com".to_string(),
            use_tls: true,
            enabled: true,
            proxy: MailProxyConfig {
                proxy_type: ProxyType::Http,
                host: "127.0.0.1".to_string(),
                port: Some(7890),
                username: "proxyuser".to_string(),
            },
        });
        cfg.rules.sender_allowlist = vec!["noreply@github.com".to_string()];
        store.save(&cfg).unwrap();

        let loaded = store.load();
        assert_eq!(loaded.accounts.len(), 1);
        assert_eq!(loaded.accounts[0].imap_host, "imap.example.com");
        assert_eq!(loaded.rules.sender_allowlist, vec!["noreply@github.com"]);
    }

    #[test]
    fn normalize_rules_rejects_bad_regex() {
        let bad = OtpFilterRules {
            sender_allowlist: vec!["  @github.com  ".to_string(), "".to_string()],
            custom_regexes: vec!["([unclosed".to_string()],
            enable_builtin_fallback: true,
        };
        assert!(normalize_rules(&bad).is_err());
    }

    #[test]
    fn normalize_and_validate_proxy_checks_required_fields_and_socks5_limits() {
        let missing_host = MailProxyInput {
            proxy_type: Some(ProxyType::Http),
            host: Some("  ".to_string()),
            port: Some(7890),
            ..Default::default()
        };
        assert!(normalize_and_validate_proxy(Some(&missing_host), None).is_err());

        let zero_port = MailProxyInput {
            proxy_type: Some(ProxyType::Socks5),
            host: Some("127.0.0.1".to_string()),
            port: Some(0),
            ..Default::default()
        };
        assert!(normalize_and_validate_proxy(Some(&zero_port), None).is_err());

        let valid_socks = MailProxyInput {
            proxy_type: Some(ProxyType::Socks5),
            host: Some(" 127.0.0.1 ".to_string()),
            port: Some(1080),
            username: Some(" user ".to_string()),
            ..Default::default()
        };
        let too_long_pw = "a".repeat(256);
        assert!(normalize_and_validate_proxy(Some(&valid_socks), Some(&too_long_pw)).is_err());

        let ok = normalize_and_validate_proxy(Some(&valid_socks), Some("pw")).unwrap();
        assert_eq!(ok.proxy_type, ProxyType::Socks5);
        assert_eq!(ok.host, "127.0.0.1");
        assert_eq!(ok.port, Some(1080));
        assert_eq!(ok.username, "user");

        let direct = MailProxyInput {
            proxy_type: Some(ProxyType::None),
            host: Some("127.0.0.1".to_string()),
            port: Some(7890),
            ..Default::default()
        };
        let direct_cfg = normalize_and_validate_proxy(Some(&direct), None).unwrap();
        assert_eq!(direct_cfg.proxy_type, ProxyType::None);
        assert!(direct_cfg.host.is_empty());
    }

    #[test]
    fn encrypted_secret_store_round_trips_and_cleans_up() {
        let dir = TempDir::new().unwrap();
        let store = MailWatcherConfigStore::new(dir.path());

        store.save_mail_password("acc-1", "s3cr3t-app-pw").unwrap();
        store
            .save_mail_proxy_password("acc-1", "proxy-pw-xyz")
            .unwrap();

        assert_eq!(
            store.load_mail_password("acc-1").unwrap().as_deref(),
            Some("s3cr3t-app-pw")
        );
        assert_eq!(
            store.load_mail_proxy_password("acc-1").unwrap().as_deref(),
            Some("proxy-pw-xyz")
        );

        let raw_secrets =
            std::fs::read_to_string(dir.path().join(MAIL_SECRETS_FILE)).unwrap();
        assert!(!raw_secrets.contains("s3cr3t-app-pw"));
        assert!(!raw_secrets.contains("proxy-pw-xyz"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let key_mode = std::fs::metadata(dir.path().join(MAIL_KEY_FILE))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            let sec_mode = std::fs::metadata(dir.path().join(MAIL_SECRETS_FILE))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(key_mode, 0o600);
            assert_eq!(sec_mode, 0o600);
        }

        // Cross-account read fails cleanly even with the same store.
        assert_eq!(store.load_mail_password("acc-2").unwrap(), None);

        store.delete_mail_password("acc-1").unwrap();
        store.delete_mail_proxy_password("acc-1").unwrap();
        assert_eq!(store.load_mail_password("acc-1").unwrap(), None);
        assert_eq!(store.load_mail_proxy_password("acc-1").unwrap(), None);
    }
}
