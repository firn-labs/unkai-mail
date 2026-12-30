//! Unkai Store — local data persistence and caching.
//!
//! Handles offline storage, caching of emails/contacts/events,
//! and account credential management via the OS keychain.

pub mod account_store;
pub mod app_settings;
pub mod archives;
pub mod cache;
pub mod credentials;
pub mod fido;
mod json_file;
pub mod link_check;
pub mod nextcloud_store;
pub mod paths;
pub mod profiles;
mod secret;
pub mod set_aside;
pub mod settings_bundle;
pub mod settings_sync;
pub mod shared_cache;
#[cfg(feature = "test-support")]
pub mod test_support;

pub use archives::{ArchiveStore, NewArchive};
pub use cache::{
    Cache, CompleteMessage, DueMessageReminder, MessageReminder, OutboxClaim, OutboxEnqueue,
    OutboxRow, SentReceiptStatus,
};
pub use paths::ProfilePaths;
pub use shared_cache::SharedCache;
