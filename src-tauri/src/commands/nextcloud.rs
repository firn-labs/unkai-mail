//! Shims for `unkai_commands::nextcloud`, see [`super`].

use tauri::State;
use tauri::ipc::Response;
use unkai_commands as cmds;
use unkai_commands::nextcloud::{
    NextcloudFormRow, NextcloudGroupView, NextcloudShareResult, NextcloudShareRow,
    NextcloudUserLookup,
};
use unkai_core::UnkaiError;
use unkai_core::bytes::Bytes;
use unkai_core::models::NextcloudAccount;
use unkai_nextcloud::{FileEntry, LoginFlowInit};

use super::raw;
use crate::registry::{ProfileRegistry, profile_ctx};

#[allow(clippy::too_many_arguments)] // Tauri command: each arg maps to a frontend invoke parameter
#[tauri::command]
pub async fn add_dav_account(
    display_name: String,
    server_url: String,
    username: String,
    password: String,
    use_contacts: bool,
    use_calendars: bool,
    trusted_certs: Option<Vec<unkai_core::models::TrustedCert>>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<NextcloudAccount, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::nextcloud::add_dav_account(
        display_name,
        server_url,
        username,
        password,
        use_contacts,
        use_calendars,
        trusted_certs,
        &h.ctx.cache,
    )
    .await
}

#[tauri::command]
pub fn add_local_dav_account(
    display_name: String,
    use_contacts: bool,
    use_calendars: bool,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<NextcloudAccount, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::nextcloud::add_local_dav_account(display_name, use_contacts, use_calendars, &h.ctx.cache)
}

#[tauri::command]
pub async fn create_nextcloud_directory(
    nc_id: String,
    path: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::nextcloud::create_nextcloud_directory(nc_id, path, &h.ctx.cache).await
}

#[tauri::command]
pub async fn create_nextcloud_form(
    nc_id: String,
    title: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<NextcloudFormRow, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::nextcloud::create_nextcloud_form(nc_id, title, &h.ctx.cache).await
}

#[allow(clippy::too_many_arguments)] // Tauri command: invoke parameters plus the profile-routing pair
#[tauri::command]
pub async fn create_nextcloud_share(
    nc_id: String,
    path: String,
    password: Option<String>,
    label: Option<String>,
    permissions: Option<u8>,
    expire_date: Option<String>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<NextcloudShareResult, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::nextcloud::create_nextcloud_share(
        nc_id,
        path,
        password,
        label,
        permissions,
        expire_date,
        &h.ctx.cache,
    )
    .await
}

#[tauri::command]
pub async fn delete_nextcloud_form(
    nc_id: String,
    form_id: i64,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::nextcloud::delete_nextcloud_form(nc_id, form_id, &h.ctx.cache).await
}

#[tauri::command]
pub async fn delete_nextcloud_share(
    nc_id: String,
    share_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::nextcloud::delete_nextcloud_share(nc_id, share_id, &h.ctx.cache).await
}

#[tauri::command]
pub async fn download_nextcloud_file(
    nc_id: String,
    path: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Response, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let bytes = cmds::nextcloud::download_nextcloud_file(nc_id, path, &h.ctx.cache).await?;
    Ok(raw(bytes))
}

#[tauri::command]
pub async fn find_nextcloud_user_by_email(
    nc_id: String,
    email: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Option<NextcloudUserLookup>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::nextcloud::find_nextcloud_user_by_email(nc_id, email, &h.ctx.cache).await
}

#[tauri::command(async)]
pub fn get_nextcloud_accounts(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<NextcloudAccount>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::nextcloud::get_nextcloud_accounts(&h.ctx.cache)
}

#[tauri::command]
pub async fn get_nextcloud_user_email(
    nc_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Option<String>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::nextcloud::get_nextcloud_user_email(nc_id, &h.ctx.cache).await
}

#[tauri::command]
pub async fn list_nextcloud_files(
    nc_id: String,
    path: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<FileEntry>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::nextcloud::list_nextcloud_files(nc_id, path, &h.ctx.cache).await
}

#[tauri::command]
pub async fn list_nextcloud_groups(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<NextcloudGroupView>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::nextcloud::list_nextcloud_groups(&h.ctx.cache).await
}

#[tauri::command]
pub async fn ensure_nextcloud_form_link(
    nc_id: String,
    form_id: i64,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<String, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::nextcloud::ensure_nextcloud_form_link(nc_id, form_id, &h.ctx.cache).await
}

#[tauri::command]
pub async fn list_nextcloud_forms(
    nc_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<NextcloudFormRow>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::nextcloud::list_nextcloud_forms(nc_id, &h.ctx.cache).await
}

#[tauri::command]
pub async fn list_nextcloud_shares(
    nc_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<NextcloudShareRow>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::nextcloud::list_nextcloud_shares(nc_id, &h.ctx.cache).await
}

#[tauri::command]
pub async fn nextcloud_file_preview(
    nc_id: String,
    path: String,
    size: Option<u32>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Response, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let bytes = cmds::nextcloud::nextcloud_file_preview(nc_id, path, size, &h.ctx.cache).await?;
    Ok(raw(bytes.unwrap_or_default()))
}

#[tauri::command]
pub async fn poll_nextcloud_login(
    poll_endpoint: String,
    poll_token: String,
    trusted_certs: Option<Vec<unkai_core::models::TrustedCert>>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Option<NextcloudAccount>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::nextcloud::poll_nextcloud_login(poll_endpoint, poll_token, trusted_certs, &h.ctx.cache)
        .await
}

#[tauri::command]
pub async fn refresh_nextcloud_capabilities(
    nc_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<NextcloudAccount, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::nextcloud::refresh_nextcloud_capabilities(nc_id, &h.ctx.cache).await
}

#[tauri::command]
pub fn remove_nextcloud_account(
    id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::nextcloud::remove_nextcloud_account(id, &h.ctx.cache)
}

#[tauri::command]
pub async fn start_nextcloud_login(
    server_url: String,
    trusted_certs: Option<Vec<unkai_core::models::TrustedCert>>,
) -> Result<LoginFlowInit, UnkaiError> {
    cmds::nextcloud::start_nextcloud_login(server_url, trusted_certs).await
}

#[tauri::command]
pub fn update_nextcloud_account_trusted_certs(
    nc_id: String,
    trusted_certs: Vec<unkai_core::models::TrustedCert>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<NextcloudAccount, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::nextcloud::update_nextcloud_account_trusted_certs(nc_id, trusted_certs, &h.ctx.cache)
}

#[tauri::command]
pub async fn update_nextcloud_share(
    nc_id: String,
    share_id: String,
    password: Option<String>,
    permissions: Option<u8>,
    expire_date: Option<String>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::nextcloud::update_nextcloud_share(
        nc_id,
        share_id,
        password,
        permissions,
        expire_date,
        &h.ctx.cache,
    )
    .await
}

#[tauri::command]
pub async fn update_nextcloud_share_label(
    nc_id: String,
    share_id: String,
    label: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::nextcloud::update_nextcloud_share_label(nc_id, share_id, label, &h.ctx.cache).await
}

#[tauri::command]
pub async fn upload_to_nextcloud(
    nc_id: String,
    path: String,
    data: Bytes,
    content_type: Option<String>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<String, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::nextcloud::upload_to_nextcloud(nc_id, path, data.0, content_type, &h.ctx.cache).await
}
