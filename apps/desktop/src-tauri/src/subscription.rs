//! Sign-in to an author's subscription plan with an eligible provider.

use crate::{Desktop, UiResult, message};
use narrative_editor::subscription::{AccountStatus, PlanAccount, PlanModel, PlanUsage, SignOut};
use std::{
    path::PathBuf,
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use tauri::Manager;

/// Plan accounts live in installation-local app data, never in a project.
pub fn account_root(app: &tauri::AppHandle) -> UiResult<PathBuf> {
    Ok(app
        .path()
        .app_local_data_dir()
        .map_err(message)?
        .join("subscriptions"))
}

fn account(app: &tauri::AppHandle, provider: &str) -> UiResult<PlanAccount> {
    PlanAccount::open(provider, &account_root(app)?).map_err(message)
}

/// Opens one of the provider's allowed pages in the system browser.
fn open_external(account: &PlanAccount, url: &str) -> std::io::Result<()> {
    if !account.provider().allows_browser_url(url) {
        return Err(std::io::Error::other("unexpected address"));
    }
    #[cfg(windows)]
    let mut command = {
        let mut command = Command::new("rundll32.exe");
        command.args(["url.dll,FileProtocolHandler", url]);
        command
    };
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = Command::new("open");
        command.arg(url);
        command
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = {
        let mut command = Command::new("xdg-open");
        command.arg(url);
        command
    };
    command.spawn().map(|_| ())
}

#[tauri::command]
pub fn plan_status(app: tauri::AppHandle, provider: String) -> UiResult<AccountStatus> {
    account(&app, &provider)?.status().map_err(message)
}

#[tauri::command]
pub async fn plan_sign_in(
    app: tauri::AppHandle,
    desktop: tauri::State<'_, Desktop>,
    provider: String,
    consent: bool,
) -> UiResult<AccountStatus> {
    let account = account(&app, &provider)?;
    let cancelled = Arc::new(AtomicBool::new(false));
    {
        let mut slot = desktop.plan_sign_in.lock().map_err(message)?;
        if slot.is_some() {
            return Err("A sign-in is already waiting in the browser.".into());
        }
        *slot = Some(Arc::clone(&cancelled));
    }
    let result = account
        .sign_in(consent, cancelled, |url| open_external(&account, url))
        .await;
    *desktop.plan_sign_in.lock().map_err(message)? = None;
    result.map_err(message)
}

#[tauri::command]
pub fn plan_cancel_sign_in(desktop: tauri::State<'_, Desktop>) -> UiResult<()> {
    if let Some(cancelled) = desktop.plan_sign_in.lock().map_err(message)?.as_ref() {
        cancelled.store(true, Ordering::SeqCst);
    }
    Ok(())
}

#[tauri::command]
pub async fn plan_sign_out(app: tauri::AppHandle, provider: String) -> UiResult<SignOut> {
    account(&app, &provider)?.sign_out().await.map_err(message)
}

#[tauri::command]
pub async fn plan_models(app: tauri::AppHandle, provider: String) -> UiResult<Vec<PlanModel>> {
    account(&app, &provider)?.models().await.map_err(message)
}

#[tauri::command]
pub fn plan_usage(app: tauri::AppHandle, provider: String) -> UiResult<PlanUsage> {
    account(&app, &provider)?.usage().map_err(message)
}

#[tauri::command]
pub fn plan_acknowledge_notice(app: tauri::AppHandle, provider: String) -> UiResult<AccountStatus> {
    let account = account(&app, &provider)?;
    account.acknowledge_notice().map_err(message)?;
    account.status().map_err(message)
}

#[tauri::command]
pub fn plan_manage_usage(app: tauri::AppHandle, provider: String) -> UiResult<()> {
    let account = account(&app, &provider)?;
    open_external(&account, account.provider().manage_usage_url).map_err(message)
}
