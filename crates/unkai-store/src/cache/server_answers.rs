//! What a server allowed or refused, so that we don't ask again on
//! every sync (#683).
//!
//! Some requests only tell us whether something is possible: writing to
//! a calendar, syncing a collection, listing the members of a group.
//! Repeating refused ones fills the server's log with errors and can
//! look like an attack to a firewall.
//!
//! An answer counts for [`ASK_AGAIN_AFTER_SECS`], because permissions
//! change. It ends earlier when the user refreshes by hand
//! ([`Cache::forget_server_answers`]) or when the server's own claims
//! (`basis`) differ from those at the time we asked.

use chrono::Utc;
use rusqlite::{OptionalExtension, params};

use super::{Cache, CacheError};

/// One day.
pub const ASK_AGAIN_AFTER_SECS: i64 = 24 * 60 * 60;

/// What we asked the server. A new kind of question adds a variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerQuestion {
    /// Does this calendar accept events? The resource is its URL.
    WriteEvents,
    /// Does this collection support `sync-collection`? The resource is
    /// its URL.
    SyncCollection,
    /// May the user see who is in this group? The resource is its ID.
    ListGroupMembers,
}

impl ServerQuestion {
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::WriteEvents => "write-events",
            Self::SyncCollection => "sync-collection",
            Self::ListGroupMembers => "list-group-members",
        }
    }
}

impl Cache {
    /// The answer we got, or `None` if it is time to ask (again).
    ///
    /// `basis` is what the server claims about the resource by itself,
    /// empty if it claims nothing. An answer given under another claim
    /// is out of date.
    pub fn server_answer(
        &self,
        nc_account_id: &str,
        question: ServerQuestion,
        resource: &str,
        basis: &str,
    ) -> Result<Option<bool>, CacheError> {
        let conn = self.conn()?;
        let now = Utc::now().timestamp();
        // The upper bound is for a clock that was set back: an answer
        // from the future would otherwise count for too long.
        Ok(conn
            .query_row(
                "SELECT allowed FROM server_answers
                 WHERE nextcloud_account_id = ?1 AND question = ?2 AND resource = ?3
                   AND basis = ?4 AND asked_at > ?5 AND asked_at <= ?6",
                params![
                    nc_account_id,
                    question.key(),
                    resource,
                    basis,
                    now - ASK_AGAIN_AFTER_SECS,
                    now
                ],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Remember an answer, replacing an older one.
    pub fn remember_server_answer(
        &self,
        nc_account_id: &str,
        question: ServerQuestion,
        resource: &str,
        basis: &str,
        allowed: bool,
    ) -> Result<(), CacheError> {
        let conn = self.conn()?;
        conn.execute(
            "INSERT OR REPLACE INTO server_answers
                 (nextcloud_account_id, question, resource, basis, allowed, asked_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                nc_account_id,
                question.key(),
                resource,
                basis,
                allowed,
                Utc::now().timestamp()
            ],
        )?;
        Ok(())
    }

    /// Forget every answer for an account: the user refreshes by hand
    /// or removes the account.
    pub fn forget_server_answers(&self, nc_account_id: &str) -> Result<(), CacheError> {
        let conn = self.conn()?;
        conn.execute(
            "DELETE FROM server_answers WHERE nextcloud_account_id = ?1",
            params![nc_account_id],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ServerQuestion::*;

    fn age(cache: &Cache, seconds: i64) {
        let conn = cache.conn().unwrap();
        conn.execute(
            "UPDATE server_answers SET asked_at = asked_at - ?1",
            [seconds],
        )
        .unwrap();
    }

    #[test]
    fn an_answer_counts_for_a_day() {
        let cache = Cache::open_in_memory().unwrap();
        let ask = || cache.server_answer("nc", WriteEvents, "a", "").unwrap();
        assert_eq!(ask(), None);
        cache
            .remember_server_answer("nc", WriteEvents, "a", "", false)
            .unwrap();
        assert_eq!(ask(), Some(false));
        age(&cache, ASK_AGAIN_AFTER_SECS - 60);
        assert_eq!(ask(), Some(false));
        age(&cache, 60);
        assert_eq!(ask(), None);
        cache
            .remember_server_answer("nc", WriteEvents, "a", "", true)
            .unwrap();
        assert_eq!(ask(), Some(true));
    }

    #[test]
    fn an_answer_from_the_future_does_not_count() {
        let cache = Cache::open_in_memory().unwrap();
        cache
            .remember_server_answer("nc", WriteEvents, "a", "", false)
            .unwrap();
        age(&cache, -3600);
        let answer = cache.server_answer("nc", WriteEvents, "a", "").unwrap();
        assert_eq!(answer, None);
    }

    #[test]
    fn answers_are_separate() {
        let cache = Cache::open_in_memory().unwrap();
        for account in ["nc", "other"] {
            cache
                .remember_server_answer(account, WriteEvents, "a", "read", false)
                .unwrap();
        }
        let ask = |account, question, resource, basis| {
            cache
                .server_answer(account, question, resource, basis)
                .unwrap()
        };
        assert_eq!(ask("nc", WriteEvents, "a", "read"), Some(false));
        assert_eq!(ask("nc", WriteEvents, "a", "write"), None);
        assert_eq!(ask("nc", WriteEvents, "b", "read"), None);
        assert_eq!(ask("nc", SyncCollection, "a", "read"), None);

        cache.forget_server_answers("nc").unwrap();
        assert_eq!(ask("nc", WriteEvents, "a", "read"), None);
        assert_eq!(ask("other", WriteEvents, "a", "read"), Some(false));
    }
}
