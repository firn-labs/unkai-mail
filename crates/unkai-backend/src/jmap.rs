//! JMAP: everything but reading mail in the background, which falls back to
//! the trait's "not yet implemented".

use std::collections::{HashMap, HashSet};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use unkai_core::UnkaiError;
use unkai_core::models::{Email, EmailEnvelope, Folder};
use unkai_core::search::MailQuery;
use unkai_imap::{EnvelopeBatch, FlagSnapshot, OlderEnvelopeBatch};
use unkai_jmap::{JmapClient, RawMessage};
use unkai_store::Cache;

use crate::{BackendKind, MailBackend};

/// Stands in for IMAP's `UIDVALIDITY`.  The UIDs come from our own cache
/// and stay valid forever, so this never changes.  It only has to differ
/// from what an IMAP server might use: when an account switches from one
/// protocol to the other, its folders must be loaded again.
const UIDVALIDITY: u32 = u32::MAX;

/// From how many unread messages on their list is only loaded again if it
/// changed.  Finding that out takes a request too, so for a short list it
/// isn't worth it.
const LONG_LIST: usize = 500;

/// Puts JMAP behind the interface of the other mail sources, which know
/// a message by folder and number (see `unkai_store`'s `jmap_ids`).
pub struct JmapBackend {
    client: JmapClient,
    cache: Cache,
    account_id: String,
    /// Folder name to mailbox ID.
    mailboxes: HashMap<String, String>,
    /// The last long list of unread messages of a mailbox, with the
    /// server's state of it.  Connections are used again by the next poll.
    unread: HashMap<String, (String, Vec<String>)>,
}

impl JmapBackend {
    pub fn new(client: JmapClient, cache: &Cache, account_id: &str) -> Self {
        Self {
            client,
            cache: cache.clone(),
            account_id: account_id.to_string(),
            mailboxes: HashMap::new(),
            unread: HashMap::new(),
        }
    }

