//! Desktop and Android multi-mailbox OTP watcher coordinator.

pub mod config;
pub mod extractor;
pub mod imap_client;
pub mod proxy;

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, RwLock};

use tauri::{AppHandle, Emitter};
use tokio::sync::{watch, Mutex};
use tokio::task::JoinHandle;

use config::{
    normalize_and_validate_proxy, normalize_rules, validate_account_fields, MailAccountConfig,
    MailAccountInput, MailAccountStatus, MailAccountView, MailProxyView, MailWatcherConfigStore,
    OtpFilterRules, ProxyType, SandboxTestResult, TestConnectionResult,
};
use extractor::{extract_otp, infer_service};

struct AccountTask {
    shutdown_tx: watch::Sender<bool>,
    handle: JoinHandle<()>,
}

pub struct MailWatcherManager {
    store: MailWatcherConfigStore,
    rules_tx: watch::Sender<OtpFilterRules>,
    tasks: Mutex<HashMap<String, AccountTask>>,
    statuses: Arc<RwLock<HashMap<String, MailAccountStatus>>>,
}

impl MailWatcherManager {
    pub fn new(data_dir: &Path) -> Self {
        let store = MailWatcherConfigStore::new(data_dir);
        let initial = store.load();
        let (rules_tx, _) = watch::channel(initial.rules);
        Self {
            store,
            rules_tx,
            tasks: Mutex::new(HashMap::new()),
            statuses: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    fn build_account_view(&self, acc: MailAccountConfig) -> MailAccountView {
        let has_password = self
            .store
            .load_mail_password(&acc.id)
            .ok()
            .flatten()
            .is_some_and(|pw| !pw.is_empty());
        let proxy_has_password = acc.proxy.is_enabled()
            && self
                .store
                .load_mail_proxy_password(&acc.id)
                .ok()
                .flatten()
                .is_some_and(|pw| !pw.is_empty());
        MailAccountView {
            id: acc.id,
            label: acc.label,
            imap_host: acc.imap_host,
            imap_port: acc.imap_port,
            username: acc.username,
            use_tls: acc.use_tls,
            enabled: acc.enabled,
            has_password,
            proxy: MailProxyView {
                proxy_type: acc.proxy.proxy_type,
                host: acc.proxy.host,
                port: acc.proxy.port,
                username: acc.proxy.username,
                has_password: proxy_has_password,
            },
        }
    }

    pub fn list_accounts(&self) -> Vec<MailAccountView> {
        let cfg = self.store.load();
        cfg.accounts
            .into_iter()
            .map(|acc| self.build_account_view(acc))
            .collect()
    }

    #[allow(dead_code)]
    pub fn has_enabled_accounts(&self) -> bool {
        self.store.load().accounts.iter().any(|acc| acc.enabled)
    }

    pub fn get_rules(&self) -> OtpFilterRules {
        self.store.load().rules
    }

    pub fn save_rules(&self, rules: OtpFilterRules) -> Result<OtpFilterRules, String> {
        let normalized = normalize_rules(&rules)?;
        self.store
            .update(|cfg| {
                cfg.rules = normalized.clone();
                Ok(())
            })
            .map_err(|e| format!("Failed to save mail rules: {e}"))?;
        let _ = self.rules_tx.send(normalized.clone());
        Ok(normalized)
    }

    pub fn test_rules_sandbox(
        &self,
        sender: &str,
        body: &str,
        rules_override: Option<OtpFilterRules>,
    ) -> Result<SandboxTestResult, String> {
        let rules = match rules_override {
            Some(r) => normalize_rules(&r)?,
            None => self.get_rules(),
        };
        let service = infer_service(sender, body);
        match extract_otp(sender, "", body, &rules) {
            Some(outcome) => Ok(SandboxTestResult {
                matched: true,
                code: Some(outcome.code),
                matched_by: outcome.matched_by,
                service: outcome.service,
            }),
            None => Ok(SandboxTestResult {
                matched: false,
                code: None,
                matched_by: "none".to_string(),
                service,
            }),
        }
    }

    pub fn list_statuses(&self) -> Vec<MailAccountStatus> {
        let cfg = self.store.load();
        let guard = self.statuses.read().ok();
        cfg.accounts
            .into_iter()
            .map(|acc| {
                guard
                    .as_ref()
                    .and_then(|map| map.get(&acc.id).cloned())
                    .unwrap_or_else(|| MailAccountStatus::stopped(&acc.id, acc.proxy.is_enabled()))
            })
            .collect()
    }

    pub async fn upsert_account(
        &self,
        input: MailAccountInput,
        app_handle: AppHandle,
    ) -> Result<MailAccountView, String> {
        let host = input.imap_host.trim().to_string();
        let port = input.imap_port.unwrap_or(993);
        let username = input.username.trim().to_string();
        validate_account_fields(&host, port, &username)?;

        let label = {
            let trimmed = input.label.trim();
            if trimmed.is_empty() {
                username.clone()
            } else {
                trimmed.to_string()
            }
        };
        let use_tls = input.use_tls.unwrap_or(true);
        let enabled = input.enabled.unwrap_or(true);

        let is_new = input.id.as_deref().map(str::trim).is_none_or(str::is_empty);
        let account_id = match input.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(id) => id.to_string(),
            None => uuid::Uuid::new_v4().simple().to_string(),
        };

        let incoming_pw = input
            .password
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        if is_new && incoming_pw.is_none() {
            return Err("IMAP password or app password is required".to_string());
        }

        let proxy_clear = input.proxy.as_ref().is_some_and(|p| p.clear_password);
        let incoming_proxy_pw = input
            .proxy
            .as_ref()
            .and_then(|p| p.password.as_deref())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let effective_proxy_pw = if proxy_clear {
            None
        } else if incoming_proxy_pw.is_some() {
            incoming_proxy_pw.clone()
        } else if !is_new {
            self.store
                .load_mail_proxy_password(&account_id)
                .ok()
                .flatten()
        } else {
            None
        };

        let proxy_cfg =
            normalize_and_validate_proxy(input.proxy.as_ref(), effective_proxy_pw.as_deref())?;

        if let Some(pw) = incoming_pw.as_deref() {
            self.store
                .save_mail_password(&account_id, pw)
                .map_err(|e| format!("Failed to save encrypted password: {e}"))?;
        }

        if proxy_cfg.proxy_type == ProxyType::None || proxy_clear {
            if let Err(e) = self.store.delete_mail_proxy_password(&account_id) {
                tracing::warn!("failed to clear stored proxy password: {e:#}");
            }
        } else if let Some(pw) = incoming_proxy_pw.as_deref() {
            self.store
                .save_mail_proxy_password(&account_id, pw)
                .map_err(|e| format!("Failed to save encrypted proxy password: {e}"))?;
        }

        let account = MailAccountConfig {
            id: account_id.clone(),
            label,
            imap_host: host,
            imap_port: port,
            username,
            use_tls,
            enabled,
            proxy: proxy_cfg,
        };

        self.store
            .update(|cfg| {
                if let Some(existing) = cfg.accounts.iter_mut().find(|a| a.id == account.id) {
                    *existing = account.clone();
                } else {
                    cfg.accounts.push(account.clone());
                }
                Ok(())
            })
            .map_err(|e| format!("Failed to save mailbox config: {e}"))?;

        self.stop_account_task(&account.id).await;
        if account.enabled {
            self.start_account_task(account.clone(), app_handle).await?;
        } else {
            self.set_stopped_status(&account.id, account.proxy.is_enabled(), &app_handle);
        }

        Ok(self.build_account_view(account))
    }

    pub async fn delete_account(
        &self,
        account_id: &str,
        app_handle: AppHandle,
    ) -> Result<(), String> {
        self.stop_account_task(account_id).await;
        self.store
            .update(|cfg| {
                cfg.accounts.retain(|a| a.id != account_id);
                Ok(())
            })
            .map_err(|e| format!("Failed to delete mailbox config: {e}"))?;
        if let Err(e) = self.store.delete_mail_password(account_id) {
            tracing::warn!("failed to remove stored mail password: {e:#}");
        }
        if let Err(e) = self.store.delete_mail_proxy_password(account_id) {
            tracing::warn!("failed to remove stored proxy password: {e:#}");
        }
        if let Ok(mut guard) = self.statuses.write() {
            guard.remove(account_id);
        }
        let _ = app_handle.emit("mail-watcher-status", self.list_statuses());
        Ok(())
    }

    pub async fn set_account_enabled(
        &self,
        account_id: &str,
        enabled: bool,
        app_handle: AppHandle,
    ) -> Result<(), String> {
        let updated = self
            .store
            .update(|cfg| {
                let Some(acc) = cfg.accounts.iter_mut().find(|a| a.id == account_id) else {
                    anyhow::bail!("Mailbox account not found");
                };
                acc.enabled = enabled;
                Ok(acc.clone())
            })
            .map_err(|e| e.to_string())?;

        self.stop_account_task(account_id).await;
        if enabled {
            self.start_account_task(updated, app_handle).await?;
        } else {
            self.set_stopped_status(account_id, updated.proxy.is_enabled(), &app_handle);
        }
        Ok(())
    }

    pub async fn test_account(
        &self,
        input: MailAccountInput,
    ) -> Result<TestConnectionResult, String> {
        let host = input.imap_host.trim().to_string();
        let port = input.imap_port.unwrap_or(993);
        let username = input.username.trim().to_string();
        validate_account_fields(&host, port, &username)?;

        let existing_id = input.id.as_deref().map(str::trim).filter(|s| !s.is_empty());

        let password = match input
            .password
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(pw) => pw.to_string(),
            None => match existing_id {
                Some(id) => self
                    .store
                    .load_mail_password(id)
                    .map_err(|e| format!("Failed to read stored password: {e}"))?
                    .ok_or_else(|| "IMAP password is required".to_string())?,
                None => return Err("IMAP password is required".to_string()),
            },
        };

        let proxy_clear = input.proxy.as_ref().is_some_and(|p| p.clear_password);
        let proxy_password = if proxy_clear {
            None
        } else {
            match input
                .proxy
                .as_ref()
                .and_then(|p| p.password.as_deref())
                .filter(|s| !s.is_empty())
            {
                Some(pw) => Some(pw.to_string()),
                None => match existing_id {
                    Some(id) => self
                        .store
                        .load_mail_proxy_password(id)
                        .map_err(|e| format!("Failed to read stored proxy password: {e}"))?,
                    None => None,
                },
            }
        };

        let proxy_cfg =
            normalize_and_validate_proxy(input.proxy.as_ref(), proxy_password.as_deref())?;

        let account = MailAccountConfig {
            id: existing_id.unwrap_or("").to_string(),
            label: input.label,
            imap_host: host,
            imap_port: port,
            username,
            use_tls: input.use_tls.unwrap_or(true),
            enabled: true,
            proxy: proxy_cfg,
        };
        imap_client::test_connection(&account, &password, proxy_password.as_deref()).await
    }

