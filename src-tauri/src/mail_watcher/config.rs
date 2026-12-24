//! Persistent configuration and local encrypted credential storage for the
//! desktop multi-mailbox OTP watcher.

use std::collections::HashMap;
use std::io::Write;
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
#[cfg(any(target_os = "macos", test))]
const KEYCHAIN_SERVICE: &str = "com.dashbeam.mail-watcher";
#[cfg(windows)]
const MAIL_KEY_DPAPI_FILE: &str = ".mail-watcher.key.dpapi";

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
        regex::Regex::new(trimmed).map_err(|e| format!("Invalid custom regex `{trimmed}`: {e}"))?;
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

#[derive(Debug, Clone)]
enum MasterKeyBackendError {
    /// OS secure storage is unavailable or cannot interact (e.g. locked keychain,
    /// headless CI, unsigned dev build). Safe to warn and fall back to the 0o600
    /// private key file without overwriting existing keys.
    Unavailable(String),
    /// Stored key exists but is malformed, wrong length, or failed decryption.
    /// Must fail closed.
    Corrupted(String),
    /// Unexpected backend error. Must fail closed.
    Other(String),
}

impl std::fmt::Display for MasterKeyBackendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(msg) => write!(f, "master key backend unavailable: {msg}"),
            Self::Corrupted(msg) => write!(f, "stored master key is corrupted: {msg}"),
            Self::Other(msg) => write!(f, "master key backend error: {msg}"),
        }
    }
}

impl std::error::Error for MasterKeyBackendError {}

trait MasterKeyBackend: Send + Sync {
    fn load_key(&self) -> Result<Option<[u8; 32]>, MasterKeyBackendError>;
    fn store_key(&self, key: &[u8; 32]) -> Result<(), MasterKeyBackendError>;
}

