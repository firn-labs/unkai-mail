//! Shims for `unkai_commands::tasks`, see [`super`].

use tauri::State;
use unkai_commands as cmds;
use unkai_commands::support::SyncStatus;
use unkai_core::UnkaiError;
use unkai_core::models::{Task, TaskList};

use crate::registry::{ProfileRegistry, profile_ctx};

#[allow(clippy::too_many_arguments)] // Tauri command: each arg maps to a frontend invoke parameter
#[tauri::command]
pub async fn create_nextcloud_task(
    nc_id: String,
    list_id: String,
    summary: String,
    description: Option<String>,
    due_unix: Option<i64>,
    due_tz: Option<String>,
    due_is_day: Option<bool>,
    priority: Option<u8>,
    url: Option<String>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Task, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::tasks::create_nextcloud_task(
        nc_id,
        list_id,
        summary,
        description,
        due_unix,
        due_tz,
        due_is_day,
        priority,
        url,
        &h.ctx.cache,
    )
    .await
}

#[allow(clippy::too_many_arguments)] // Tauri command: each arg maps to a frontend invoke parameter
#[tauri::command]
pub async fn create_nextcloud_task_from_mail(
    nc_id: String,
    list_id: String,
    mail_account_id: String,
    folder: String,
    uid: u32,
    subject: String,
    from: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Task, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::tasks::create_nextcloud_task_from_mail(
        nc_id,
        list_id,
        mail_account_id,
        folder,
        uid,
        subject,
        from,
        &h.ctx.cache,
    )
    .await
}

#[tauri::command]
pub async fn delete_nextcloud_task(
    nc_id: String,
    list_id: String,
    uid: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::tasks::delete_nextcloud_task(nc_id, list_id, uid, &h.ctx.cache).await
}

#[tauri::command(async)]
pub fn get_tasks_sync_status(
    nc_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<SyncStatus, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::tasks::get_tasks_sync_status(nc_id, &h.ctx.cache)
}

#[tauri::command(async)]
pub fn list_nextcloud_task_lists(
    nc_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<TaskList>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::tasks::list_nextcloud_task_lists(nc_id, &h.ctx.cache)
}

#[tauri::command(async)]
pub fn list_nextcloud_tasks(
    nc_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<Task>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::tasks::list_nextcloud_tasks(nc_id, &h.ctx.cache)
}

#[tauri::command]
pub fn set_nextcloud_task_list_hidden(
    task_list_id: String,
    hidden: bool,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::tasks::set_nextcloud_task_list_hidden(task_list_id, hidden, &h.ctx.cache)
}

#[tauri::command]
pub fn set_nextcloud_task_list_muted(
    task_list_id: String,
    muted: bool,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::tasks::set_nextcloud_task_list_muted(task_list_id, muted, &h.ctx.cache)
}

#[tauri::command]
pub async fn sync_nextcloud_task_lists(
    nc_id: String,
    ask_again: Option<bool>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<TaskList>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::tasks::sync_nextcloud_task_lists(nc_id, ask_again.unwrap_or(false), &h.ctx.cache).await
}

#[tauri::command]
pub async fn sync_nextcloud_tasks(
    nc_id: String,
    list_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<Task>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::tasks::sync_nextcloud_tasks(nc_id, list_id, &h.ctx.cache).await
}

#[allow(clippy::too_many_arguments)] // Tauri command: each arg maps to a frontend invoke parameter
#[tauri::command]
pub async fn update_nextcloud_task(
    nc_id: String,
    list_id: String,
    uid: String,
    etag: String,
    summary: Option<String>,
    description: Option<String>,
    status: Option<String>,
    priority: Option<u8>,
    due_unix: Option<i64>,
    due_tz: Option<String>,
    due_is_day: Option<bool>,
    clear_due: Option<bool>,
    completed_unix: Option<i64>,
    clear_completed: Option<bool>,
    url: Option<String>,
    categories: Option<Vec<String>>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Task, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::tasks::update_nextcloud_task(
        nc_id,
        list_id,
        uid,
        etag,
        summary,
        description,
        status,
        priority,
        due_unix,
        due_tz,
        due_is_day,
        clear_due,
        completed_unix,
        clear_completed,
        url,
        categories,
        &h.ctx.cache,
    )
    .await
}
