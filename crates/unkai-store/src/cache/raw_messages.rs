//! Storing and reading complete messages, for local archives (#658).

use chrono::Utc;
use rusqlite::{OptionalExtension, params};
use unkai_core::models::{Email, EmailEnvelope};

use crate::cache::{Cache, CacheError};

/// A message as an archive stores it: parsed, plus its original bytes.
#[derive(Debug, Clone)]
pub struct CompleteMessage {
    /// `account_id` and `folder` say where it goes; `id` is ignored.
    pub email: Email,
    pub uid: u32,
    pub is_answered: bool,
    pub raw: Vec<u8>,
}

impl Cache {
    /// How far the import into or out of this archive got.  `None` if
    /// there is none.
    pub fn import_state(&self) -> Result<Option<String>, CacheError> {
        Ok(self
            .conn()?
            .query_row("SELECT state FROM import_state", [], |r| r.get(0))
            .optional()?)
    }

    pub fn set_import_state(&self, state: Option<&str>) -> Result<(), CacheError> {
        let conn = self.conn()?;
        match state {
            Some(state) => conn.execute(
                "INSERT OR REPLACE INTO import_state (id, state) VALUES (1, ?1)",
                [state],
            )?,
            None => conn.execute("DELETE FROM import_state", [])?,
        };
        Ok(())
    }

    /// Add complete messages, all or none.
    ///
    /// Made for bulk imports: one transaction per call, and every table
    /// is written once per message.  Errors if a UID is already taken.
    pub fn insert_complete_messages(&self, messages: &[CompleteMessage]) -> Result<(), CacheError> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let now = Utc::now().timestamp();
        {
            let mut envelope = tx.prepare_cached(
                "INSERT INTO messages
                   (account_id, folder, uid, from_addr, subject, internal_date,
                    is_read, is_starred, is_answered, cached_at,
                    message_id, in_reply_to, references_ids, thread_id, protection,
                    priority, to_addrs)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10,
                         ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
            )?;
            let mut body = tx.prepare_cached(
                "INSERT INTO message_bodies
                   (account_id, folder, uid, body_text, body_html,
                    has_attachments, raw_size, cached_at, to_addrs, cc_addrs,
                    attachments, protection)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            )?;
            let mut raw = tx.prepare_cached(
                "INSERT INTO raw_messages (account_id, folder, uid, raw)
                 VALUES (?1, ?2, ?3, ?4)",
            )?;
            for m in messages {
                let email = &m.email;
                let uid = i64::from(m.uid);
                let to = json(&email.to);
                let thread_id = email
                    .references_ids
                    .first()
                    .or(email.message_id.as_ref())
                    .cloned()
                    .unwrap_or_else(|| {
                        format!("solo:{}:{}:{}", email.account_id, email.folder, m.uid)
                    });
                envelope.execute(params![
                    email.account_id,
                    email.folder,
                    uid,
                    email.from,
                    email.subject,
                    email.date.timestamp(),
                    email.is_read,
                    email.is_starred,
                    m.is_answered,
                    now,
                    email.message_id,
                    email.in_reply_to,
                    (!email.references_ids.is_empty()).then(|| json(&email.references_ids)),
                    thread_id,
                    email.protection,
                    email.priority,
                    (!email.to.is_empty()).then_some(&to),
                ])?;
                body.execute(params![
                    email.account_id,
                    email.folder,
                    uid,
                    email.body_text,
                    email.body_html,
                    email.has_attachments,
                    m.raw.len() as i64,
                    now,
                    to,
                    json(&email.cc),
                    json(&email.attachments),
                    email.protection,
                ])?;
                raw.execute(params![email.account_id, email.folder, uid, m.raw])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// The original bytes of an archived message.
    pub fn get_raw_message(
        &self,
        account_id: &str,
        folder: &str,
        uid: u32,
    ) -> Result<Option<Vec<u8>>, CacheError> {
        Ok(self
            .conn()?
            .query_row(
                "SELECT raw FROM raw_messages
                 WHERE account_id = ?1 AND folder = ?2 AND uid = ?3",
                params![account_id, folder, uid],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Up to `limit` cached messages below `before_uid`, highest UIDs
    /// first.
    pub fn get_older_envelopes(
        &self,
        account_id: &str,
        folder: &str,
        before_uid: u32,
        limit: u32,
    ) -> Result<Vec<EmailEnvelope>, CacheError> {
        let uids = self
            .conn()?
            .prepare_cached(
                "SELECT uid FROM messages
                 WHERE account_id = ?1 AND folder = ?2 AND uid < ?3
                   AND pending_action IS NULL
                 ORDER BY uid DESC LIMIT ?4",
            )?
            .query_map(params![account_id, folder, before_uid, limit], |r| r.get(0))?
            .collect::<Result<Vec<u32>, _>>()?;
        self.get_envelopes_by_uids(account_id, folder, &uids)
    }

    /// Set every folder's unread count from the messages stored in it.
    pub fn recount_unread(&self, account_id: &str) -> Result<(), CacheError> {
        self.conn()?.execute(
            "UPDATE folders SET unread_count = (
                 SELECT COUNT(*) FROM messages m
                 WHERE m.account_id = folders.account_id AND m.folder = folders.name
                   AND m.is_read = 0 AND m.pending_action IS NULL)
             WHERE account_id = ?1",
            [account_id],
        )?;
        Ok(())
    }
}

fn json(list: &impl serde::Serialize) -> String {
    serde_json::to_string(list).unwrap_or_else(|_| "[]".into())
}