#[cfg(any(target_os = "macos", test))]
fn canonicalize_best_effort(path: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return canon;
    }
    let mut missing_tail = Vec::new();
    let mut cursor = path;
    loop {
        if let Ok(canon) = std::fs::canonicalize(cursor) {
            let mut full = canon;
            for part in missing_tail.into_iter().rev() {
                full.push(part);
            }
            return full;
        }
        match (cursor.file_name(), cursor.parent()) {
            (Some(name), Some(parent)) if !parent.as_os_str().is_empty() => {
                missing_tail.push(name.to_os_string());
                cursor = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

#[cfg(any(target_os = "macos", test))]
fn keychain_account_key(data_dir: &Path) -> String {
    let canonical = canonicalize_best_effort(data_dir);
    format!("master-key:{}", canonical.to_string_lossy())
}

#[cfg(target_os = "macos")]
#[cfg_attr(test, allow(dead_code))]
mod macos_keychain {
    use std::path::Path;
    use std::ptr;

    use core_foundation::base::{CFGetTypeID, CFType, CFTypeRef, OSStatus, TCFType};
    use core_foundation::boolean::CFBoolean;
    use core_foundation::data::{CFData, CFDataRef};
    use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
    use core_foundation::string::{CFString, CFStringRef};

    use super::{keychain_account_key, MasterKeyBackend, MasterKeyBackendError, KEYCHAIN_SERVICE};

    const ERR_SEC_SUCCESS: OSStatus = 0;
    const ERR_SEC_WR_PERM: OSStatus = -61;
    const ERR_SEC_USER_CANCELED: OSStatus = -128;
    const ERR_SEC_NOT_AVAILABLE: OSStatus = -25291;
    const ERR_SEC_AUTH_FAILED: OSStatus = -25293;
    const ERR_SEC_NO_SUCH_KEYCHAIN: OSStatus = -25294;
    const ERR_SEC_DUPLICATE_ITEM: OSStatus = -25299;
    const ERR_SEC_ITEM_NOT_FOUND: OSStatus = -25300;
    const ERR_SEC_INTERACTION_NOT_ALLOWED: OSStatus = -25308;
    const ERR_SEC_MISSING_ENTITLEMENT: OSStatus = -34018;

    #[link(name = "Security", kind = "framework")]
    extern "C" {
        static kSecClass: CFStringRef;
        static kSecClassGenericPassword: CFStringRef;
        static kSecAttrService: CFStringRef;
        static kSecAttrAccount: CFStringRef;
        static kSecAttrAccessible: CFStringRef;
        static kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly: CFStringRef;
        static kSecValueData: CFStringRef;
        static kSecReturnData: CFStringRef;
        static kSecMatchLimit: CFStringRef;
        static kSecMatchLimitOne: CFStringRef;

        fn SecItemCopyMatching(query: CFDictionaryRef, result: *mut CFTypeRef) -> OSStatus;
        fn SecItemAdd(attributes: CFDictionaryRef, result: *mut CFTypeRef) -> OSStatus;
        fn SecItemUpdate(query: CFDictionaryRef, attributes_to_update: CFDictionaryRef)
            -> OSStatus;
    }

    pub(super) fn is_unavailable_status(status: OSStatus) -> bool {
        matches!(
            status,
            ERR_SEC_INTERACTION_NOT_ALLOWED
                | ERR_SEC_NOT_AVAILABLE
                | ERR_SEC_AUTH_FAILED
                | ERR_SEC_NO_SUCH_KEYCHAIN
                | ERR_SEC_USER_CANCELED
                | ERR_SEC_MISSING_ENTITLEMENT
                | ERR_SEC_WR_PERM
        )
    }

    fn map_osstatus(op: &str, status: OSStatus) -> MasterKeyBackendError {
        let msg = format!("macOS Keychain {op} failed (OSStatus {status})");
        if is_unavailable_status(status) {
            MasterKeyBackendError::Unavailable(msg)
        } else {
            MasterKeyBackendError::Other(msg)
        }
    }

    unsafe fn cf_str(raw: CFStringRef) -> CFString {
        CFString::wrap_under_get_rule(raw)
    }

    pub(super) struct MacOsKeychainBackend {
        account: String,
    }

    impl MacOsKeychainBackend {
        pub(super) fn new(data_dir: &Path) -> Self {
            Self {
                account: keychain_account_key(data_dir),
            }
        }
    }

    impl MasterKeyBackend for MacOsKeychainBackend {
        fn load_key(&self) -> Result<Option<[u8; 32]>, MasterKeyBackendError> {
            unsafe {
                let pairs: Vec<(CFString, CFType)> = vec![
                    (
                        cf_str(kSecClass),
                        cf_str(kSecClassGenericPassword).as_CFType(),
                    ),
                    (
                        cf_str(kSecAttrService),
                        CFString::new(KEYCHAIN_SERVICE).as_CFType(),
                    ),
                    (
                        cf_str(kSecAttrAccount),
                        CFString::new(&self.account).as_CFType(),
                    ),
                    (cf_str(kSecReturnData), CFBoolean::true_value().as_CFType()),
                    (
                        cf_str(kSecMatchLimit),
                        cf_str(kSecMatchLimitOne).as_CFType(),
                    ),
                ];
                let query = CFDictionary::from_CFType_pairs(&pairs);
                let mut result: CFTypeRef = ptr::null();
                let status = SecItemCopyMatching(query.as_concrete_TypeRef(), &mut result);

                if status == ERR_SEC_ITEM_NOT_FOUND {
                    return Ok(None);
                }
                if status != ERR_SEC_SUCCESS {
                    if !result.is_null() {
                        let _ = CFType::wrap_under_create_rule(result);
                    }
                    return Err(map_osstatus("SecItemCopyMatching", status));
                }
                if result.is_null() {
                    return Err(MasterKeyBackendError::Corrupted(
                        "macOS Keychain returned null data".to_string(),
                    ));
                }
                if CFGetTypeID(result) != CFData::type_id() {
                    let _ = CFType::wrap_under_create_rule(result);
                    return Err(MasterKeyBackendError::Corrupted(
                        "macOS Keychain entry is not CFData".to_string(),
                    ));
                }
                let data = CFData::wrap_under_create_rule(result as CFDataRef);
                let bytes = data.bytes();
                if bytes.len() != 32 {
                    return Err(MasterKeyBackendError::Corrupted(format!(
                        "macOS Keychain master key has invalid length {} (expected 32)",
                        bytes.len()
                    )));
                }
                let mut key = [0u8; 32];
                key.copy_from_slice(bytes);
                Ok(Some(key))
            }
        }

        fn store_key(&self, key: &[u8; 32]) -> Result<(), MasterKeyBackendError> {
            unsafe {
                let add_pairs: Vec<(CFString, CFType)> = vec![
                    (
                        cf_str(kSecClass),
                        cf_str(kSecClassGenericPassword).as_CFType(),
                    ),
                    (
                        cf_str(kSecAttrService),
                        CFString::new(KEYCHAIN_SERVICE).as_CFType(),
                    ),
                    (
                        cf_str(kSecAttrAccount),
                        CFString::new(&self.account).as_CFType(),
                    ),
                    (
                        cf_str(kSecAttrAccessible),
                        cf_str(kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly).as_CFType(),
                    ),
                    (cf_str(kSecValueData), CFData::from_buffer(key).as_CFType()),
                ];
                let attrs = CFDictionary::from_CFType_pairs(&add_pairs);
                let status = SecItemAdd(attrs.as_concrete_TypeRef(), ptr::null_mut());
                if status == ERR_SEC_SUCCESS {
                    return Ok(());
                }
                if status == ERR_SEC_DUPLICATE_ITEM {
                    let query_pairs: Vec<(CFString, CFType)> = vec![
                        (
                            cf_str(kSecClass),
                            cf_str(kSecClassGenericPassword).as_CFType(),
                        ),
                        (
                            cf_str(kSecAttrService),
                            CFString::new(KEYCHAIN_SERVICE).as_CFType(),
                        ),
                        (
                            cf_str(kSecAttrAccount),
                            CFString::new(&self.account).as_CFType(),
                        ),
                    ];
                    let update_pairs: Vec<(CFString, CFType)> =
                        vec![(cf_str(kSecValueData), CFData::from_buffer(key).as_CFType())];
                    let query = CFDictionary::from_CFType_pairs(&query_pairs);
                    let update = CFDictionary::from_CFType_pairs(&update_pairs);
                    let update_status =
                        SecItemUpdate(query.as_concrete_TypeRef(), update.as_concrete_TypeRef());
                    if update_status == ERR_SEC_SUCCESS {
                        return Ok(());
                    }
                    return Err(map_osstatus("SecItemUpdate", update_status));
                }
                Err(map_osstatus("SecItemAdd", status))
            }
        }
    }
}

#[cfg(windows)]
#[cfg_attr(test, allow(dead_code))]
mod windows_dpapi {
    use std::ffi::c_void;
    use std::path::{Path, PathBuf};
    use std::ptr;

    use super::{
        write_private_bytes_atomic, MasterKeyBackend, MasterKeyBackendError, MAIL_KEY_DPAPI_FILE,
    };

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;

    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(
            p_data_in: *const DataBlob,
            sz_data_descr: *const u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut c_void,
            p_prompt_struct: *mut c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;

        fn CryptUnprotectData(
            p_data_in: *const DataBlob,
            ppsz_data_descr: *mut *mut u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut c_void,
            p_prompt_struct: *mut c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(h_mem: *mut c_void) -> *mut c_void;
    }

    struct LocalFreeGuard(*mut c_void);

    impl Drop for LocalFreeGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    LocalFree(self.0);
                }
            }
        }
    }

    fn dpapi_protect(key: &[u8; 32]) -> Result<Vec<u8>, MasterKeyBackendError> {
        let mut input = *key;
        let in_blob = DataBlob {
            cb_data: input.len() as u32,
            pb_data: input.as_mut_ptr(),
        };
        let mut out_blob = DataBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };
        let ok = unsafe {
            CryptProtectData(
                &in_blob,
                ptr::null(),
                ptr::null(),
                ptr::null_mut(),
                ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };
        if ok == 0 {
            return Err(MasterKeyBackendError::Other(format!(
                "DPAPI CryptProtectData failed: {}",
                std::io::Error::last_os_error()
            )));
        }
        let _guard = LocalFreeGuard(out_blob.pb_data as *mut c_void);
        if out_blob.pb_data.is_null() || out_blob.cb_data == 0 {
            return Err(MasterKeyBackendError::Other(
                "DPAPI CryptProtectData returned empty buffer".to_string(),
            ));
        }
        let slice =
            unsafe { std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize) };
        Ok(slice.to_vec())
    }

    fn dpapi_unprotect(blob: &[u8]) -> Result<[u8; 32], MasterKeyBackendError> {
        let mut input = blob.to_vec();
        let cb_data = u32::try_from(input.len()).map_err(|_| {
            MasterKeyBackendError::Corrupted("DPAPI key blob exceeds maximum size".to_string())
        })?;
        let in_blob = DataBlob {
            cb_data,
            pb_data: input.as_mut_ptr(),
        };
        let mut out_blob = DataBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };
        let ok = unsafe {
            CryptUnprotectData(
                &in_blob,
                ptr::null_mut(),
                ptr::null(),
                ptr::null_mut(),
                ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };
        if ok == 0 {
            return Err(MasterKeyBackendError::Corrupted(format!(
                "DPAPI CryptUnprotectData failed: {}",
                std::io::Error::last_os_error()
            )));
        }
        let _guard = LocalFreeGuard(out_blob.pb_data as *mut c_void);
        if out_blob.pb_data.is_null() || out_blob.cb_data != 32 {
            return Err(MasterKeyBackendError::Corrupted(format!(
                "DPAPI master key has invalid length {} (expected 32)",
                out_blob.cb_data
            )));
        }
        let slice =
            unsafe { std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize) };
        let mut key = [0u8; 32];
        key.copy_from_slice(slice);
        Ok(key)
    }

    pub(super) struct WindowsDpapiBackend {
        dpapi_path: PathBuf,
    }

    impl WindowsDpapiBackend {
        pub(super) fn new(data_dir: &Path) -> Self {
            Self {
                dpapi_path: data_dir.join(MAIL_KEY_DPAPI_FILE),
            }
        }
    }

    impl MasterKeyBackend for WindowsDpapiBackend {
        fn load_key(&self) -> Result<Option<[u8; 32]>, MasterKeyBackendError> {
            match std::fs::read(&self.dpapi_path) {
                Ok(blob) => dpapi_unprotect(&blob).map(Some),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(err) => Err(MasterKeyBackendError::Other(format!(
                    "read DPAPI master key {}: {err}",
                    self.dpapi_path.display()
                ))),
            }
        }

        fn store_key(&self, key: &[u8; 32]) -> Result<(), MasterKeyBackendError> {
            let blob = dpapi_protect(key)?;
            write_private_bytes_atomic(&self.dpapi_path, &blob)
                .map_err(|err| MasterKeyBackendError::Other(err.to_string()))
        }
    }
}

