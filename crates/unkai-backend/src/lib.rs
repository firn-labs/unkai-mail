//! Unkai backend — one interface over every place mail can live (#658).
//!
//! The application layer talks to a [`MailBackend`] and never asks which
//! protocol is behind it.  Adding a mail source means implementing the
//! trait and adding a [`BackendKind`]; the commands stay untouched.
//!
//! Four pieces:
//!
//! - [`BackendKind`] answers "what can this account do?" without a
//!   connection.  Commands check [`BackendKind::require`] *before* they
//!   touch the cache, so an unsupported action leaves no trace.
//! - [`Connector`] holds the resolved credentials, or the open database
//!   of a local archive.  Splitting it from the
//!   network step lets a command fail on a missing password before it
//!   hides rows optimistically.
//! - [`MailBackend`] is the open connection.  Every operation defaults to
//!   "not supported", so a backend only implements what it really has.
//! - The connection pool behind [`connect`].  `logout` hands a healthy
//!   connection back for the next command instead of closing it, because
//!   TCP + TLS + LOGIN costs far more than most commands themselves.
//!
//! Beside that stands what the app and the MCP server share for
//! groupware accounts, which have no `MailBackend`: [`nextcloud`] loads
//! them, [`calendar`] and [`dav_write`] read and change their objects, and
//! [`server_answers`] remembers what a server refused.  [`drafts`] builds
//! drafts for both, encrypted with [`crypto_bridge`] if they have to be.
//!
//! ```ignore
//! BackendKind::of(&account).require(Operation::Delete)?;
//! let mut backend = unkai_backend::connect(&account, &cache).await?;
//! let result = backend.delete_message("INBOX", 42).await;
//! let _ = backend.logout().await;
//! ```

mod archive;
pub mod calendar;
mod connect;
pub mod contact_keys;
pub mod crypto_bridge;
pub mod dav_write;
pub mod drafts;
mod imap;
mod jmap;
mod kind;
pub mod nextcloud;
mod pool;
mod search;
pub mod server_answers;

use std::collections::HashSet;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use unkai_core::UnkaiError;
use unkai_core::models::{Email, Folder};
use unkai_core::search::MailQuery;

pub use connect::{Connector, connect};
pub use jmap::JmapBackend;
pub use kind::{BackendKind, Operation};
pub use search::{SearchPage, SearchPosition, find_by_message_id, search_folders, search_start};
pub use unkai_imap::{EnvelopeBatch, FlagSnapshot, OlderEnvelopeBatch};

/// An open connection to one mail source.
///
/// Methods take `&mut self` because IMAP is a stateful session; stateless
/// backends simply don't use the exclusivity.
///
/// The defaults return the same error [`BackendKind::require`] would.
/// When you implement an operation, also list it in
/// [`BackendKind::supports`] — that is what commands consult up front.
#[async_trait]
pub trait MailBackend: Send {
    fn kind(&self) -> BackendKind;

    // ── Reading: every backend has to provide these ─────────────

    async fn list_folders(&mut self) -> Result<Vec<Folder>, UnkaiError>;

    /// The newest `limit` envelopes, or only those above `since_uid` on
    /// backends that can fetch incrementally.  The others ignore it.
    async fn fetch_envelopes(
        &mut self,
        folder: &str,
        limit: u32,
        since_uid: Option<u32>,
    ) -> Result<EnvelopeBatch, UnkaiError>;

    async fn fetch_message(
        &mut self,
        folder: &str,
        uid: u32,
        account_id: &str,
    ) -> Result<Email, UnkaiError>;

    /// The message plus the wire bytes a signature check needs.
    ///
    /// The bytes are only guaranteed for signed messages, because some
    /// backends have to pay an extra download for them.  `None` on a
    /// signed message means that download failed.
    async fn fetch_message_with_raw(
        &mut self,
        folder: &str,
        uid: u32,
        account_id: &str,
    ) -> Result<(Email, Option<Vec<u8>>), UnkaiError>;

    /// The complete RFC 5322 message.
    async fn fetch_raw_message(&mut self, folder: &str, uid: u32) -> Result<Vec<u8>, UnkaiError>;

    // ── Flags ───────────────────────────────────────────────────

    async fn set_read(&mut self, _folder: &str, _uid: u32, _read: bool) -> Result<(), UnkaiError> {
        Err(self.kind().unsupported(Operation::SetFlags))
    }

    async fn set_flagged(
        &mut self,
        _folder: &str,
        _uid: u32,
        _flagged: bool,
    ) -> Result<(), UnkaiError> {
        Err(self.kind().unsupported(Operation::SetFlags))
    }

    async fn mark_as_answered(&mut self, _folder: &str, _uid: u32) -> Result<(), UnkaiError> {
        Err(self.kind().unsupported(Operation::SetFlags))
    }

    async fn mark_all_as_read(&mut self, _folder: &str) -> Result<(), UnkaiError> {
        Err(self.kind().unsupported(Operation::MarkFolderRead))
    }

    // ── Reconciling the cache with the server ───────────────────