    async fn mailbox(&mut self, folder: &str) -> Result<String, UnkaiError> {
        if let Some(id) = self.mailboxes.get(folder) {
            return Ok(id.clone());
        }
        // The server lists all of them anyway, which helps if several
        // folders are searched.
        let (id, all) = self.client.find_mailbox(folder).await?;
        self.mailboxes.extend(all);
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
            self.client.all_ids(mailbox).await?.0
        } else {
            Vec::new()
        };
        let in_order = all.iter().rev().chain(ids.iter().rev());
        self.cache
            .assign_jmap_uids(&self.account_id, mailbox, in_order)?;
        Ok(self.cache.jmap_uids(&self.account_id, mailbox, ids)?)
    }

    /// The JMAP IDs behind several UIDs, in the same order.  Messages that
    /// are gone are left out.
    async fn message_ids(&mut self, folder: &str, uids: &[u32]) -> Result<Vec<String>, UnkaiError> {
        let mut ids = Vec::with_capacity(uids.len());
        for &uid in uids {
            match self.message_id(folder, uid).await {
                Ok(id) => ids.push(id),
                Err(UnkaiError::MessageGone) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(ids)
    }

    /// The envelopes of `rows` that are still in the mailbox, in the same
    /// order.
    async fn envelopes(
        &self,
        folder: &str,
        mailbox: &str,
        rows: &[(u32, String)],
    ) -> Result<Vec<EmailEnvelope>, UnkaiError> {
        let ids: Vec<String> = rows.iter().map(|(_, id)| id.clone()).collect();
        let mut found = self.client.envelopes(mailbox, &ids).await?;
        Ok(rows
            .iter()
            .filter_map(|(uid, id)| {
                let mut envelope = found.remove(id)?;
                envelope.uid = *uid;
                envelope.folder = folder.to_string();
                Some(envelope)
            })
            .collect())
    }

    async fn move_uids(
        &mut self,
        from_folder: &str,
        uids: &[u32],
        to_folder: &str,
    ) -> Result<usize, UnkaiError> {
        let from = self.mailbox(from_folder).await?;
        let to = self.mailbox(to_folder).await?;
        // Newest first, which `uids` expects.
        let mut uids = uids.to_vec();
        uids.sort_unstable_by(|a, b| b.cmp(a));
        let ids = self.message_ids(from_folder, &uids).await?;
        let moved: HashSet<String> = self
            .client
            .move_emails(&ids, &from, &to)
            .await?
            .into_iter()
            .collect();
        if from == to {
            return Ok(moved.len());
        }
        let moved: Vec<String> = ids.into_iter().filter(|id| moved.contains(id)).collect();
        // The messages are where they belong, so from here on nothing may
        // look like a failure.  Their new UIDs make them show up in the
        // other folder even if they are older than what is loaded there.
        let noted = async {
            self.cache
                .forget_jmap_ids(&self.account_id, &from, &moved)?;
            self.uids(&to, &moved).await
        };
        if let Err(e) = noted.await {
            tracing::warn!("could not note where moved messages are: {e}");
        }
        Ok(moved.len())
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
        since_uid: Option<u32>,
    ) -> Result<EnvelopeBatch, UnkaiError> {
        // Another program may have replaced the folder since last time.
        self.mailboxes.remove(folder);
        let mailbox = self.mailbox(folder).await?;
        // Old mail that was moved here isn't among the newest.
        let mut rows = match since_uid {
            Some(since) => {
                self.cache
                    .jmap_ids_between(&self.account_id, &mailbox, since, u32::MAX, None)?
            }
            None => Vec::new(),
        };
        let ids = self.client.newest_ids(&mailbox, limit).await?;
        let uids = self.uids(&mailbox, &ids).await?;
        rows.extend(uids.into_iter().map(|(id, uid)| (uid, id)));
        rows.sort_unstable_by(|a, b| b.cmp(a));
        rows.dedup();
        Ok(EnvelopeBatch {
            uidvalidity: Some(UIDVALIDITY),
            envelopes: self.envelopes(folder, &mailbox, &rows).await?,
        })
    }

    async fn fetch_older_envelopes(
        &mut self,
        folder: &str,
        before_uid: u32,
        limit: u32,
    ) -> Result<OlderEnvelopeBatch, UnkaiError> {
        let mailbox = self.mailbox(folder).await?;
        // Every message in the folder has a UID after this.
        let newest = self.client.newest_ids(&mailbox, 1).await?;
        self.uids(&mailbox, &newest).await?;
        let mut before = before_uid;
        loop {
            let rows = self.cache.jmap_ids_between(
                &self.account_id,
                &mailbox,
                0,
                before,
                Some(limit.max(1)),
            )?;
            let envelopes = self.envelopes(folder, &mailbox, &rows).await?;
            before = match rows.last() {
                Some((lowest, _)) if rows.len() >= limit as usize => *lowest,
                _ => 1,
            };
            // A page can consist of messages that are gone.
            if !envelopes.is_empty() || before <= 1 {
                return Ok(OlderEnvelopeBatch {
                    envelopes,
                    next_before_uid: before,
                });
            }
        }
    }

    /// Asks for the IDs of all matches each time.  Our UIDs don't follow
    /// the server's order, as mail that was moved here has a high one, so
    /// only the whole list tells which matches come next.
    async fn search_envelopes(
        &mut self,
        folder: &str,
        query: &MailQuery,
        before_uid: Option<u32>,
        limit: u32,
    ) -> Result<OlderEnvelopeBatch, UnkaiError> {
        let nothing = OlderEnvelopeBatch {
            envelopes: Vec::new(),
            next_before_uid: 1,
        };
        if query.is_empty() {
            return Ok(nothing);
        }
        let mailbox = self.mailbox(folder).await?;
        let ids = self.client.search_ids(&mailbox, query).await?;
        if ids.is_empty() {
            return Ok(nothing);
        }
        let before = before_uid.unwrap_or(u32::MAX);
        let mut rows: Vec<(u32, String)> = self
            .uids(&mailbox, &ids)
            .await?
            .into_iter()
            .filter(|(_, uid)| *uid < before)
            .map(|(id, uid)| (uid, id))
            .collect();
        rows.sort_unstable_by(|a, b| b.cmp(a));
        let more_below = rows.len() > limit as usize;
        rows.truncate(limit as usize);
        Ok(OlderEnvelopeBatch {
            envelopes: self.envelopes(folder, &mailbox, &rows).await?,
            next_before_uid: match rows.last() {
                Some((lowest, _)) if more_below => *lowest,
                _ => 1,
            },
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

    async fn mark_all_as_read(&mut self, folder: &str) -> Result<(), UnkaiError> {
        let mailbox = self.mailbox(folder).await?;
        let (unread, _state) = self.client.unread_ids(&mailbox).await?;
        self.client.mark_read(&unread).await
    }

    async fn list_all_uids(&mut self, folder: &str) -> Result<Vec<u32>, UnkaiError> {
        let mailbox = self.mailbox(folder).await?;
        // Read before the listing, so that a message stored meanwhile
        // isn't taken for one that disappeared.
        let known = self
            .cache
            .jmap_ids_between(&self.account_id, &mailbox, 0, u32::MAX, None)?;
        // Most polls find nothing new.  The number of messages is checked
        // too, in case ours were forgotten since.
        if let Some(listed) = self.cache.jmap_listing(&self.account_id, &mailbox)? {
            let (total, state) = self.client.list_state(&mailbox).await?;
            if state == listed && total == Some(known.len() as u64) {
                return Ok(known.into_iter().map(|(uid, _)| uid).collect());
            }
        }
        let (ids, state) = self.client.all_ids(&mailbox).await?;
        let there: HashSet<&String> = ids.iter().collect();
        let gone = known.iter().map(|(_, id)| id);
        self.cache.forget_jmap_ids(
            &self.account_id,
            &mailbox,
            gone.filter(|id| !there.contains(id)),
        )?;
        self.cache
            .assign_jmap_uids(&self.account_id, &mailbox, ids.iter().rev())?;
        // Servers have to send one, but not all of them may.
        if !state.is_empty() {
            self.cache
                .set_jmap_listing(&self.account_id, &mailbox, &state)?;
        }
        let uids = self.cache.jmap_uids(&self.account_id, &mailbox, &ids)?;
        Ok(uids.into_values().collect())
    }

    async fn list_unread_uids(&mut self, folder: &str) -> Result<Vec<u32>, UnkaiError> {
        let mailbox = self.mailbox(folder).await?;
        let mut listed = self.unread.remove(&mailbox);
        if let Some((old, ids)) = &listed {
            let (total, state) = self.client.unread_state(&mailbox).await?;
            if state != *old || total != Some(ids.len() as u64) {
                listed = None;
            }
        }
        let (state, ids) = match listed {
            Some(listed) => listed,
            None => {
                let (ids, state) = self.client.unread_ids(&mailbox).await?;
                (state, ids)
            }
        };
        // The IDs, not the UIDs: a message that left and came back has a
        // new one.
        let uids = self.uids(&mailbox, &ids).await?;
        // Servers have to send a state, but not all of them may.
        if ids.len() >= LONG_LIST && !state.is_empty() {
            self.unread.insert(mailbox, (state, ids));
        }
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

    async fn move_message(
        &mut self,
        from_folder: &str,
        uid: u32,
        to_folder: &str,
    ) -> Result<(), UnkaiError> {
        match self.move_uids(from_folder, &[uid], to_folder).await? {
            0 => Err(UnkaiError::MessageGone),
            _ => Ok(()),
        }
    }

    async fn move_messages(
        &mut self,
        from_folder: &str,
        uids: &[u32],
        to_folder: &str,
    ) -> Result<(), UnkaiError> {
        self.move_uids(from_folder, uids, to_folder).await?;
        Ok(())
    }

    async fn delete_message(&mut self, folder: &str, uid: u32) -> Result<(), UnkaiError> {
        let mailbox = self.mailbox(folder).await?;
        let id = self.message_id(folder, uid).await?;
        if self.client.delete_emails(&[id], &mailbox).await?.is_empty() {
            return Err(UnkaiError::MessageGone);
        }
        Ok(())
    }

    async fn delete_all_messages(&mut self, folder: &str) -> Result<u32, UnkaiError> {
        let mailbox = self.mailbox(folder).await?;
        let (ids, _state) = self.client.all_ids(&mailbox).await?;
        let deleted = self.client.delete_emails(&ids, &mailbox).await?;
        Ok(deleted.len() as u32)
    }

    async fn create_folder(&mut self, name: &str) -> Result<(), UnkaiError> {
        self.client.create_mailbox(name).await
    }

    async fn delete_folder(&mut self, name: &str) -> Result<(), UnkaiError> {
        self.mailboxes.clear();
        self.client.delete_mailbox(name).await
    }

    async fn rename_folder(&mut self, from: &str, to: &str) -> Result<(), UnkaiError> {
        self.mailboxes.clear();
        self.client.rename_mailbox(from, to).await
    }

    async fn append_message(
        &mut self,
        folder: &str,
        raw: &[u8],
        flags: &[&str],
        received: Option<DateTime<Utc>>,
    ) -> Result<(), UnkaiError> {
        let mailbox = self.mailbox(folder).await?;
        // JMAP writes `\Seen` as `$seen` (RFC 8621 §4.1.1).
        let keywords: Vec<String> = flags
            .iter()
            .map(|flag| flag.replace('\\', "$").to_ascii_lowercase())
            .collect();
        let keywords: Vec<&str> = keywords.iter().map(String::as_str).collect();
        self.client.store(raw, &mailbox, &keywords, received).await
    }

    async fn find_uid_by_message_id(
        &mut self,
        folder: &str,
        message_id: &str,
    ) -> Result<Option<u32>, UnkaiError> {
        let mailbox = self.mailbox(folder).await?;
        let Some(id) = self.client.find_message(&mailbox, message_id).await? else {
            return Ok(None);
        };
        let uids = self.uids(&mailbox, std::slice::from_ref(&id)).await?;
        Ok(uids.get(&id).copied())
    }

    async fn list_message_ids(&mut self, folder: &str) -> Result<HashSet<String>, UnkaiError> {
        let mailbox = self.mailbox(folder).await?;
        self.client.message_ids(&mailbox).await
    }
}