fn default_master_key_backend(data_dir: &Path) -> Option<Arc<dyn MasterKeyBackend>> {
    #[cfg(all(target_os = "macos", not(test)))]
    {
        Some(Arc::new(macos_keychain::MacOsKeychainBackend::new(
            data_dir,
        )))
    }
    #[cfg(all(windows, not(test)))]
    {
        Some(Arc::new(windows_dpapi::WindowsDpapiBackend::new(data_dir)))
    }
    #[cfg(any(test, not(any(target_os = "macos", windows))))]
    {
        let _ = data_dir;
        None
    }
}

fn read_key_file(path: &Path) -> anyhow::Result<Option<[u8; 32]>> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(err)
                .with_context(|| format!("read mail master key file {}", path.display()));
        }
    };
    if bytes.len() != 32 {
        anyhow::bail!(
            "invalid mail master key length in {} ({} bytes, expected 32)",
            path.display(),
            bytes.len()
        );
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(&bytes);
    Ok(Some(key))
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
    key_backend: Option<Arc<dyn MasterKeyBackend>>,
    file_lock: Arc<Mutex<()>>,
    secrets_lock: Arc<Mutex<()>>,
}

impl MailWatcherConfigStore {
    pub fn new(data_dir: &Path) -> Self {
        Self::with_optional_key_backend(data_dir, default_master_key_backend(data_dir))
    }

