#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
use crate::state::AppStateMutex;
#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
use std::sync::Arc;
#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
use tauri::State;

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn mail_watcher_list_accounts(
    watcher: State<'_, Arc<crate::mail_watcher::MailWatcherManager>>,
) -> Result<Vec<crate::mail_watcher::config::MailAccountView>, String> {
    Ok(watcher.list_accounts())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn mail_watcher_upsert_account(
    input: crate::mail_watcher::config::MailAccountInput,
    watcher: State<'_, Arc<crate::mail_watcher::MailWatcherManager>>,
    #[allow(unused_variables)] state: State<'_, AppStateMutex>,
    app_handle: tauri::AppHandle,
) -> Result<crate::mail_watcher::config::MailAccountView, String> {
    let view = watcher.upsert_account(input, app_handle.clone()).await?;
    #[cfg(target_os = "android")]
    crate::presence_service::refresh(&app_handle, state.inner()).await;
    Ok(view)
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn mail_watcher_delete_account(
    account_id: String,
    watcher: State<'_, Arc<crate::mail_watcher::MailWatcherManager>>,
    #[allow(unused_variables)] state: State<'_, AppStateMutex>,
    app_handle: tauri::AppHandle,
) -> Result<(), String> {
    watcher
        .delete_account(&account_id, app_handle.clone())
        .await?;
    #[cfg(target_os = "android")]
    crate::presence_service::refresh(&app_handle, state.inner()).await;
    Ok(())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn mail_watcher_set_enabled(
    account_id: String,
    enabled: bool,
    watcher: State<'_, Arc<crate::mail_watcher::MailWatcherManager>>,
    #[allow(unused_variables)] state: State<'_, AppStateMutex>,
    app_handle: tauri::AppHandle,
) -> Result<(), String> {
    watcher
        .set_account_enabled(&account_id, enabled, app_handle.clone())
        .await?;
    #[cfg(target_os = "android")]
    crate::presence_service::refresh(&app_handle, state.inner()).await;
    Ok(())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn mail_watcher_test_account(
    input: crate::mail_watcher::config::MailAccountInput,
    watcher: State<'_, Arc<crate::mail_watcher::MailWatcherManager>>,
) -> Result<crate::mail_watcher::config::TestConnectionResult, String> {
    watcher.test_account(input).await
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn mail_watcher_get_rules(
    watcher: State<'_, Arc<crate::mail_watcher::MailWatcherManager>>,
) -> Result<crate::mail_watcher::config::OtpFilterRules, String> {
    Ok(watcher.get_rules())
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn mail_watcher_save_rules(
    rules: crate::mail_watcher::config::OtpFilterRules,
    watcher: State<'_, Arc<crate::mail_watcher::MailWatcherManager>>,
) -> Result<crate::mail_watcher::config::OtpFilterRules, String> {
    watcher.save_rules(rules)
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn mail_watcher_test_sandbox(
    sender: String,
    body: String,
    rules: Option<crate::mail_watcher::config::OtpFilterRules>,
    watcher: State<'_, Arc<crate::mail_watcher::MailWatcherManager>>,
) -> Result<crate::mail_watcher::config::SandboxTestResult, String> {
    watcher.test_rules_sandbox(&sender, &body, rules)
}

#[cfg(any(desktop, target_os = "android", target_os = "ios"))]
#[tauri::command]
pub async fn mail_watcher_list_statuses(
    watcher: State<'_, Arc<crate::mail_watcher::MailWatcherManager>>,
) -> Result<Vec<crate::mail_watcher::config::MailAccountStatus>, String> {
    Ok(watcher.list_statuses())
}
