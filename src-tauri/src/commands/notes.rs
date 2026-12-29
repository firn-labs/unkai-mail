//! Shims for `unkai_commands::notes`, see [`super`].

use tauri::State;
use unkai_commands as cmds;
use unkai_core::UnkaiError;

use crate::registry::{ProfileRegistry, profile_ctx};

#[tauri::command]
pub async fn create_nextcloud_note(
    nc_id: String,
    title: String,
    content: String,
    category: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<unkai_core::models::Note, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::notes::create_nextcloud_note(nc_id, title, content, category, &h.ctx.cache).await
}

#[tauri::command]
pub async fn delete_nextcloud_note(
    nc_id: String,
    note_id: u64,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::notes::delete_nextcloud_note(nc_id, note_id, &h.ctx.cache).await
}

#[tauri::command]
pub async fn get_nextcloud_note(
    nc_id: String,
    note_id: u64,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<unkai_core::models::Note, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::notes::get_nextcloud_note(nc_id, note_id, &h.ctx.cache).await
}

#[tauri::command(async)]
pub fn list_nextcloud_notes(
    nc_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<unkai_core::models::Note>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::notes::list_nextcloud_notes(nc_id, &h.ctx.cache)
}

#[tauri::command]
pub async fn sync_nextcloud_notes(
    nc_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<unkai_core::models::Note>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::notes::sync_nextcloud_notes(nc_id, &h.ctx.cache).await
}

#[allow(clippy::too_many_arguments)] // Tauri command: each arg maps to a frontend invoke parameter
#[tauri::command]
pub async fn update_nextcloud_note(
    nc_id: String,
    note_id: u64,
    etag: String,
    title: Option<String>,
    content: Option<String>,
    category: Option<String>,
    favorite: Option<bool>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<unkai_core::models::Note, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::notes::update_nextcloud_note(
        nc_id,
        note_id,
        etag,
        title,
        content,
        category,
        favorite,
        &h.ctx.cache,
    )
    .await
}