    fn with_optional_key_backend(
        data_dir: &Path,
        key_backend: Option<Arc<dyn MasterKeyBackend>>,
    ) -> Self {
        Self {
            path: data_dir.join(MAIL_WATCHER_FILE),
            secrets_path: data_dir.join(MAIL_SECRETS_FILE),
            key_path: data_dir.join(MAIL_KEY_FILE),
            key_backend,
            file_lock: Arc::new(Mutex::new(())),
            secrets_lock: Arc::new(Mutex::new(())),
        }
    }

    #[cfg(test)]
    fn with_key_backend(data_dir: &Path, backend: Arc<dyn MasterKeyBackend>) -> Self {
        Self::with_optional_key_backend(data_dir, Some(backend))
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
        let mut map = self.read_secrets_unlocked()?;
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
        let map = self.read_secrets_unlocked()?;
        let Some(entry) = map.get(key_id) else {
            return Ok(None);
        };
        let master = self.load_existing_master_key_unlocked()?;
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
        let mut map = self.read_secrets_unlocked()?;
        if map.remove(key_id).is_some() {
            self.write_private_json_unlocked(&self.secrets_path, &map)?;
        }
        Ok(())
    }

    /// Migrates a legacy plaintext `.mail-watcher.key` into the OS secure backend.
    /// The legacy file is removed ONLY after the stored copy reads back identically.
    fn try_migrate_legacy_key_unlocked(&self, backend: &dyn MasterKeyBackend, legacy: &[u8; 32]) {
        match backend.store_key(legacy) {
            Ok(()) => {}
            Err(MasterKeyBackendError::Unavailable(reason)) => {
                tracing::warn!(
                    target: "dashbeam::_events::mail_watcher::keychain_unavailable",
                    reason = %reason,
                    "OS secure key storage unavailable during legacy key migration; retaining private key file"
                );
                return;
            }
            Err(err) => {
                tracing::warn!(
                    target: "dashbeam::_events::mail_watcher::key_migration_failed",
                    error = %err,
                    "failed to store legacy master key in OS secure storage; retaining private key file"
                );
                return;
            }
        }

        match backend.load_key() {
            Ok(Some(verified)) if verified == *legacy => {
                if let Err(err) = std::fs::remove_file(&self.key_path) {
                    tracing::warn!(
                        target: "dashbeam::_events::mail_watcher::key_migration_cleanup_failed",
                        error = %err,
                        "migrated master key verified but failed to remove legacy plaintext key file"
                    );
                } else {
                    tracing::info!(
                        target: "dashbeam::_events::mail_watcher::key_migrated",
                        "migrated legacy mail master key into OS secure storage"
                    );
                }
            }
            Ok(Some(_)) => {
                tracing::warn!(
                    target: "dashbeam::_events::mail_watcher::key_migration_mismatch",
                    "stored master key read-back did not match legacy key; retaining legacy key file"
                );
            }
            Ok(None) => {
                tracing::warn!(
                    target: "dashbeam::_events::mail_watcher::key_migration_missing",
                    "stored master key could not be read back after migration; retaining legacy key file"
                );
            }
            Err(err) => {
                tracing::warn!(
                    target: "dashbeam::_events::mail_watcher::key_migration_verify_failed",
                    error = %err,
                    "failed to verify migrated master key in OS secure storage; retaining legacy key file"
                );
            }
        }
    }

