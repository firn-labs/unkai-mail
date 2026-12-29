//! Shims for `unkai_commands::settings`, see [`super`].

use serde::Serialize;
use tauri::{AppHandle, State};
use unkai_commands as cmds;
use unkai_commands::settings::{
    DatabaseStatusView, FidoStatusView, McpToolView, SettingsSyncStateView, WipePolicyView,
};
use unkai_core::UnkaiError;
use unkai_core::models::{AppSettings, CustomTheme};
use unkai_mcp::McpServerStatus;

use crate::dialogs::{pick_open_path, pick_save_path};
use crate::registry::{ProfileRegistry, profile_ctx};

#[tauri::command(async)]
pub fn database_status(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<DatabaseStatusView, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::settings::database_status(&h.ctx.cache, &h.ctx.profile.id)
}

#[tauri::command(async)]
pub fn disable_fido_only_mode(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::settings::disable_fido_only_mode(&h.ctx.cache, &h.ctx.profile.id)
}

#[tauri::command(async)]
pub fn enable_fido_only_mode(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::settings::enable_fido_only_mode(&h.ctx.profile.id)
}

/// #477 — "Download settings" with the save dialog on the Rust
/// side. Returns the chosen path (for the "Saved to …" toast) or
/// `None` when the user cancels.
#[tauri::command]
pub async fn export_settings_bundle(
    local_storage: std::collections::HashMap<String, String>,
    app: AppHandle,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Option<String>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let Some(path) = pick_save_path(
        &app,
        "Save Unkai settings backup",
        "unkai-settings.json",
        Some(("Unkai settings", &["json"])),
    )
    .await?
    else {
        return Ok(None);
    };
    cmds::settings::export_settings_bundle_to_path(
        &path,
        local_storage,
        &h.ctx.cache,
        &h.ctx.profile,
    )
    .await?;
    Ok(Some(path.display().to_string()))
}

#[tauri::command(async)]
pub fn fido_enroll(
    credential_id_b64: String,
    salt_b64: String,
    prf_output_b64: String,
    label: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::settings::fido_enroll(
        credential_id_b64,
        salt_b64,
        prf_output_b64,
        label,
        &h.ctx.cache,
        &h.ctx.profile.id,
    )
}

#[tauri::command(async)]
pub fn fido_enroll_passphrase(
    passphrase: String,
    label: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::settings::fido_enroll_passphrase(passphrase, label, &h.ctx.cache, &h.ctx.profile.id)
}

#[tauri::command]
pub fn fido_generate_salt() -> Result<String, UnkaiError> {
    cmds::settings::fido_generate_salt()
}

#[tauri::command(async)]
pub fn fido_remove(
    credential_id_b64: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::settings::fido_remove(credential_id_b64, &h.ctx.profile.id)
}

#[tauri::command(async)]
pub fn fido_status(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<FidoStatusView, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::settings::fido_status(&h.ctx.profile.id)
}

#[tauri::command(async)]
pub fn fido_verify_passphrase(
    passphrase: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<bool, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::settings::fido_verify_passphrase(passphrase, &h.ctx.profile.id)
}

#[tauri::command(async)]
pub fn fido_verify_prf(
    credential_id_b64: String,
    prf_output_b64: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<bool, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::settings::fido_verify_prf(credential_id_b64, prf_output_b64, &h.ctx.profile.id)
}

/// See [`cmds::settings::list_files_set_aside`].
#[tauri::command]
pub fn list_files_set_aside(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<String>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    Ok(cmds::settings::list_files_set_aside(&h.ctx.profile))
}

#[tauri::command]
pub async fn get_app_settings(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<AppSettings, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::settings::get_app_settings(&h.ctx.settings).await
}

#[tauri::command]
pub fn get_settings_sync_state(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<SettingsSyncStateView, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::settings::get_settings_sync_state(&h.ctx.profile)
}

#[tauri::command(async)]
pub fn get_wipe_policy(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<WipePolicyView, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::settings::get_wipe_policy(&h.ctx.profile.id)
}

/// Let the user pick a theme file and import it.  `None` when they
/// cancel.
#[tauri::command]
pub async fn import_custom_theme(
    app: AppHandle,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Option<CustomTheme>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let Some(path) = pick_open_path(&app, "Import theme", ("CSS theme", &["css"])).await? else {
        return Ok(None);
    };
    let ui = h.ctx.ui.as_ref();
    cmds::settings::import_custom_theme(ui, &path, &h.ctx.settings, &h.ctx.profile)
        .await
        .map(Some)
}

