//! Helpers shared by more than one domain module (#476).
//!
//! The rule for landing here rather than in a domain module is simply
//! "more than one domain calls it" — account/connection loading, the
//! DAV write helpers that both contacts and calendar go through, and
//! the folder-role pickers compose and mail both need.

use serde::Serialize;
pub use unkai_backend::dav_write::{
    LOCAL_ADDRESSBOOK_NAME, dav_create_contact_for, dav_create_event_for, dav_update_event_for,
    local_addressbook_url,
};
pub use unkai_backend::nextcloud::{
    ensure_user_id, load_dav_account, load_nextcloud_account, nextcloud_session, session_of,
};
use unkai_core::UnkaiError;
use unkai_core::mail_util::FolderRole;
use unkai_core::models::Account;
use unkai_store::Cache;
use unkai_store::account_store;

/// Aggregate sync status for the Settings UI's Contacts and
/// Calendars rows. Both surfaces want the same shape: when did we
/// last successfully sync, and what's the cached count? — so we
/// share the struct and reuse the `SyncStatusRow` Svelte component.
#[derive(Debug, Clone, Serialize)]
pub struct SyncStatus {
    /// RFC 3339 timestamp of the most recent successful sync across
    /// every addressbook / calendar for this account, or `None` if
    /// the account has never finished one. The frontend formats it
    /// relative ("12m ago" / "Synced just now").
    pub last_synced_at: Option<String>,
    /// Cached row count for this account (contacts or calendars).
    /// Mostly informational — the row title carries the meaningful
    /// "are we up to date?" signal.
    pub count: u32,
}

/// Look up an account by ID, or return a helpful error. Takes a
/// `&Cache` because every account row now lives in SQLite (#60) and
/// we want every callsite to be explicit about which DB it's reading
/// from rather than hiding a global behind a free function.
pub fn load_account(cache: &Cache, id: &str) -> Result<Account, UnkaiError> {
    account_store::load_accounts(cache)?
        .into_iter()
        .find(|a| a.id == id)
        .ok_or_else(|| UnkaiError::Other(format!("no account with id '{id}'")))
}

/// Did this delete_message result leave the cache holding a definitely-
/// stale row for the target UID? True when the server confirmed the
/// delete (Ok) *or* reported the UID isn't there (the probe error we
/// added to `delete_message`) — in both cases the cached envelope
/// should come out.
pub fn should_clean_cache_for_delete(result: &Result<(), UnkaiError>) -> bool {
    matches!(result, Ok(()) | Err(UnkaiError::MessageGone))
}

/// The folder an account uses for `role`, from the cached folder list.
pub fn folder_for(role: FolderRole, account_id: &str, cache: &Cache) -> Option<String> {
    role.find(&cache.get_folders(account_id).ok()?)
}
