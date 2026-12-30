//! UIDs for JMAP mail.
//!
//! JMAP names a message with a string, but the cache, the archives and
//! the UI all use IMAP's numbers.  So every message gets a number here,
//! once per mailbox, that is never given to another one.  Later arrivals
//! get higher numbers, as with IMAP, which is how new mail is recognised.

use std::collections::HashMap;

use rusqlite::{OptionalExtension, params};

use super::{Cache, CacheError};

impl Cache {
    /// The UIDs of those `ids` that already have one.
    pub fn jmap_uids(
        &self,
        account_id: &str,
        mailbox_id: &str,
        ids: &[String],
    ) -> Result<HashMap<String, u32>, CacheError> {
        let conn = self.conn()?;
        let mut find = conn.prepare_cached(
            "SELECT uid FROM jmap_emails
             WHERE account_id = ?1 AND mailbox_id = ?2 AND jmap_id = ?3",
        )?;
        let mut found = HashMap::with_capacity(ids.len());
        for id in ids {
            let uid = find
                .query_row(params![account_id, mailbox_id, id], |r| r.get(0))
                .optional()?;
            if let Some(uid) = uid {
                found.insert(id.clone(), uid);
            }
        }
        Ok(found)
    }

    /// Give a UID to every ID that has none yet, in the given order: the
    /// oldest message has to come first.
    pub fn assign_jmap_uids<'a>(
        &self,
        account_id: &str,
        mailbox_id: &str,
        oldest_first: impl IntoIterator<Item = &'a String>,
    ) -> Result<(), CacheError> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        {
            // Not `INSERT OR IGNORE` alone, which uses up a number even
            // for an ID that is already there.
            let mut add = tx.prepare_cached(
                "INSERT INTO jmap_emails (account_id, mailbox_id, jmap_id)
                 SELECT ?1, ?2, ?3 WHERE NOT EXISTS (
                     SELECT 1 FROM jmap_emails
                     WHERE account_id = ?1 AND mailbox_id = ?2 AND jmap_id = ?3)",
            )?;
            for id in oldest_first {
                add.execute(params![account_id, mailbox_id, id])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// The server's state of the mailbox when it was last listed as a
    /// whole.
    pub fn jmap_listing(
        &self,
        account_id: &str,
        mailbox_id: &str,
    ) -> Result<Option<String>, CacheError> {
        Ok(self
            .conn()?
            .query_row(
                "SELECT query_state FROM jmap_listings
                 WHERE account_id = ?1 AND mailbox_id = ?2",
                params![account_id, mailbox_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn set_jmap_listing(
        &self,
        account_id: &str,
        mailbox_id: &str,
        query_state: &str,
    ) -> Result<(), CacheError> {
        self.conn()?.execute(
            "INSERT OR REPLACE INTO jmap_listings (account_id, mailbox_id, query_state)
             VALUES (?1, ?2, ?3)",
            params![account_id, mailbox_id, query_state],
        )?;
        Ok(())
    }

    /// Whether `server` took the secret of this account as an API token
    /// last time, and not as a password.
    pub fn jmap_wants_token(&self, account_id: &str, server: &str) -> Result<bool, CacheError> {
        Ok(self.conn()?.query_row(
            "SELECT EXISTS (SELECT 1 FROM jmap_token_logins
                            WHERE account_id = ?1 AND server = ?2)",
            params![account_id, server],
            |r| r.get(0),
        )?)
    }

    pub fn set_jmap_wants_token(
        &self,
        account_id: &str,
        server: &str,
        wants_token: bool,
    ) -> Result<(), CacheError> {
        let sql = if wants_token {
            "INSERT OR REPLACE INTO jmap_token_logins (account_id, server) VALUES (?1, ?2)"
        } else {
            "DELETE FROM jmap_token_logins WHERE account_id = ?1 AND server = ?2"
        };
        self.conn()?.execute(sql, params![account_id, server])?;
        Ok(())
    }

    /// The messages between two UIDs (both excluded), highest UID first.
    /// Some may no longer be in the mailbox.
    pub fn jmap_ids_between(
        &self,
        account_id: &str,
        mailbox_id: &str,
        after_uid: u32,
        before_uid: u32,
        limit: Option<u32>,
    ) -> Result<Vec<(u32, String)>, CacheError> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare_cached(
            "SELECT uid, jmap_id FROM jmap_emails
             WHERE account_id = ?1 AND mailbox_id = ?2 AND uid > ?3 AND uid < ?4
             ORDER BY uid DESC LIMIT ?5",
        )?;
        let limit = limit.map_or(-1, i64::from);
        let rows = stmt.query_map(
            params![account_id, mailbox_id, after_uid, before_uid, limit],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Forget messages that left the mailbox.  If one comes back it gets
    /// a new UID and shows up again, as with IMAP.
    pub fn forget_jmap_ids<'a>(
        &self,
        account_id: &str,
        mailbox_id: &str,
        ids: impl IntoIterator<Item = &'a String>,
    ) -> Result<(), CacheError> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        {
            let mut forget = tx.prepare_cached(
                "DELETE FROM jmap_emails
                 WHERE account_id = ?1 AND mailbox_id = ?2 AND jmap_id = ?3",
            )?;
            for id in ids {
                forget.execute(params![account_id, mailbox_id, id])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// The way back: which message has this UID?
    pub fn jmap_id(
        &self,
        account_id: &str,
        mailbox_id: &str,
        uid: u32,
    ) -> Result<Option<String>, CacheError> {
        let id = self
            .conn()?
            .prepare_cached(
                "SELECT jmap_id FROM jmap_emails
                 WHERE uid = ?1 AND account_id = ?2 AND mailbox_id = ?3",
            )?
            .query_row(params![uid, account_id, mailbox_id], |r| r.get(0))
            .optional()?;
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::open_test_cache;

    fn ids(names: &[&str]) -> Vec<String> {
        names.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn a_message_keeps_its_uid_and_later_ones_get_higher_ones() {
        let cache = open_test_cache();
        cache
            .assign_jmap_uids("a", "in", &ids(&["x", "y"]))
            .unwrap();
        let before = cache.jmap_uids("a", "in", &ids(&["x", "y", "z"])).unwrap();
        assert_eq!(before.len(), 2);
        assert!(before["x"] < before["y"]);

        cache
            .assign_jmap_uids("a", "in", &ids(&["y", "z", "x"]))
            .unwrap();
        let after = cache.jmap_uids("a", "in", &ids(&["x", "y", "z"])).unwrap();
        assert_eq!((after["x"], after["y"]), (before["x"], before["y"]));
        assert!(after["z"] > after["y"]);
        let found = cache.jmap_id("a", "in", after["z"]).unwrap();
        assert_eq!(found.as_deref(), Some("z"));
    }

    #[test]
    fn a_message_that_comes_back_gets_a_new_uid() {
        let cache = open_test_cache();
        let all = ids(&["x", "y", "z"]);
        cache.assign_jmap_uids("a", "in", &all).unwrap();
        cache.assign_jmap_uids("a", "sent", &all).unwrap();
        let old = cache.jmap_uids("a", "in", &all).unwrap();
        let between = |after, before, limit| {
            let rows = cache
                .jmap_ids_between("a", "in", after, before, limit)
                .unwrap();
            rows.into_iter().map(|(_, id)| id).collect::<Vec<_>>()
        };
        assert_eq!(between(0, u32::MAX, None), ["z", "y", "x"]);
        assert_eq!(between(old["x"], old["z"], None), ["y"]);
        assert_eq!(between(0, old["z"], Some(1)), ["y"]);

        cache.forget_jmap_ids("a", "in", &ids(&["z"])).unwrap();
        cache.assign_jmap_uids("a", "in", &all).unwrap();
        let new = cache.jmap_uids("a", "in", &all).unwrap();
        assert_eq!(new["y"], old["y"]);
        assert!(new["z"] > old["z"]);
    }

    #[test]
    fn a_uid_only_counts_in_its_own_mailbox() {
        let cache = open_test_cache();
        cache.assign_jmap_uids("a", "in", &ids(&["x"])).unwrap();
        cache.assign_jmap_uids("a", "sent", &ids(&["x"])).unwrap();
        let uid = cache.jmap_uids("a", "in", &ids(&["x"])).unwrap()["x"];
        assert_eq!(cache.jmap_id("a", "sent", uid).unwrap(), None);
        assert_eq!(cache.jmap_id("b", "in", uid).unwrap(), None);
    }

    #[test]
    fn a_token_login_counts_for_one_account_and_server() {
        let cache = open_test_cache();
        let wants = |id, server| cache.jmap_wants_token(id, server).unwrap();
        assert!(!wants("a", "https://x"));
        cache.set_jmap_wants_token("a", "https://x", true).unwrap();
        assert!(wants("a", "https://x"));
        assert!(!wants("a", "https://y") && !wants("b", "https://x"));

        // Another server takes its place.
        cache.set_jmap_wants_token("a", "https://y", true).unwrap();
        assert!(wants("a", "https://y") && !wants("a", "https://x"));
        cache.set_jmap_wants_token("a", "https://y", false).unwrap();
        assert!(!wants("a", "https://y"));
    }

    #[test]
    fn numbers_are_not_reused_after_the_account_is_removed() {
        let cache = open_test_cache();
        cache.assign_jmap_uids("a", "in", &ids(&["x"])).unwrap();
        let old = cache.jmap_uids("a", "in", &ids(&["x"])).unwrap()["x"];
        cache.wipe_account("a").unwrap();
        assert!(cache.jmap_uids("a", "in", &ids(&["x"])).unwrap().is_empty());
        cache.assign_jmap_uids("a", "in", &ids(&["y"])).unwrap();
        assert!(cache.jmap_uids("a", "in", &ids(&["y"])).unwrap()["y"] > old);
    }
}