    async fn list_all_uids(&mut self, _folder: &str) -> Result<Vec<u32>, UnkaiError> {
        Err(self.kind().unsupported(Operation::Reconcile))
    }

    /// The UIDs of all unread messages in the folder, also of those that
    /// aren't in the cache.
    async fn list_unread_uids(&mut self, _folder: &str) -> Result<Vec<u32>, UnkaiError> {
        Err(self.kind().unsupported(Operation::Reconcile))
    }

    async fn fetch_flags(
        &mut self,
        _folder: &str,
        _uids: &[u32],
    ) -> Result<Vec<FlagSnapshot>, UnkaiError> {
        Err(self.kind().unsupported(Operation::Reconcile))
    }

    // ── Paging and search ───────────────────────────────────────

    async fn fetch_older_envelopes(
        &mut self,
        _folder: &str,
        _before_uid: u32,
        _limit: u32,
    ) -> Result<OlderEnvelopeBatch, UnkaiError> {
        Err(self.kind().unsupported(Operation::LoadOlder))
    }

    /// Search one folder on the server, for mail that isn't in the cache.
    ///
    /// Returns the matches with the highest UIDs and what to pass as
    /// `before_uid` for the next ones.  A folder in the query is ignored,
    /// and an empty query finds nothing.  Commands use [`search_folders`].
    async fn search_envelopes(
        &mut self,
        _folder: &str,
        _query: &MailQuery,
        _before_uid: Option<u32>,
        _limit: u32,
    ) -> Result<OlderEnvelopeBatch, UnkaiError> {
        Err(self.kind().unsupported(Operation::ServerSearch))
    }

    // ── Message parts ───────────────────────────────────────────

    async fn fetch_attachment(
        &mut self,
        _folder: &str,
        _uid: u32,
        _part_id: u32,
    ) -> Result<Vec<u8>, UnkaiError> {
        Err(self.kind().unsupported(Operation::FetchAttachment))
    }

    async fn fetch_calendar_payload(
        &mut self,
        _folder: &str,
        _uid: u32,
    ) -> Result<Option<Vec<u8>>, UnkaiError> {
        Err(self.kind().unsupported(Operation::FetchCalendar))
    }

    // ── Moving and deleting ─────────────────────────────────────

    async fn move_message(
        &mut self,
        _from_folder: &str,
        _uid: u32,
        _to_folder: &str,
    ) -> Result<(), UnkaiError> {
        Err(self.kind().unsupported(Operation::Move))
    }

    /// All-or-nothing: an error means no message may be treated as moved.
    async fn move_messages(
        &mut self,
        _from_folder: &str,
        _uids: &[u32],
        _to_folder: &str,
    ) -> Result<(), UnkaiError> {
        Err(self.kind().unsupported(Operation::Move))
    }

    /// Permanently delete one message (no detour through Trash).
    async fn delete_message(&mut self, _folder: &str, _uid: u32) -> Result<(), UnkaiError> {
        Err(self.kind().unsupported(Operation::Delete))
    }

    /// Permanently delete everything in a folder; returns how many.
    async fn delete_all_messages(&mut self, _folder: &str) -> Result<u32, UnkaiError> {
        Err(self.kind().unsupported(Operation::ClearFolder))
    }

    // ── Folder management ───────────────────────────────────────

    async fn create_folder(&mut self, _name: &str) -> Result<(), UnkaiError> {
        Err(self.kind().unsupported(Operation::CreateFolder))
    }

    async fn delete_folder(&mut self, _name: &str) -> Result<(), UnkaiError> {
        Err(self.kind().unsupported(Operation::DeleteFolder))
    }

    async fn rename_folder(&mut self, _from: &str, _to: &str) -> Result<(), UnkaiError> {
        Err(self.kind().unsupported(Operation::RenameFolder))
    }

    // ── Storing messages ────────────────────────────────────────

    /// Store a complete message.  `flags` are IMAP system flags.
    /// `received` is when it originally arrived; `None` means now.
    async fn append_message(
        &mut self,
        _folder: &str,
        _raw: &[u8],
        _flags: &[&str],
        _received: Option<DateTime<Utc>>,
    ) -> Result<(), UnkaiError> {
        Err(self.kind().unsupported(Operation::Append))
    }

    async fn find_uid_by_message_id(
        &mut self,
        _folder: &str,
        _message_id: &str,
    ) -> Result<Option<u32>, UnkaiError> {
        Err(self.kind().unsupported(Operation::Append))
    }

    /// The Message-IDs of everything in a folder, without the angle
    /// brackets, so an import can skip what is already there.
    async fn list_message_ids(&mut self, _folder: &str) -> Result<HashSet<String>, UnkaiError> {
        Err(self.kind().unsupported(Operation::Append))
    }

    /// Whether the connection still works.  Stateless backends always do.
    async fn check_alive(&mut self) -> Result<(), UnkaiError> {
        Ok(())
    }

    /// Finish with the connection.  Call it even after a failed command;
    /// a connection from [`connect`] then decides itself whether it is
    /// safe to keep for reuse.  Stateless backends have nothing to do.
    async fn logout(self: Box<Self>) -> Result<(), UnkaiError> {
        Ok(())
    }
}
