//! Shims for `unkai_commands::compose`, see [`super`].

use tauri::State;
use unkai_commands as cmds;
use unkai_commands::compose::{
    DraftReplaceSource, OutboxRowDto, OutboxSourceRef, RepliedTo, SavedDraft,
};
use unkai_core::UnkaiError;
use unkai_core::models::OutgoingEmail;

use crate::registry::{ProfileRegistry, profile_ctx};

#[tauri::command]
pub async fn count_outbox(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<u32, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::compose::count_outbox(&h.ctx.cache).await
}

#[tauri::command]
pub async fn count_outbox_by_account(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<std::collections::HashMap<String, u32>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::compose::count_outbox_by_account(&h.ctx.cache).await
}

/// See [`cmds::compose::hold_outbox_entry`].
#[tauri::command]
pub fn hold_outbox_entry(
    id: i64,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::compose::hold_outbox_entry(id, &h.ctx.cache);
    Ok(())
}

#[tauri::command]
pub async fn delete_outbox_entry(
    id: i64,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::compose::delete_outbox_entry(id, &h.ctx.cache, h.ctx.ui.as_ref()).await
}

#[tauri::command]
pub async fn expunge_draft_after_send(
    account_id: String,
    folder: String,
    uid: u32,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::compose::expunge_draft_after_send(account_id, folder, uid, &h.ctx.cache).await
}

#[tauri::command]
pub async fn list_all_outbox(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<OutboxRowDto>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::compose::list_all_outbox(&h.ctx.cache).await
}

#[tauri::command]
pub async fn list_outbox(
    account_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<OutboxRowDto>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::compose::list_outbox(account_id, &h.ctx.cache).await
}

#[tauri::command]
pub async fn retry_outbox_entry(
    id: i64,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::compose::retry_outbox_entry(id, &h.ctx).await
}

#[tauri::command]
pub async fn retry_outbox_entry_with_passphrase(
    id: i64,
    pgp_passphrase: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::compose::retry_outbox_entry_with_passphrase(id, pgp_passphrase, &h.ctx).await
}

#[tauri::command]
pub async fn save_draft(
    account_id: String,
    email: OutgoingEmail,
    replace_source: Option<DraftReplaceSource>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<SavedDraft, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::compose::save_draft(account_id, email, replace_source, &h.ctx.cache).await
}

#[tauri::command]
pub async fn send_email(
    account_id: String,
    email: OutgoingEmail,
    replied_to: Option<RepliedTo>,
    outbox_source: Option<OutboxSourceRef>,
    pgp_passphrase: Option<String>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<i64, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::compose::send_email(
        account_id,
        email,
        replied_to,
        outbox_source,
        pgp_passphrase,
        &h.ctx,
    )
    .await
}

#[tauri::command]
pub async fn tombstone_draft_for_expunge(
    account_id: String,
    folder: String,
    uid: u32,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::compose::tombstone_draft_for_expunge(account_id, folder, uid, &h.ctx.cache).await
}