    /// Loads an existing master key without ever generating a new one.
    /// Fails closed if the key is missing or corrupted.
    fn load_existing_master_key_unlocked(&self) -> anyhow::Result<[u8; 32]> {
        let mut backend_unavailable = false;
        if let Some(backend) = self.key_backend.as_deref() {
            match backend.load_key() {
                Ok(Some(key)) => return Ok(key),
                Ok(None) => {}
                Err(MasterKeyBackendError::Unavailable(reason)) => {
                    tracing::warn!(
                        target: "dashbeam::_events::mail_watcher::keychain_unavailable",
                        reason = %reason,
                        "OS secure key storage unavailable; falling back to private key file"
                    );
                    backend_unavailable = true;
                }
                Err(err) => return Err(anyhow::Error::new(err)),
            }
        }

        if let Some(legacy_key) = read_key_file(&self.key_path)? {
            if let (Some(backend), false) = (self.key_backend.as_deref(), backend_unavailable) {
                self.try_migrate_legacy_key_unlocked(backend, &legacy_key);
            }
            return Ok(legacy_key);
        }

        anyhow::bail!(
            "mail master key is missing while encrypted secrets exist at {}",
            self.secrets_path.display()
        )
    }

    /// Ensures a master key exists for saving secrets.
    /// Fails closed if any existing key or secrets file is corrupted, or if
    /// `mail-watcher.secrets.json` already exists without a master key.
    fn ensure_master_key_unlocked(&self) -> anyhow::Result<[u8; 32]> {
        let mut backend_unavailable = false;
        if let Some(backend) = self.key_backend.as_deref() {
            match backend.load_key() {
                Ok(Some(key)) => return Ok(key),
                Ok(None) => {}
                Err(MasterKeyBackendError::Unavailable(reason)) => {
                    tracing::warn!(
                        target: "dashbeam::_events::mail_watcher::keychain_unavailable",
                        reason = %reason,
                        "OS secure key storage unavailable; falling back to private key file"
                    );
                    backend_unavailable = true;
                }
                Err(err) => return Err(anyhow::Error::new(err)),
            }
        }

        if let Some(legacy_key) = read_key_file(&self.key_path)? {
            if let (Some(backend), false) = (self.key_backend.as_deref(), backend_unavailable) {
                self.try_migrate_legacy_key_unlocked(backend, &legacy_key);
            }
            return Ok(legacy_key);
        }

        // Fail closed: never generate a new master key if an encrypted secrets file
        // already exists on disk, because doing so would orphan/overwrite existing credentials.
        let secrets_exist = self.secrets_path.try_exists().with_context(|| {
            format!(
                "stat encrypted mail secrets {}",
                self.secrets_path.display()
            )
        })?;
        if secrets_exist {
            anyhow::bail!(
                "encrypted mail secrets exist at {} but master key is missing; refusing to regenerate master key",
                self.secrets_path.display()
            );
        }

        let mut key = [0u8; 32];
        OsRng.fill_bytes(&mut key);

        if let (Some(backend), false) = (self.key_backend.as_deref(), backend_unavailable) {
            match backend.store_key(&key) {
                Ok(()) => return Ok(key),
                Err(MasterKeyBackendError::Unavailable(reason)) => {
                    tracing::warn!(
                        target: "dashbeam::_events::mail_watcher::keychain_unavailable",
                        reason = %reason,
                        "OS secure key storage unavailable on write; falling back to 0600 private key file"
                    );
                }
                Err(err) => return Err(anyhow::Error::new(err)),
            }
        }

        write_private_bytes_atomic(&self.key_path, &key)?;
        Ok(key)
    }

