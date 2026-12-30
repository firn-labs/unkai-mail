//! Shims for `unkai_commands::accounts`, see [`super`].

use tauri::State;
use unkai_commands as cmds;
use unkai_commands::accounts::ProbedCert;
use unkai_core::UnkaiError;
use unkai_core::models::Account;

use crate::registry::{ProfileRegistry, profile_ctx};

#[tauri::command]
pub fn add_account(
    account: Account,
    password: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::accounts::add_account(account, password, &h.ctx.cache, &h.sync_notify)
}

#[tauri::command]
pub async fn discover_account_settings(
    email: String,
) -> Result<Option<unkai_discovery::DiscoveredAccount>, UnkaiError> {
    cmds::accounts::discover_account_settings(email).await
}

#[tauri::command]
pub async fn discover_jmap_server(
    email: String,
    mail_host: Option<String>,
) -> Result<Option<unkai_discovery::JmapServer>, UnkaiError> {
    cmds::accounts::discover_jmap_server(email, mail_host).await
}

#[tauri::command(async)]
pub fn get_accounts(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<Account>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::accounts::get_accounts(&h.ctx.cache)
}

#[tauri::command]
pub fn list_provider_presets() -> Vec<unkai_discovery::ProviderPreset> {
    cmds::accounts::list_provider_presets()
}

#[tauri::command]
pub async fn probe_server_certificate(host: String, port: u16) -> Result<ProbedCert, UnkaiError> {
    cmds::accounts::probe_server_certificate(host, port).await
}

#[tauri::command]
pub async fn probe_mail_certificates(
    imap_host: String,
    imap_port: u16,
    smtp_host: String,
    smtp_port: u16,
) -> Result<Vec<ProbedCert>, UnkaiError> {
    cmds::accounts::probe_mail_certificates(imap_host, imap_port, smtp_host, smtp_port).await
}

#[tauri::command]
pub fn remove_account(
    id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::accounts::remove_account(id, &h.ctx.cache, &h.ctx.imports, &h.sync_notify)
}

#[tauri::command]
pub fn set_account_password(id: String, password: String) -> Result<(), UnkaiError> {
    cmds::accounts::set_account_password(id, password)
}

#[tauri::command]
pub async fn test_connection(
    host: String,
    port: u16,
    username: String,
    password: String,
    trusted_certs: Option<Vec<unkai_core::models::TrustedCert>>,
) -> Result<String, UnkaiError> {
    cmds::accounts::test_connection(host, port, username, password, trusted_certs).await
}

#[tauri::command]
pub async fn test_jmap_connection(
    jmap_url: String,
    username: String,
    password: Option<String>,
    account_id: Option<String>,
    trusted_certs: Option<Vec<unkai_core::models::TrustedCert>>,
) -> Result<String, UnkaiError> {
    cmds::accounts::test_jmap_connection(jmap_url, username, password, account_id, trusted_certs)
        .await
}

#[tauri::command]
pub fn update_account(
    account: Account,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::accounts::update_account(account, &h.ctx.cache, &h.sync_notify)
}
