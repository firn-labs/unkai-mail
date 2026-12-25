//! JMAP: reading, flags and attachments.  Everything else falls back to
//! the trait's "not yet implemented" defaults.

use std::collections::HashMap;

use async_trait::async_trait;
use unkai_core::UnkaiError;
use unkai_core::models::{Email, Folder};
use unkai_imap::{EnvelopeBatch, FlagSnapshot};
use unkai_jmap::{JmapClient, RawMessage};
use unkai_store::Cache;

use crate::{BackendKind, MailBackend};

/// Stands in for IMAP's `UIDVALIDITY`.  The UIDs come from our own cache
/// and stay valid forever, so this never changes.  It only has to differ
/// from what an IMAP server might use: when an account switches from one
/// protocol to the other, its folders must be loaded again.
const UIDVALIDITY: u32 = u32::MAX;

/// Puts JMAP behind the interface of the other mail sources, which know
/// a message by folder and number (see `unkai_store`'s `jmap_ids`).
pub struct JmapBackend {
    client: JmapClient,
    cache: Cache,
    account_id: String,
    /// Folder name to mailbox ID.
    mailboxes: HashMap<String, String>,
}

impl JmapBackend {
    pub fn new(client: JmapClient, cache: &Cache, account_id: &str) -> Self {
        Self {
            client,
            cache: cache.clone(),
            account_id: account_id.to_string(),
            mailboxes: HashMap::new(),
        }
    }

    async fn mailbox(&mut self, folder: &str) -> Result<String, UnkaiError> {
        if let Some(id) = self.mailboxes.get(folder) {
            return Ok(id.clone());
        }
        let id = self.client.mailbox_id(folder).await?;
        self.mailboxes.insert(folder.to_string(), id.clone());
        Ok(id)
    }

    /// The JMAP ID behind a UID from the cache.
    async fn message_id(&mut self, folder: &str, uid: u32) -> Result<String, UnkaiError> {
        let known = self
            .cache
            .get_sync_state(&self.account_id, folder)?
            .and_then(|state| state.uidvalidity);
        if known.is_some_and(|known| known != UIDVALIDITY) {
            return Err(UnkaiError::Protocol(format!(
                "The messages in '{folder}' are out of date. Refresh the folder and try again."
            )));
        }
        let mailbox = self.mailbox(folder).await?;
        self.cache
            .jmap_id(&self.account_id, &mailbox, uid)?
            .ok_or(UnkaiError::MessageGone)
    }

    /// The UIDs of `ids`, which are sorted newest first.  Messages we see
    /// for the first time get one.
    async fn uids(
        &self,
        mailbox: &str,
        ids: &[String],
    ) -> Result<HashMap<String, u32>, UnkaiError> {
        let known = self.cache.jmap_uids(&self.account_id, mailbox, ids)?;
        if known.len() == ids.len() {
            return Ok(known);
        }
        // Unknown messages next to known ones are new.  But if we know
        // none of them, there may be older ones we never saw, and those
        // must not get higher numbers later: they would look like new mail.
        let all = if known.is_empty() {
            self.client.all_ids(mailbox).await?
        } else {
            Vec::new()
        };
        let in_order = all.iter().rev().chain(ids.iter().rev());
        self.cache
            .assign_jmap_uids(&self.account_id, mailbox, in_order)?;
        Ok(self.cache.jmap_uids(&self.account_id, mailbox, ids)?)
    }

    async fn set_keyword(
        &mut self,
        folder: &str,
        uid: u32,
        keyword: &str,
        on: bool,
    ) -> Result<(), UnkaiError> {
        let id = self.message_id(folder, uid).await?;
        self.client.set_keyword(&id, keyword, on).await
    }

    async fn download(&mut self, folder: &str, uid: u32) -> Result<RawMessage, UnkaiError> {
        let id = self.message_id(folder, uid).await?;
        self.client.raw_message(&id).await
    }
}

