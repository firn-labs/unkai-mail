//! Shims for `unkai_commands::archives`, see [`super`].

use tauri::{AppHandle, State};
use unkai_commands as cmds;
use unkai_core::UnkaiError;
use unkai_core::models::Account;

use crate::dialogs::pick_open_path;
use crate::granted_paths;
use crate::registry::{ProfileRegistry, profile_ctx};

// ── Local mail archives (#658) ──────────────────────────────────

#[tauri::command]
pub async fn list_archives(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<Account>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::archives::list_archives(&h.ctx.archives).await
}

#[tauri::command]
pub async fn rename_archive(
    account_id: String,
    name: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::archives::rename_archive(account_id, name, &h.ctx.archives).await
}

#[tauri::command]
pub async fn remove_archive(
    account_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::archives::remove_archive(account_id, &h.ctx.archives).await
}

#[tauri::command]
pub async fn pick_mail_file(app: AppHandle) -> Result<Option<String>, UnkaiError> {
    let extensions = cmds::archives::mail_file_extensions();
    let picked = pick_open_path(&app, "Open mail file", ("Mail files", &extensions)).await?;
    Ok(picked.map(|path| granted_paths::grant(&path)))
}

#[tauri::command]
pub async fn inspect_mail_file(
    path: String,
) -> Result<cmds::archives::MailFileContents, UnkaiError> {
    cmds::archives::inspect_mail_file(granted_paths::check(path)?).await
}

#[tauri::command(async)]
pub fn list_import_accounts(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<Account>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::archives::list_import_accounts(&h.ctx.cache)
}

#[tauri::command]
pub async fn start_mail_import(
    request: cmds::archives::MailImportRequest,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    granted_paths::check(request.path.display().to_string())?;
    let h = profile_ctx(&window, &reg)?;
    cmds::archives::start_mail_import(request, &h.ctx).await
}

#[tauri::command(async)]
pub fn list_mail_imports(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<cmds::archives::MailImportJob>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    Ok(cmds::archives::list_mail_imports(&h.ctx.imports))
}

#[tauri::command]
pub async fn resume_mail_import(
    import_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::archives::resume_mail_import(import_id, &h.ctx).await
}

#[tauri::command]
pub async fn dismiss_mail_import(
    import_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::archives::dismiss_mail_import(import_id, &h.ctx).await
}

#[tauri::command]
pub fn cancel_mail_import(
    import_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<bool, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    Ok(cmds::archives::cancel_mail_import(&import_id, &h.ctx))
}
