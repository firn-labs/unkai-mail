//! Commands of the updater (#229), see [`crate::updater`].

use tauri::{AppHandle, State};
use unkai_core::UnkaiError;

use crate::{farewell, updater};

/// How this process was installed (#601) — the Updates page hides
/// Download / Restart and points at the package manager when the
/// answer is `package` / `flatpak`.
#[tauri::command]
pub fn get_install_kind() -> updater::InstallKind {
    updater::InstallKind::detect()
}

#[tauri::command]
pub async fn check_app_update(
    channel: String,
    app: AppHandle,
    pending: State<'_, updater::PendingUpdate>,
) -> Result<updater::UpdateCheckResult, UnkaiError> {
    updater::check_for_update(&app, &channel, &pending).await
}

#[tauri::command]
pub async fn download_app_update(
    window: tauri::Window,
    pending: State<'_, updater::PendingUpdate>,
) -> Result<(), UnkaiError> {
    updater::download_update(&window, &pending).await
}

/// `false`: the user has unsaved work and wants to stay.
#[tauri::command]
pub async fn install_app_update(
    app: AppHandle,
    pending: State<'_, updater::PendingUpdate>,
) -> Result<bool, UnkaiError> {
    if !farewell::save_all(&app).await {
        return Ok(false);
    }
    updater::install_update(&app, &pending).await?;
    Ok(true)
}
