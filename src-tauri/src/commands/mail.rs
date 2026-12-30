//! Shims for `unkai_commands::mail`, see [`super`].

use tauri::State;
use tauri::ipc::Response;
use unkai_commands as cmds;
use unkai_commands::crypto_bridge::KeySource;
use unkai_commands::mail::{
    AttachmentPreviewView, InlineImageView, LinkCheckStatusView, LinkVerdict, UrlhausError,
};
use unkai_core::UnkaiError;
use unkai_core::models::{Email, EmailEnvelope, Folder};
use unkai_store::cache::{SearchFilters, SearchHit, SearchScope};

use super::raw;
use crate::granted_paths;
use crate::registry::{ProfileRegistry, profile_ctx};

#[tauri::command]
pub async fn archive_message(
    account_id: String,
    folder: String,
    uid: u32,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    cmds::mail::archive_message(account_id, folder, uid, &cache, h.ctx.ui.as_ref()).await
}

#[tauri::command]
pub async fn archive_messages(
    account_id: String,
    folder: String,
    uids: Vec<u32>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<u32>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    cmds::mail::archive_messages(account_id, folder, uids, &cache, h.ctx.ui.as_ref()).await
}

#[tauri::command]
pub async fn check_mail_now(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::mail::check_mail_now(&h.ctx).await
}

#[tauri::command(async)]
pub fn check_urls(
    urls: Vec<String>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<LinkVerdict>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::mail::check_urls(urls, &h.ctx.shared, &h.ctx.settings)
}

#[tauri::command]
pub async fn clear_folder(
    account_id: String,
    folder: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<u32, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    cmds::mail::clear_folder(account_id, folder, &cache, h.ctx.ui.as_ref()).await
}

#[tauri::command]
pub async fn create_folder(
    account_id: String,
    name: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    cmds::mail::create_folder(account_id, name, &cache).await
}

#[tauri::command(async)]
pub fn debug_link_check(
    url: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<serde_json::Value, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::mail::debug_link_check(url, &h.ctx.shared)
}

#[tauri::command]
pub async fn delete_folder(
    account_id: String,
    name: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    cmds::mail::delete_folder(account_id, name, &cache).await
}

#[tauri::command]
pub async fn delete_message(
    account_id: String,
    folder: String,
    uid: u32,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    cmds::mail::delete_message(account_id, folder, uid, &cache, h.ctx.ui.as_ref()).await
}

#[tauri::command]
pub fn delete_urlhaus_auth_key(reg: State<'_, ProfileRegistry>) -> Result<(), UrlhausError> {
    cmds::mail::delete_urlhaus_auth_key(reg.shared())
}

#[tauri::command]
pub async fn download_email_attachment(
    account_id: String,
    folder: String,
    uid: u32,
    part_id: u32,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Response, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    let bytes =
        cmds::mail::download_email_attachment(account_id, folder, uid, part_id, &cache).await?;
    Ok(raw(bytes))
}

#[tauri::command]
pub async fn fetch_envelopes(
    account_id: String,
    folder: String,
    limit: u32,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<EmailEnvelope>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    cmds::mail::fetch_envelopes(account_id, folder, limit, &cache, h.ctx.ui.as_ref()).await
}

#[tauri::command]
pub async fn fetch_folders(
    account_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<Folder>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    cmds::mail::fetch_folders(account_id, &cache, h.ctx.ui.as_ref()).await
}

#[tauri::command]
pub async fn fetch_inline_images(
    account_id: String,
    folder: String,
    uid: u32,
    pgp_passphrase: Option<String>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<InlineImageView>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    let keys = KeySource::new(&account_id, &h.ctx.cache)?;
    cmds::mail::fetch_inline_images(account_id, folder, uid, pgp_passphrase, &cache, &keys).await
}

#[tauri::command]
pub async fn fetch_message(
    account_id: String,
    folder: String,
    uid: u32,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Email, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    let keys = &h.ctx.cache;
    cmds::mail::fetch_message(h.ctx.ui.as_ref(), account_id, folder, uid, &cache, keys).await
}

#[tauri::command]
pub async fn fetch_older_envelopes(
    account_id: String,
    folder: String,
    before_uid: Option<u32>,
    limit: u32,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<cmds::mail::OlderEnvelopesPage, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    cmds::mail::fetch_older_envelopes(account_id, folder, before_uid, limit, &cache).await
}

