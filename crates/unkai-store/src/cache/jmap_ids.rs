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
    fn a_uid_only_counts_in_its_own_mailbox() {
        let cache = open_test_cache();
        cache.assign_jmap_uids("a", "in", &ids(&["x"])).unwrap();
        cache.assign_jmap_uids("a", "sent", &ids(&["x"])).unwrap();
        let uid = cache.jmap_uids("a", "in", &ids(&["x"])).unwrap()["x"];
        assert_eq!(cache.jmap_id("a", "sent", uid).unwrap(), None);
        assert_eq!(cache.jmap_id("b", "in", uid).unwrap(), None);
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
