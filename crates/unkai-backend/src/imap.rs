//! IMAP: supports every operation.  Pure delegation to [`ImapClient`].

use std::collections::HashSet;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use unkai_core::UnkaiError;
use unkai_core::models::{Email, EmailEnvelope, Folder};
use unkai_imap::{EnvelopeBatch, FlagSnapshot, ImapClient, OlderEnvelopeBatch};

use crate::{BackendKind, MailBackend};

// Every call is written as `ImapClient::method(self, …)`.  Inherent
// methods win that lookup, so this can't recurse into the trait.
#[async_trait]
impl MailBackend for ImapClient {
    fn kind(&self) -> BackendKind {
        BackendKind::Imap
    }

    async fn list_folders(&mut self) -> Result<Vec<Folder>, UnkaiError> {
        ImapClient::list_folders(self).await
    }

    async fn fetch_envelopes(
        &mut self,
        folder: &str,
        limit: u32,
        since_uid: Option<u32>,
    ) -> Result<EnvelopeBatch, UnkaiError> {
        ImapClient::fetch_envelopes(self, folder, limit, since_uid).await
    }

    async fn fetch_message(
        &mut self,
        folder: &str,
        uid: u32,
        account_id: &str,
    ) -> Result<Email, UnkaiError> {
        ImapClient::fetch_message(self, folder, uid, account_id).await
    }

    async fn fetch_message_with_raw(
        &mut self,
        folder: &str,
        uid: u32,
        account_id: &str,
    ) -> Result<(Email, Option<Vec<u8>>), UnkaiError> {
        // One FETCH delivers both, so the bytes are always there.
        let (email, raw) =
            ImapClient::fetch_message_with_raw(self, folder, uid, account_id).await?;
        Ok((email, Some(raw)))
    }

    async fn fetch_raw_message(&mut self, folder: &str, uid: u32) -> Result<Vec<u8>, UnkaiError> {
        ImapClient::fetch_raw_message(self, folder, uid).await
    }

    async fn set_read(&mut self, folder: &str, uid: u32, read: bool) -> Result<(), UnkaiError> {
        if read {
            ImapClient::mark_as_read(self, folder, uid).await
        } else {
            ImapClient::mark_as_unread(self, folder, uid).await
        }
    }

    async fn set_flagged(
        &mut self,
        folder: &str,
        uid: u32,
        flagged: bool,
    ) -> Result<(), UnkaiError> {
        ImapClient::set_flagged(self, folder, uid, flagged).await
    }

    async fn mark_as_answered(&mut self, folder: &str, uid: u32) -> Result<(), UnkaiError> {
        ImapClient::mark_as_answered(self, folder, uid).await
    }

    async fn mark_all_as_read(&mut self, folder: &str) -> Result<(), UnkaiError> {
        ImapClient::mark_all_as_read(self, folder).await
    }

    async fn list_all_uids(&mut self, folder: &str) -> Result<Vec<u32>, UnkaiError> {
        ImapClient::list_all_uids(self, folder).await
    }

    async fn fetch_flags(
        &mut self,
        folder: &str,
        uids: &[u32],
    ) -> Result<Vec<FlagSnapshot>, UnkaiError> {
        ImapClient::fetch_flags(self, folder, uids).await
    }

    async fn fetch_older_envelopes(
        &mut self,
        folder: &str,
        before_uid: u32,
        limit: u32,
    ) -> Result<OlderEnvelopeBatch, UnkaiError> {
        ImapClient::fetch_older_envelopes(self, folder, before_uid, limit).await
    }

    async fn search_envelopes(
        &mut self,
        folder: &str,
        criterion: &str,
        before_uid: Option<u32>,
        limit: u32,
    ) -> Result<Vec<EmailEnvelope>, UnkaiError> {
        match before_uid {
            Some(uid) => {
                ImapClient::search_envelopes_older(self, folder, criterion, uid, limit).await
            }
            None => ImapClient::search_envelopes(self, folder, criterion, limit).await,
        }
    }

    async fn fetch_attachment(
        &mut self,
        folder: &str,
        uid: u32,
        part_id: u32,
    ) -> Result<Vec<u8>, UnkaiError> {
        ImapClient::fetch_attachment(self, folder, uid, part_id).await
    }

    async fn fetch_calendar_payload(
        &mut self,
        folder: &str,
        uid: u32,
    ) -> Result<Option<Vec<u8>>, UnkaiError> {
        ImapClient::fetch_calendar_payload(self, folder, uid).await
    }

    async fn move_message(
        &mut self,
        from_folder: &str,
        uid: u32,
        to_folder: &str,
    ) -> Result<(), UnkaiError> {
        ImapClient::move_message(self, from_folder, uid, to_folder).await
    }

    async fn move_messages(
        &mut self,
        from_folder: &str,
        uids: &[u32],
        to_folder: &str,
    ) -> Result<(), UnkaiError> {
        ImapClient::move_messages_batch(self, from_folder, uids, to_folder).await
    }

    async fn delete_message(&mut self, folder: &str, uid: u32) -> Result<(), UnkaiError> {
        ImapClient::delete_message(self, folder, uid).await
    }

    async fn delete_all_messages(&mut self, folder: &str) -> Result<u32, UnkaiError> {
        ImapClient::delete_all_messages(self, folder).await
    }

    async fn create_folder(&mut self, name: &str) -> Result<(), UnkaiError> {
        ImapClient::create_folder(self, name).await
    }

    async fn delete_folder(&mut self, name: &str) -> Result<(), UnkaiError> {
        ImapClient::delete_folder(self, name).await
    }

    async fn rename_folder(&mut self, from: &str, to: &str) -> Result<(), UnkaiError> {
        ImapClient::rename_folder(self, from, to).await
    }

    async fn append_message(
        &mut self,
        folder: &str,
        raw: &[u8],
        flags: &[&str],
        received: Option<DateTime<Utc>>,
    ) -> Result<(), UnkaiError> {
        ImapClient::append_message(self, folder, raw, flags, received).await
    }

    async fn list_message_ids(&mut self, folder: &str) -> Result<HashSet<String>, UnkaiError> {
        ImapClient::list_message_ids(self, folder).await
    }

    async fn find_uid_by_message_id(
        &mut self,
        folder: &str,
        message_id: &str,
    ) -> Result<Option<u32>, UnkaiError> {
        ImapClient::find_uid_by_message_id(self, folder, message_id).await
    }

    async fn check_alive(&mut self) -> Result<(), UnkaiError> {
        ImapClient::noop(self).await
    }

    async fn logout(self: Box<Self>) -> Result<(), UnkaiError> {
        ImapClient::logout(*self).await
    }
}
