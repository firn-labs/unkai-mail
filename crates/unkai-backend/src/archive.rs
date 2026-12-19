//! Local archives (#658): mail that lives only in an archive's own
//! database.
//!
//! There is no server behind it.  The commands change the database
//! themselves as part of every action, so the write operations have
//! nothing left to do here and just succeed.

use async_trait::async_trait;
use unkai_core::UnkaiError;
use unkai_core::models::{Email, Folder};
use unkai_imap::{EnvelopeBatch, OlderEnvelopeBatch};
use unkai_store::Cache;

use crate::{BackendKind, MailBackend};

pub(crate) struct ArchiveBackend {
    account_id: String,
    cache: Cache,
}

impl ArchiveBackend {
    pub(crate) fn new(account_id: &str, cache: &Cache) -> Self {
        Self {
            account_id: account_id.to_string(),
            cache: cache.clone(),
        }
    }
}

#[async_trait]
impl MailBackend for ArchiveBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Archive
    }

    async fn list_folders(&mut self) -> Result<Vec<Folder>, UnkaiError> {
        Ok(self.cache.get_folders(&self.account_id)?)
    }

    async fn fetch_envelopes(
        &mut self,
        folder: &str,
        limit: u32,
        _since_uid: Option<u32>,
    ) -> Result<EnvelopeBatch, UnkaiError> {
        Ok(EnvelopeBatch {
            uidvalidity: None,
            envelopes: self.cache.get_envelopes(&self.account_id, folder, limit)?,
        })
    }

    async fn fetch_message(
        &mut self,
        folder: &str,
        uid: u32,
        _account_id: &str,
    ) -> Result<Email, UnkaiError> {
        self.cache
            .get_message(&self.account_id, folder, uid)?
            .ok_or(UnkaiError::MessageGone)
    }

    async fn fetch_message_with_raw(
        &mut self,
        folder: &str,
        uid: u32,
        account_id: &str,
    ) -> Result<(Email, Option<Vec<u8>>), UnkaiError> {
        // The keys a signature is checked against are in the profile's
        // main cache, out of reach here.  Without the raw bytes the
        // message keeps its neutral "signed" chip.
        Ok((self.fetch_message(folder, uid, account_id).await?, None))
    }

    async fn fetch_raw_message(&mut self, folder: &str, uid: u32) -> Result<Vec<u8>, UnkaiError> {
        self.cache
            .get_raw_message(&self.account_id, folder, uid)?
            .ok_or(UnkaiError::MessageGone)
    }

    async fn set_read(&mut self, _folder: &str, _uid: u32, _read: bool) -> Result<(), UnkaiError> {
        Ok(())
    }

    async fn set_flagged(
        &mut self,
        _folder: &str,
        _uid: u32,
        _flagged: bool,
    ) -> Result<(), UnkaiError> {
        Ok(())
    }

    async fn mark_as_answered(&mut self, _folder: &str, _uid: u32) -> Result<(), UnkaiError> {
        Ok(())
    }

    async fn mark_all_as_read(&mut self, _folder: &str) -> Result<(), UnkaiError> {
        Ok(())
    }

    async fn fetch_older_envelopes(
        &mut self,
        folder: &str,
        before_uid: u32,
        limit: u32,
    ) -> Result<OlderEnvelopeBatch, UnkaiError> {
        let envelopes =
            self.cache
                .get_older_envelopes(&self.account_id, folder, before_uid, limit)?;
        // A short page is the last one.
        let oldest = envelopes.iter().map(|e| e.uid).min();
        let next_before_uid = match oldest {
            Some(uid) if envelopes.len() >= limit as usize => uid,
            _ => 1,
        };
        Ok(OlderEnvelopeBatch {
            envelopes,
            next_before_uid,
        })
    }

    async fn fetch_attachment(
        &mut self,
        folder: &str,
        uid: u32,
        part_id: u32,
    ) -> Result<Vec<u8>, UnkaiError> {
        unkai_imap::attachment(&self.fetch_raw_message(folder, uid).await?, part_id)
    }

    async fn fetch_calendar_payload(
        &mut self,
        folder: &str,
        uid: u32,
    ) -> Result<Option<Vec<u8>>, UnkaiError> {
        unkai_imap::calendar_payload(&self.fetch_raw_message(folder, uid).await?)
    }

    async fn delete_message(&mut self, _folder: &str, _uid: u32) -> Result<(), UnkaiError> {
        Ok(())
    }
}