    pub async fn start_enabled_accounts(&self, app_handle: AppHandle) {
        let accounts = self.store.load().accounts;
        for account in accounts.into_iter().filter(|a| a.enabled) {
            if let Err(err) = self
                .start_account_task(account.clone(), app_handle.clone())
                .await
            {
                tracing::warn!(
                    target: "dashbeam::_events::mail_watcher::autostart_failed",
                    account_id = %account.id,
                    error = %err,
                    "could not start enabled mailbox watcher"
                );
            }
        }
    }

    pub async fn shutdown(&self) {
        let drained: Vec<AccountTask> = {
            let mut tasks = self.tasks.lock().await;
            tasks.drain().map(|(_, t)| t).collect()
        };
        for task in drained {
            let _ = task.shutdown_tx.send(true);
            task.handle.abort();
        }
    }

    fn set_stopped_status(&self, account_id: &str, has_proxy: bool, app_handle: &AppHandle) {
        let status = MailAccountStatus::stopped(account_id, has_proxy);
        if let Ok(mut guard) = self.statuses.write() {
            guard.insert(account_id.to_string(), status.clone());
        }
        let _ = app_handle.emit("mail-watcher-status", self.list_statuses());
    }

    async fn stop_account_task(&self, account_id: &str) {
        let existing = {
            let mut tasks = self.tasks.lock().await;
            tasks.remove(account_id)
        };
        if let Some(task) = existing {
            let _ = task.shutdown_tx.send(true);
            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), task.handle).await;
        }
    }

    async fn start_account_task(
        &self,
        account: MailAccountConfig,
        app_handle: AppHandle,
    ) -> Result<(), String> {
        let password = self
            .store
            .load_mail_password(&account.id)
            .map_err(|e| format!("Failed to load stored IMAP password: {e}"))?
            .ok_or_else(|| "Missing saved IMAP password".to_string())?;
        let proxy_password = if account.proxy.is_enabled() {
            self.store
                .load_mail_proxy_password(&account.id)
                .map_err(|e| format!("Failed to load stored proxy password: {e}"))?
        } else {
            None
        };

        self.stop_account_task(&account.id).await;

        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let rules_rx = self.rules_tx.subscribe();
        let status_map = Arc::clone(&self.statuses);
        let account_id = account.id.clone();

        let status_app = app_handle.clone();
        let status_map_for_cb = Arc::clone(&self.statuses);
        let store_for_cb = self.store.clone();

        let otp_app = app_handle.clone();
        let handle = tokio::spawn(async move {
            imap_client::run_account_loop(
                account,
                password,
                proxy_password,
                rules_rx,
                shutdown_rx,
                status_map,
                move |_status| {
                    let snapshot: Vec<MailAccountStatus> = {
                        let guard = status_map_for_cb.read().ok();
                        store_for_cb
                            .load()
                            .accounts
                            .into_iter()
                            .map(|acc| {
                                guard
                                    .as_ref()
                                    .and_then(|m| m.get(&acc.id).cloned())
                                    .unwrap_or_else(|| {
                                        MailAccountStatus::stopped(&acc.id, acc.proxy.is_enabled())
                                    })
                            })
                            .collect()
                    };
                    let _ = status_app.emit("mail-watcher-status", snapshot);
                },
                move |otp_event| {
                    let _ = otp_app.emit("otp-received", otp_event);
                },
            )
            .await;
        });

        self.tasks.lock().await.insert(
            account_id,
            AccountTask {
                shutdown_tx,
                handle,
            },
        );
        Ok(())
    }
}