/// Result of a completed `import_settings_bundle`: where the bundle
/// came from (for the "Imported from …" confirmation) plus its
/// `localStorage` portion for the frontend to mirror into its own
/// storage.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsBundleImport {
    path: String,
    local_storage: std::collections::HashMap<String, String>,
}

/// #477 — "Import settings" with the file picker on the Rust side.
/// Returns `None` when the user cancels the picker.
#[tauri::command]
pub async fn import_settings_bundle(
    app: AppHandle,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Option<SettingsBundleImport>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let Some(path) = pick_open_path(
        &app,
        "Import Unkai settings backup",
        ("Unkai settings", &["json"]),
    )
    .await?
    else {
        return Ok(None);
    };
    let local_storage = cmds::settings::import_settings_bundle_from_path(
        &path,
        &h.ctx.cache,
        &h.ctx.settings,
        &h.ctx.profile,
    )
    .await?;
    Ok(Some(SettingsBundleImport {
        path: path.display().to_string(),
        local_storage,
    }))
}

#[tauri::command]
pub async fn mcp_generate_token(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<String, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::settings::mcp_generate_token(&h.mcp, &h.ctx.profile.id).await
}

#[tauri::command]
pub async fn mcp_list_tools(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<McpToolView>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::settings::mcp_list_tools(&h.ctx.settings).await
}

#[tauri::command]
pub async fn mcp_revoke_token(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::settings::mcp_revoke_token(&h.mcp, &h.ctx.profile.id).await
}

#[tauri::command]
pub async fn mcp_server_status(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<McpServerStatus, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::settings::mcp_server_status(&h.mcp).await
}

#[tauri::command]
pub async fn mcp_token_status(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<bool, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::settings::mcp_token_status(&h.ctx.profile.id).await
}

#[tauri::command]
pub async fn nc_probe_settings_bundle(
    nc_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Option<chrono::DateTime<chrono::Utc>>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::settings::nc_probe_settings_bundle(nc_id, &h.ctx.cache).await
}

#[tauri::command]
pub async fn nc_restore_settings_bundle(
    nc_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<std::collections::HashMap<String, String>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::settings::nc_restore_settings_bundle(nc_id, &h.ctx.cache, &h.ctx.settings, &h.ctx.profile)
        .await
}

#[tauri::command]
pub async fn notify_settings_changed(
    local_storage: std::collections::HashMap<String, String>,
    changed: bool,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::settings::notify_settings_changed(
        local_storage,
        changed,
        &h.local_storage,
        &h.sync_notify,
        &h.ctx.profile,
    )
    .await
}

#[tauri::command]
pub async fn get_custom_theme_css(
    id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<String, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::settings::get_custom_theme_css(id, &h.ctx.settings, &h.ctx.profile).await
}

#[tauri::command]
pub async fn remove_custom_theme(
    id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::settings::remove_custom_theme(h.ctx.ui.as_ref(), id, &h.ctx.settings, &h.ctx.profile)
        .await
}

#[tauri::command]
pub async fn set_logo_style(
    style: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::settings::set_logo_style(h.ctx.ui.as_ref(), style, &h.ctx.settings, &h.ctx.profile).await
}

#[tauri::command]
pub async fn set_settings_sync_target(
    target_nc_id: Option<String>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::settings::set_settings_sync_target(target_nc_id, &h.sync_notify, &h.ctx.profile).await
}

#[tauri::command(async)]
pub fn set_wipe_policy(
    policy: WipePolicyView,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::settings::set_wipe_policy(policy, &h.ctx.profile.id)
}

#[tauri::command(async)]
pub fn unlock_with_passphrase(
    passphrase: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::settings::unlock_with_passphrase(passphrase, &h.ctx.cache, &h.ctx.profile.id)
}

#[tauri::command(async)]
pub fn unlock_with_prf(
    credential_id_b64: String,
    prf_output_b64: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::settings::unlock_with_prf(
        credential_id_b64,
        prf_output_b64,
        &h.ctx.cache,
        &h.ctx.profile.id,
    )
}

#[tauri::command]
pub async fn update_app_settings(
    new_settings: AppSettings,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::settings::update_app_settings(
        new_settings,
        &h.ctx.settings,
        &h.sync_notify,
        &h.mcp,
        &h.ctx.profile,
    )
    .await
}
