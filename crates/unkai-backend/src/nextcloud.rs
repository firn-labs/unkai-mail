//! Loading Nextcloud / DAV accounts, for the app and the MCP server.

use unkai_core::UnkaiError;
use unkai_core::models::NextcloudAccount;
use unkai_nextcloud::Session;
use unkai_store::{Cache, credentials, nextcloud_store};

pub fn load_nextcloud_account(cache: &Cache, nc_id: &str) -> Result<NextcloudAccount, UnkaiError> {
    nextcloud_store::load_accounts(cache)?
        .into_iter()
        .find(|a| a.id == nc_id)
        .ok_or_else(|| UnkaiError::Other(format!("no Nextcloud account with id '{nc_id}'")))
}

/// Like [`load_nextcloud_account`], for everything that builds a URL
/// with the user in it: DAV collections, Files and the user's groups.
///
/// Those URLs need Nextcloud's user ID (#679). Connections saved before
/// it was stored get it here, once. If the server can't be asked, the
/// login name stands in and the next call tries again.
pub async fn load_dav_account(cache: &Cache, nc_id: &str) -> Result<NextcloudAccount, UnkaiError> {
    let mut account = load_nextcloud_account(cache, nc_id)?;
    ensure_user_id(cache, &mut account).await;
    Ok(account)
}

/// A signed-in connection to one of the user's Nextclouds.
pub async fn nextcloud_session(cache: &Cache, nc_id: &str) -> Result<Session, UnkaiError> {
    session_of(&load_dav_account(cache, nc_id).await?)
}

/// The same for an account that is already loaded.
pub fn session_of(account: &NextcloudAccount) -> Result<Session, UnkaiError> {
    Session::new(account, &credentials::get_nextcloud_password(&account.id)?)
}

/// The lookup behind [`load_dav_account`], for callers that already
/// hold the account.
pub async fn ensure_user_id(cache: &Cache, account: &mut NextcloudAccount) {
    if !account.is_nextcloud() || account.user_id.is_some() {
        return;
    }
    let looked_up = async {
        let session = session_of(account)?;
        let profile = unkai_nextcloud::fetch_current_user(&session).await?;
        let user_id = profile
            .user_id
            .ok_or_else(|| UnkaiError::Protocol("user info has no id".into()))?;
        nextcloud_store::set_user_id(cache, &account.id, &user_id)?;
        Ok::<_, UnkaiError>(user_id)
    }
    .await;
    match looked_up {
        Ok(user_id) => account.user_id = Some(user_id),
        Err(e) => tracing::warn!("no user ID for {}, using the login name: {e}", account.id),
    }
}