#[tauri::command]
pub async fn fetch_older_unified_envelopes(
    folder: String,
    before_uid_per_account: std::collections::HashMap<String, u32>,
    limit: u32,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<cmds::mail::OlderEnvelopesPage, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::mail::fetch_older_unified_envelopes(folder, before_uid_per_account, limit, &h.ctx.cache)
        .await
}

#[tauri::command]
pub async fn fetch_unified_envelopes(
    folder: String,
    limit: u32,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<EmailEnvelope>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::mail::fetch_unified_envelopes(folder, limit, &h.ctx.cache, h.ctx.ui.as_ref()).await
}

#[tauri::command]
pub async fn fetch_unified_special_envelopes(
    special: String,
    limit: u32,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<EmailEnvelope>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::mail::fetch_unified_special_envelopes(special, limit, &h.ctx.cache, h.ctx.ui.as_ref())
        .await
}

#[tauri::command(async)]
pub fn get_attachment_previews(
    account_id: String,
    folder: String,
    uid: u32,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<AttachmentPreviewView>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    cmds::mail::get_attachment_previews(account_id, folder, uid, &cache)
}

#[tauri::command(async)]
pub fn get_cached_envelopes(
    account_id: String,
    folder: String,
    limit: u32,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<EmailEnvelope>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    cmds::mail::get_cached_envelopes(account_id, folder, limit, &cache)
}

#[tauri::command(async)]
pub fn get_cached_folders(
    account_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<Folder>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    cmds::mail::get_cached_folders(account_id, &cache)
}

#[tauri::command(async)]
pub fn get_cached_message(
    account_id: String,
    folder: String,
    uid: u32,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Option<Email>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    cmds::mail::get_cached_message(account_id, folder, uid, &cache)
}

#[tauri::command(async)]
pub fn get_envelopes_by_thread(
    account_id: String,
    folder: String,
    thread_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<EmailEnvelope>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    cmds::mail::get_envelopes_by_thread(account_id, folder, thread_id, &cache)
}

#[tauri::command(async)]
pub fn get_link_check_status(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<LinkCheckStatusView, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::mail::get_link_check_status(&h.ctx.shared)
}

#[tauri::command]
pub async fn get_receipt_status(
    account_id: String,
    message_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Option<unkai_store::SentReceiptStatus>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    cmds::mail::get_receipt_status(account_id, message_id, &cache).await
}

#[tauri::command(async)]
pub fn get_total_unread(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<u32, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::mail::get_total_unread(&h.ctx.cache)
}

#[tauri::command(async)]
pub fn get_unified_cached_envelopes(
    folder: String,
    limit: u32,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<EmailEnvelope>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::mail::get_unified_cached_envelopes(folder, limit, &h.ctx.cache)
}

#[tauri::command(async)]
pub fn get_unified_special_cached_envelopes(
    special: String,
    limit: u32,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<EmailEnvelope>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::mail::get_unified_special_cached_envelopes(special, limit, &h.ctx.cache)
}

#[tauri::command(async)]
pub fn get_unread_counts_by_account(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<std::collections::HashMap<String, u32>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::mail::get_unread_counts_by_account(&h.ctx.cache)
}

#[tauri::command]
pub async fn mark_as_read(
    account_id: String,
    folder: String,
    uid: u32,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    cmds::mail::mark_as_read(account_id, folder, uid, &cache, h.ctx.ui.as_ref()).await
}

#[tauri::command]
pub async fn mark_folder_read(
    account_id: String,
    folder: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    cmds::mail::mark_folder_read(account_id, folder, &cache, h.ctx.ui.as_ref()).await
}

#[tauri::command]
pub async fn move_message(
    account_id: String,
    folder: String,
    uid: u32,
    dest_folder: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    cmds::mail::move_message(
        account_id,
        folder,
        uid,
        dest_folder,
        &cache,
        h.ctx.ui.as_ref(),
    )
    .await
}

#[tauri::command]
pub async fn move_messages(
    account_id: String,
    folder: String,
    uids: Vec<u32>,
    dest_folder: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<u32>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    cmds::mail::move_messages(
        account_id,
        folder,
        uids,
        dest_folder,
        &cache,
        h.ctx.ui.as_ref(),
    )
    .await
}