    fn read_secrets_unlocked(&self) -> anyhow::Result<HashMap<String, EncryptedSecretEntry>> {
        let raw = match std::fs::read_to_string(&self.secrets_path) {
            Ok(raw) => raw,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(HashMap::new()),
            Err(err) => {
                return Err(err).with_context(|| {
                    format!(
                        "read encrypted mail secrets {}",
                        self.secrets_path.display()
                    )
                });
            }
        };
        serde_json::from_str(&raw).with_context(|| {
            format!(
                "parse encrypted mail secrets {}; refusing to ignore corrupted secrets file",
                self.secrets_path.display()
            )
        })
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
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("secret");
    let tmp = target.with_file_name(format!("{file_name}.tmp.{}", uuid::Uuid::new_v4().simple()));

    let write_res: anyhow::Result<()> = (|| {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts
            .open(&tmp)
            .with_context(|| format!("create private temp file {}", tmp.display()))?;
        file.write_all(bytes)
            .with_context(|| format!("write {}", tmp.display()))?;
        file.sync_all()
            .with_context(|| format!("sync {}", tmp.display()))?;
        drop(file);
        std::fs::rename(&tmp, target).with_context(|| format!("rename {}", target.display()))?;
        Ok(())
    })();

    if write_res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    write_res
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

        let raw_secrets = std::fs::read_to_string(dir.path().join(MAIL_SECRETS_FILE)).unwrap();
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

    #[derive(Default)]
    struct MockKeyBackendState {
        key: Option<[u8; 32]>,
        unavailable_on_load: bool,
        unavailable_on_store: bool,
        corrupt_readback: bool,
        corrupted_error: bool,
        store_calls: usize,
        load_calls: usize,
    }

    #[derive(Clone, Default)]
    struct MockKeyBackend {
        state: Arc<Mutex<MockKeyBackendState>>,
    }

    impl MockKeyBackend {
        fn new() -> Self {
            Self::default()
        }

        fn unavailable() -> Self {
            Self {
                state: Arc::new(Mutex::new(MockKeyBackendState {
                    unavailable_on_load: true,
                    unavailable_on_store: true,
                    ..Default::default()
                })),
            }
        }

        fn stored_key(&self) -> Option<[u8; 32]> {
            self.state.lock().unwrap().key
        }
    }

    impl MasterKeyBackend for MockKeyBackend {
        fn load_key(&self) -> Result<Option<[u8; 32]>, MasterKeyBackendError> {
            let mut st = self.state.lock().unwrap();
            st.load_calls += 1;
            if st.corrupted_error {
                return Err(MasterKeyBackendError::Corrupted(
                    "simulated corrupted keychain entry".to_string(),
                ));
            }
            if st.unavailable_on_load {
                return Err(MasterKeyBackendError::Unavailable(
                    "simulated interaction not allowed".to_string(),
                ));
            }
            if st.corrupt_readback {
                return Ok(st.key.map(|mut k| {
                    k[0] ^= 0xFF;
                    k
                }));
            }
            Ok(st.key)
        }

        fn store_key(&self, key: &[u8; 32]) -> Result<(), MasterKeyBackendError> {
            let mut st = self.state.lock().unwrap();
            st.store_calls += 1;
            if st.unavailable_on_store {
                return Err(MasterKeyBackendError::Unavailable(
                    "simulated keychain locked".to_string(),
                ));
            }
            st.key = Some(*key);
            Ok(())
        }
    }

    #[test]
    fn mock_master_key_backend_round_trips_without_plaintext_key_file() {
        let dir = TempDir::new().unwrap();
        let backend = Arc::new(MockKeyBackend::new());
        let store = MailWatcherConfigStore::with_key_backend(dir.path(), backend.clone());

        store.save_mail_password("acc-1", "keychain-pw-1").unwrap();
        store
            .save_mail_proxy_password("acc-1", "proxy-secret-1")
            .unwrap();

        assert!(backend.stored_key().is_some());
        assert!(
            !dir.path().join(MAIL_KEY_FILE).exists(),
            "plaintext key file should not be created when secure backend succeeds"
        );
        assert_eq!(
            store.load_mail_password("acc-1").unwrap().as_deref(),
            Some("keychain-pw-1")
        );
        assert_eq!(
            store.load_mail_proxy_password("acc-1").unwrap().as_deref(),
            Some("proxy-secret-1")
        );
    }

    #[test]
    fn legacy_plaintext_key_migrates_transparently_and_removes_legacy_file_after_verify() {
        let dir = TempDir::new().unwrap();
        // Create secrets using legacy plaintext key file (no OS backend).
        let legacy_store = MailWatcherConfigStore::new(dir.path());
        legacy_store
            .save_mail_password("acc-legacy", "legacy-secret-pw")
            .unwrap();
        let legacy_key_bytes = std::fs::read(dir.path().join(MAIL_KEY_FILE)).unwrap();
        assert_eq!(legacy_key_bytes.len(), 32);

        // Open same directory with secure backend: load should migrate, verify, and delete legacy file.
        let backend = Arc::new(MockKeyBackend::new());
        let migrated_store = MailWatcherConfigStore::with_key_backend(dir.path(), backend.clone());

        assert_eq!(
            migrated_store
                .load_mail_password("acc-legacy")
                .unwrap()
                .as_deref(),
            Some("legacy-secret-pw")
        );
        assert_eq!(
            backend.stored_key().as_ref().map(|k| k.as_slice()),
            Some(legacy_key_bytes.as_slice())
        );
        assert!(
            !dir.path().join(MAIL_KEY_FILE).exists(),
            "legacy plaintext key file must be removed after verified migration"
        );

        // Subsequent reads/writes continue using the migrated key in the backend.
        migrated_store
            .save_mail_password("acc-2", "second-secret")
            .unwrap();
        assert_eq!(
            migrated_store
                .load_mail_password("acc-2")
                .unwrap()
                .as_deref(),
            Some("second-secret")
        );
        assert!(!dir.path().join(MAIL_KEY_FILE).exists());
    }

    #[test]
    fn legacy_key_file_is_retained_if_migration_readback_verification_fails() {
        let dir = TempDir::new().unwrap();
        let legacy_store = MailWatcherConfigStore::new(dir.path());
        legacy_store
            .save_mail_password("acc-1", "must-not-lose")
            .unwrap();
        assert!(dir.path().join(MAIL_KEY_FILE).exists());

        let backend = Arc::new(MockKeyBackend::new());
        backend.state.lock().unwrap().corrupt_readback = true;
        // First load_key returns Ok(None) (no key stored yet), store succeeds,
        // then verification load_key returns corrupted bytes -> must NOT delete legacy file.
        let store = MailWatcherConfigStore::with_key_backend(dir.path(), backend);
        assert_eq!(
            store.load_mail_password("acc-1").unwrap().as_deref(),
            Some("must-not-lose")
        );
        assert!(
            dir.path().join(MAIL_KEY_FILE).exists(),
            "legacy key file must remain on disk when read-back verification fails"
        );
    }

    #[test]
    fn unavailable_keychain_falls_back_to_0600_file_without_overwriting_existing_key() {
        let dir = TempDir::new().unwrap();
        let backend = Arc::new(MockKeyBackend::unavailable());
        let store = MailWatcherConfigStore::with_key_backend(dir.path(), backend);

        store.save_mail_password("acc-1", "fallback-pw-1").unwrap();
        let key_path = dir.path().join(MAIL_KEY_FILE);
        assert!(key_path.exists());
        let initial_key = std::fs::read(&key_path).unwrap();
        assert_eq!(initial_key.len(), 32);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&key_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Saving another secret must reuse the existing fallback key, not overwrite it.
        store.save_mail_password("acc-2", "fallback-pw-2").unwrap();
        assert_eq!(std::fs::read(&key_path).unwrap(), initial_key);
        assert_eq!(
            store.load_mail_password("acc-1").unwrap().as_deref(),
            Some("fallback-pw-1")
        );
        assert_eq!(
            store.load_mail_password("acc-2").unwrap().as_deref(),
            Some("fallback-pw-2")
        );
    }

    #[test]
    fn fail_closed_on_corrupted_secrets_file() {
        let dir = TempDir::new().unwrap();
        let store = MailWatcherConfigStore::new(dir.path());
        store.save_mail_password("acc-1", "good-pw").unwrap();

        let secrets_path = dir.path().join(MAIL_SECRETS_FILE);
        std::fs::write(&secrets_path, "{ not valid json").unwrap();

        assert!(store.load_mail_password("acc-1").is_err());
        assert!(store.save_mail_password("acc-2", "new-pw").is_err());
        assert!(store.delete_mail_password("acc-1").is_err());
        // Corrupted file must NOT have been wiped or overwritten.
        assert_eq!(
            std::fs::read_to_string(&secrets_path).unwrap(),
            "{ not valid json"
        );
    }

    #[test]
    fn fail_closed_when_secrets_exist_without_master_key() {
        let dir = TempDir::new().unwrap();
        let store = MailWatcherConfigStore::new(dir.path());
        store.save_mail_password("acc-1", "existing-pw").unwrap();

        // Remove the master key while leaving mail-watcher.secrets.json on disk.
        std::fs::remove_file(dir.path().join(MAIL_KEY_FILE)).unwrap();

        assert!(
            store.load_mail_password("acc-1").is_err(),
            "loading secret without master key must fail closed"
        );
        assert!(
            store.save_mail_password("acc-2", "new-pw").is_err(),
            "saving secret when secrets file exists without master key must fail closed"
        );
        assert!(
            !dir.path().join(MAIL_KEY_FILE).exists(),
            "must never silently regenerate master key when secrets file already exists"
        );
    }

    #[test]
    fn fail_closed_when_master_key_file_or_backend_entry_is_corrupted() {
        let dir = TempDir::new().unwrap();
        let store = MailWatcherConfigStore::new(dir.path());
        std::fs::write(dir.path().join(MAIL_KEY_FILE), b"too-short-key").unwrap();

        assert!(store.save_mail_password("acc-1", "pw").is_err());
        assert_eq!(
            std::fs::read(dir.path().join(MAIL_KEY_FILE)).unwrap(),
            b"too-short-key"
        );

        let dir2 = TempDir::new().unwrap();
        let backend = Arc::new(MockKeyBackend::new());
        backend.state.lock().unwrap().corrupted_error = true;
        let store2 = MailWatcherConfigStore::with_key_backend(dir2.path(), backend);
        assert!(store2.save_mail_password("acc-1", "pw").is_err());
    }

    #[test]
    fn write_private_bytes_atomic_sets_0600_and_leaves_no_temp_files() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("secret.bin");

        write_private_bytes_atomic(&target, b"first-payload").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"first-payload");

