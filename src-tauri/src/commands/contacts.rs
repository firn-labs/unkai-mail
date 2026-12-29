//! Shims for `unkai_commands::contacts`, see [`super`].

use tauri::{AppHandle, State};
use unkai_commands as cmds;
use unkai_commands::contacts::{
    AddressbookSummary, ContactCategoryView, ContactGroupView, ContactInput, ContactPhoto,
    ImportContactsReport, MailingListView, SyncContactsReport,
};
use unkai_commands::support::SyncStatus;
use unkai_core::UnkaiError;
use unkai_core::models::Contact;

use crate::dialogs::pick_open_path;
use crate::granted_paths;
use crate::registry::{ProfileRegistry, profile_ctx};

#[tauri::command]
pub async fn add_contact_to_category(
    contact_id: String,
    category: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::contacts::add_contact_to_category(contact_id, category, &h.ctx.cache).await
}

#[tauri::command]
pub async fn create_contact(
    nc_id: String,
    addressbook_url: String,
    addressbook_name: String,
    input: ContactInput,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Contact, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::contacts::create_contact(
        nc_id,
        addressbook_url,
        addressbook_name,
        input,
        &h.ctx.cache,
    )
    .await
}

#[tauri::command]
pub async fn create_contact_group(
    nc_id: String,
    addressbook_url: String,
    addressbook_name: String,
    display_name: String,
    member_uids: Vec<String>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<ContactGroupView, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::contacts::create_contact_group(
        nc_id,
        addressbook_url,
        addressbook_name,
        display_name,
        member_uids,
        &h.ctx.cache,
    )
    .await
}

#[tauri::command]
pub async fn delete_contact(
    contact_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::contacts::delete_contact(contact_id, &h.ctx.cache).await
}

#[tauri::command]
pub async fn delete_contact_category(
    name: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::contacts::delete_contact_category(name, &h.ctx.cache).await
}

#[tauri::command]
pub async fn delete_contact_group(
    group_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::contacts::delete_contact_group(group_id, &h.ctx.cache).await
}

/// Let the user pick a picture for a contact and read it.
#[tauri::command]
pub async fn pick_contact_photo(
    app: AppHandle,
) -> Result<Option<cmds::contacts::PickedPhoto>, UnkaiError> {
    let filter = ("Image", &["png", "jpg", "jpeg", "gif", "webp"][..]);
    match pick_open_path(&app, "Choose photo", filter).await? {
        Some(path) => cmds::contacts::read_contact_photo(&path).await.map(Some),
        None => Ok(None),
    }
}

#[tauri::command]
pub async fn pick_contacts_file(app: AppHandle) -> Result<Option<String>, UnkaiError> {
    let filter = ("Contacts", &["vcf", "vcard", "csv"][..]);
    let picked = pick_open_path(&app, "Import contacts", filter).await?;
    Ok(picked.map(|path| granted_paths::grant(&path)))
}

#[tauri::command(async)]
pub fn get_contact_photo(
    contact_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Option<ContactPhoto>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::contacts::get_contact_photo(contact_id, &h.ctx.cache)
}

#[tauri::command(async)]
pub fn get_contacts(
    nc_id: Option<String>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<Contact>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::contacts::get_contacts(nc_id, &h.ctx.cache)
}

#[tauri::command(async)]
pub fn get_contacts_sync_status(
    nc_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<SyncStatus, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::contacts::get_contacts_sync_status(nc_id, &h.ctx.cache)
}

#[tauri::command]
pub async fn import_contacts_file(
    nc_id: String,
    addressbook_url: String,
    addressbook_name: String,
    path: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<ImportContactsReport, UnkaiError> {
    let path = granted_paths::check(path)?;
    let h = profile_ctx(&window, &reg)?;
    cmds::contacts::import_contacts_file(
        nc_id,
        addressbook_url,
        addressbook_name,
        path,
        &h.ctx.cache,
    )
    .await
}

#[tauri::command(async)]
pub fn list_contact_categories(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<ContactCategoryView>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::contacts::list_contact_categories(&h.ctx.cache)
}

#[tauri::command(async)]
pub fn list_contact_groups(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<ContactGroupView>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::contacts::list_contact_groups(&h.ctx.cache)
}

#[tauri::command]
pub async fn list_mailing_lists(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<MailingListView>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::contacts::list_mailing_lists(&h.ctx.cache).await
}

#[tauri::command]
pub async fn list_nextcloud_addressbooks(
    nc_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<AddressbookSummary>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::contacts::list_nextcloud_addressbooks(nc_id, &h.ctx.cache).await
}

#[tauri::command]
pub async fn remove_contact_from_category(
    contact_id: String,
    category: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::contacts::remove_contact_from_category(contact_id, category, &h.ctx.cache).await
}

#[tauri::command]
pub async fn rename_contact_category(
    old: String,
    new: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::contacts::rename_contact_category(old, new, &h.ctx.cache).await
}

#[tauri::command]
pub async fn rename_mailing_list(
    id: String,
    new_name: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::contacts::rename_mailing_list(id, new_name, &h.ctx.cache).await
}

#[tauri::command(async)]
pub fn search_contacts(
    query: String,
    limit: u32,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<Contact>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::contacts::search_contacts(query, limit, &h.ctx.cache)
}

#[tauri::command]
pub fn set_category_use_as_mailing_list(
    name: String,
    enabled: bool,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::contacts::set_category_use_as_mailing_list(name, enabled, &h.ctx.cache)
}

#[tauri::command]
pub fn set_contact_group_emoji(
    group_id: String,
    emoji: Option<String>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::contacts::set_contact_group_emoji(group_id, emoji, &h.ctx.cache)
}

#[tauri::command]
pub fn set_contact_group_hidden(
    group_id: String,
    hidden: bool,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::contacts::set_contact_group_hidden(group_id, hidden, &h.ctx.cache)
}

#[tauri::command]
pub fn set_mailing_list_emoji(
    id: String,
    emoji: Option<String>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::contacts::set_mailing_list_emoji(id, emoji, &h.ctx.cache)
}

#[tauri::command]
pub fn set_mailing_list_hidden(
    id: String,
    hidden: bool,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::contacts::set_mailing_list_hidden(id, hidden, &h.ctx.cache)
}

#[tauri::command]
pub async fn sync_nextcloud_contacts(
    nc_id: String,
    ask_again: Option<bool>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<SyncContactsReport, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::contacts::sync_nextcloud_contacts(nc_id, ask_again.unwrap_or(false), &h.ctx.cache).await
}

#[tauri::command]
pub async fn update_contact(
    contact_id: String,
    input: ContactInput,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Contact, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::contacts::update_contact(contact_id, input, &h.ctx.cache).await
}

#[tauri::command]
pub async fn update_contact_group(
    group_id: String,
    display_name: Option<String>,
    member_uids: Option<Vec<String>>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<ContactGroupView, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::contacts::update_contact_group(group_id, display_name, member_uids, &h.ctx.cache).await
}
