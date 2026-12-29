//! Shims for `unkai_commands::crypto`, see [`super`].

use tauri::State;
use tauri::ipc::Response;
use unkai_commands as cmds;
use unkai_commands::crypto::{PgpKeyStatus, PgpPublicKeyDto, SmimeCertDto, SmimeCertStatus};
use unkai_commands::crypto_bridge::KeySource;
use unkai_core::UnkaiError;
use unkai_core::models::Email;

use super::raw;
use crate::registry::{ProfileRegistry, profile_ctx};

#[tauri::command]
pub async fn decrypt_message(
    account_id: String,
    folder: String,
    uid: u32,
    pgp_passphrase: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Email, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    let keys = KeySource::new(&account_id, &h.ctx.cache)?;
    cmds::crypto::decrypt_message(account_id, folder, uid, pgp_passphrase, &cache, &keys).await
}

#[tauri::command]
pub async fn download_decrypted_attachment(
    account_id: String,
    folder: String,
    uid: u32,
    part_id: u32,
    pgp_passphrase: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Response, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    let keys = KeySource::new(&account_id, &h.ctx.cache)?;
    let bytes = cmds::crypto::download_decrypted_attachment(
        account_id,
        folder,
        uid,
        part_id,
        pgp_passphrase,
        &cache,
        &keys,
    )
    .await?;
    Ok(raw(bytes))
}

#[tauri::command(async)]
pub fn pgp_disable_unlock_automatically(account_id: String) -> Result<(), UnkaiError> {
    cmds::crypto::pgp_disable_unlock_automatically(account_id)
}

#[tauri::command(async)]
pub fn pgp_enable_unlock_automatically(
    account_id: String,
    passphrase: String,
) -> Result<(), UnkaiError> {
    cmds::crypto::pgp_enable_unlock_automatically(account_id, passphrase)
}

#[tauri::command(async)]
pub fn pgp_get_account_key_status(
    account_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<PgpKeyStatus, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::crypto::pgp_get_account_key_status(account_id, &h.ctx.cache)
}

#[tauri::command(async)]
pub fn pgp_get_keys_for_email(
    email: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<PgpPublicKeyDto>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::crypto::pgp_get_keys_for_email(email, &h.ctx.cache)
}

#[tauri::command(async)]
pub fn pgp_has_unlock_automatically(account_id: String) -> Result<bool, UnkaiError> {
    cmds::crypto::pgp_has_unlock_automatically(account_id)
}

#[tauri::command]
pub async fn pgp_import_private_key(
    account_id: String,
    armored_key: String,
    passphrase: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<String, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::crypto::pgp_import_private_key(
        account_id,
        armored_key,
        passphrase,
        &h.ctx.cache,
        &h.sync_notify,
    )
    .await
}

#[tauri::command(async)]
pub fn pgp_import_public_key(
    armored_key: String,
    email_hint: Option<String>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<String, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::crypto::pgp_import_public_key(armored_key, email_hint, &h.ctx.cache)
}

#[tauri::command(async)]
pub fn pgp_list_public_keys(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<PgpPublicKeyDto>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::crypto::pgp_list_public_keys(&h.ctx.cache)
}

#[tauri::command(async)]
pub fn pgp_remove_private_key(
    account_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::crypto::pgp_remove_private_key(account_id, &h.ctx.cache, &h.sync_notify)
}

#[tauri::command(async)]
pub fn pgp_remove_public_key(
    fingerprint: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::crypto::pgp_remove_public_key(fingerprint, &h.ctx.cache)
}

#[tauri::command(async)]
pub fn smime_disable_unlock_automatically(account_id: String) -> Result<(), UnkaiError> {
    cmds::crypto::smime_disable_unlock_automatically(account_id)
}

#[tauri::command(async)]
pub fn smime_enable_unlock_automatically(
    account_id: String,
    passphrase: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::crypto::smime_enable_unlock_automatically(account_id, passphrase, &h.ctx.cache)
}

#[tauri::command(async)]
pub fn smime_get_account_cert_status(
    account_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<SmimeCertStatus, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::crypto::smime_get_account_cert_status(account_id, &h.ctx.cache)
}

#[tauri::command(async)]
pub fn smime_get_certs_for_email(
    email: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<SmimeCertDto>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::crypto::smime_get_certs_for_email(email, &h.ctx.cache)
}

#[tauri::command(async)]
pub fn smime_has_unlock_automatically(account_id: String) -> Result<bool, UnkaiError> {
    cmds::crypto::smime_has_unlock_automatically(account_id)
}

#[tauri::command(async)]
pub fn smime_import_pkcs12(
    account_id: String,
    pkcs12_base64: String,
    passphrase: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<String, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::crypto::smime_import_pkcs12(
        account_id,
        pkcs12_base64,
        passphrase,
        &h.ctx.cache,
        &h.sync_notify,
    )
}

#[tauri::command(async)]
pub fn smime_import_public_cert(
    cert_data: String,
    email_hint: Option<String>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<String, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::crypto::smime_import_public_cert(cert_data, email_hint, &h.ctx.cache)
}

#[tauri::command(async)]
pub fn smime_list_public_certs(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<SmimeCertDto>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::crypto::smime_list_public_certs(&h.ctx.cache)
}

#[tauri::command(async)]
pub fn smime_remove_private_cert(
    account_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::crypto::smime_remove_private_cert(account_id, &h.ctx.cache, &h.sync_notify)
}

#[tauri::command(async)]
pub fn smime_remove_public_cert(
    fingerprint: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::crypto::smime_remove_public_cert(fingerprint, &h.ctx.cache)
}

/// Can mail of this account or archive be decrypted without asking for a
/// passphrase?
#[tauri::command(async)]
pub fn unlocks_automatically(
    account_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<bool, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    KeySource::new(&account_id, &h.ctx.cache)?.unlocks_automatically()
}

#[tauri::command]
pub async fn try_auto_decrypt_message(
    account_id: String,
    folder: String,
    uid: u32,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Option<Email>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    let keys = KeySource::new(&account_id, &h.ctx.cache)?;
    cmds::crypto::try_auto_decrypt_message(account_id, folder, uid, &cache, &keys).await
}