        write_private_bytes_atomic(&target, b"second-payload").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"second-payload");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let entries: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["secret.bin"]);
    }

    #[test]
    fn keychain_account_key_is_distinct_per_directory_and_stable() {
        let dir_a = TempDir::new().unwrap();
        let dir_b = TempDir::new().unwrap();
        let key_a1 = keychain_account_key(dir_a.path());
        let key_a2 = keychain_account_key(dir_a.path());
        let key_b = keychain_account_key(dir_b.path());
        assert_eq!(key_a1, key_a2);
        assert_ne!(key_a1, key_b);
        assert!(key_a1.starts_with("master-key:"));
        assert_eq!(KEYCHAIN_SERVICE, "com.dashbeam.mail-watcher");

        // Non-existent nested child resolves identically before and after creation.
        let nested = dir_a.path().join("profile-1");
        let before = keychain_account_key(&nested);
        std::fs::create_dir_all(&nested).unwrap();
        let after = keychain_account_key(&nested);
        assert_eq!(before, after);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_keychain_unavailable_status_classification() {
        assert!(macos_keychain::is_unavailable_status(-25308)); // errSecInteractionNotAllowed
        assert!(macos_keychain::is_unavailable_status(-25294)); // errSecNoSuchKeychain
        assert!(macos_keychain::is_unavailable_status(-25291)); // errSecNotAvailable
        assert!(macos_keychain::is_unavailable_status(-34018)); // errSecMissingEntitlement
        assert!(!macos_keychain::is_unavailable_status(0)); // errSecSuccess
        assert!(!macos_keychain::is_unavailable_status(-25300)); // errSecItemNotFound
    }
}