#[async_trait]
impl MailBackend for JmapBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Jmap
    }

    async fn list_folders(&mut self) -> Result<Vec<Folder>, UnkaiError> {
        self.mailboxes.clear();
        self.client.list_folders().await
    }

    /// Always returns the newest `limit`, also those before `since_uid`:
    /// it costs nothing extra and brings their flags up to date.
    async fn fetch_envelopes(
        &mut self,
        folder: &str,
        limit: u32,
        _since_uid: Option<u32>,
    ) -> Result<EnvelopeBatch, UnkaiError> {
        // Another program may have replaced the folder since last time.
        self.mailboxes.remove(folder);
        let mailbox = self.mailbox(folder).await?;
        let ids = self.client.newest_ids(&mailbox, limit).await?;
        let uids = self.uids(&mailbox, &ids).await?;
        let mut found = self.client.envelopes(&ids).await?;
        let envelopes = ids
            .iter()
            .filter_map(|id| {
                let mut envelope = found.remove(id)?;
                envelope.uid = *uids.get(id)?;
                envelope.folder = folder.to_string();
                Some(envelope)
            })
            .collect();
        Ok(EnvelopeBatch {
            uidvalidity: Some(UIDVALIDITY),
            envelopes,
        })
    }

    async fn fetch_message(
        &mut self,
        folder: &str,
        uid: u32,
        account_id: &str,
    ) -> Result<Email, UnkaiError> {
        self.fetch_message_with_raw(folder, uid, account_id)
            .await
            .map(|(email, _raw)| email)
    }

    async fn fetch_message_with_raw(
        &mut self,
        folder: &str,
        uid: u32,
        account_id: &str,
    ) -> Result<(Email, Option<Vec<u8>>), UnkaiError> {
        let raw = self.download(folder, uid).await?;
        let mut email =
            unkai_imap::parse_received_message(&raw.bytes, account_id, folder, uid, raw.received)?;
        email.is_read = raw.is_read;
        email.is_starred = raw.is_starred;
        Ok((email, Some(raw.bytes)))
    }

    async fn fetch_raw_message(&mut self, folder: &str, uid: u32) -> Result<Vec<u8>, UnkaiError> {
        Ok(self.download(folder, uid).await?.bytes)
    }

    async fn fetch_attachment(
        &mut self,
        folder: &str,
        uid: u32,
        part_id: u32,
    ) -> Result<Vec<u8>, UnkaiError> {
        unkai_imap::attachment(&self.download(folder, uid).await?.bytes, part_id)
    }

    async fn fetch_calendar_payload(
        &mut self,
        folder: &str,
        uid: u32,
    ) -> Result<Option<Vec<u8>>, UnkaiError> {
        unkai_imap::calendar_payload(&self.download(folder, uid).await?.bytes)
    }

    async fn set_read(&mut self, folder: &str, uid: u32, read: bool) -> Result<(), UnkaiError> {
        self.set_keyword(folder, uid, "$seen", read).await
    }

    async fn set_flagged(
        &mut self,
        folder: &str,
        uid: u32,
        flagged: bool,
    ) -> Result<(), UnkaiError> {
        self.set_keyword(folder, uid, "$flagged", flagged).await
    }

    async fn mark_as_answered(&mut self, folder: &str, uid: u32) -> Result<(), UnkaiError> {
        self.set_keyword(folder, uid, "$answered", true).await
    }

    async fn list_all_uids(&mut self, folder: &str) -> Result<Vec<u32>, UnkaiError> {
        let mailbox = self.mailbox(folder).await?;
        let ids = self.client.all_ids(&mailbox).await?;
        // Without a UID a message isn't in the cache either.
        let uids = self.cache.jmap_uids(&self.account_id, &mailbox, &ids)?;
        Ok(uids.into_values().collect())
    }

    async fn fetch_flags(
        &mut self,
        folder: &str,
        uids: &[u32],
    ) -> Result<Vec<FlagSnapshot>, UnkaiError> {
        let mailbox = self.mailbox(folder).await?;
        let mut by_id = HashMap::with_capacity(uids.len());
        for &uid in uids {
            if let Some(id) = self.cache.jmap_id(&self.account_id, &mailbox, uid)? {
                by_id.insert(id, uid);
            }
        }
        let ids: Vec<String> = by_id.keys().cloned().collect();
        let keywords = self.client.keywords(&ids).await?;
        Ok(keywords
            .into_iter()
            .filter_map(|(id, keywords)| {
                Some(FlagSnapshot {
                    uid: *by_id.get(&id)?,
                    is_read: keywords.is_read,
                    is_starred: keywords.is_starred,
                    is_answered: keywords.is_answered,
                })
            })
            .collect())
    }
}