#[tauri::command(async)]
pub fn parse_eml_file(path: String) -> Result<unkai_core::models::Email, UnkaiError> {
    cmds::mail::parse_eml_file(granted_paths::check(path)?)
}

#[tauri::command(async)]
pub fn parse_eml_file_inline_images(path: String) -> Result<Vec<InlineImageView>, UnkaiError> {
    cmds::mail::parse_eml_file_inline_images(granted_paths::check(path)?)
}

#[allow(clippy::too_many_arguments)] // Tauri command: invoke parameters plus the profile-routing pair
#[tauri::command(async)]
pub fn put_attachment_preview(
    account_id: String,
    folder: String,
    uid: u32,
    part_id: u32,
    mime: String,
    base64: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    cmds::mail::put_attachment_preview(account_id, folder, uid, part_id, mime, base64, &cache)
}

#[tauri::command]
pub async fn refresh_urlhaus_now(reg: State<'_, ProfileRegistry>) -> Result<u32, UrlhausError> {
    // Machine-scoped (snapshot and key alike), so no profile context.
    cmds::mail::refresh_urlhaus_now(reg.shared()).await
}

#[tauri::command]
pub async fn rename_folder(
    account_id: String,
    old_name: String,
    new_name: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    cmds::mail::rename_folder(account_id, old_name, new_name, &cache).await
}

#[tauri::command]
pub async fn respond_mdn_request(
    account_id: String,
    folder: String,
    uid: u32,
    decline: bool,
    automatic: bool,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::mail::respond_mdn_request(account_id, folder, uid, decline, automatic, &h.ctx.cache).await
}

#[tauri::command(async)]
pub fn search_emails(
    query: String,
    scope: Option<SearchScope>,
    filters: Option<SearchFilters>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<SearchHit>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = match scope.as_ref().and_then(|s| s.account_id.as_deref()) {
        Some(account_id) => h.ctx.cache_for(account_id)?,
        None => h.ctx.cache.clone(),
    };
    cmds::mail::search_emails(query, scope, filters, &cache)
}

#[tauri::command]
pub async fn search_server(
    account_id: String,
    folder: Option<String>,
    query: String,
    continue_at: Option<Vec<cmds::mail::SearchPosition>>,
    limit: u32,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<cmds::mail::SearchPage, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    cmds::mail::search_server(account_id, folder, query, continue_at, limit, &cache).await
}

#[tauri::command]
pub fn set_folder_icon(
    account_id: String,
    folder_name: String,
    icon: Option<String>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    cmds::mail::set_folder_icon(account_id, folder_name, icon, &cache, &h.sync_notify)
}

#[tauri::command]
pub async fn set_message_flagged(
    account_id: String,
    folder: String,
    uid: u32,
    flagged: bool,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    cmds::mail::set_message_flagged(account_id, folder, uid, flagged, &cache).await
}

#[tauri::command]
pub async fn set_message_pinned(
    account_id: String,
    folder: String,
    uid: u32,
    pinned: bool,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    cmds::mail::set_message_pinned(account_id, folder, uid, pinned, &cache).await
}

#[tauri::command]
pub async fn set_message_priority(
    account_id: String,
    folder: String,
    uid: u32,
    priority: Option<String>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    cmds::mail::set_message_priority(account_id, folder, uid, priority, &cache).await
}

#[tauri::command]
pub async fn set_message_read(
    account_id: String,
    folder: String,
    uid: u32,
    read: bool,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    cmds::mail::set_message_read(account_id, folder, uid, read, &cache, h.ctx.ui.as_ref()).await
}

#[tauri::command]
pub async fn set_message_reminder(
    account_id: String,
    folder: String,
    uid: u32,
    remind_at: Option<i64>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    cmds::mail::set_message_reminder(account_id, folder, uid, remind_at, &cache).await
}

#[tauri::command(async)]
pub fn list_message_reminders(
    until: i64,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<unkai_store::MessageReminder>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::mail::list_message_reminders(until, &h.ctx.cache)
}

#[tauri::command]
pub fn set_urlhaus_auth_key(
    key: String,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UrlhausError> {
    cmds::mail::set_urlhaus_auth_key(key, reg.shared())
}
