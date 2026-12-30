//! Deleting everything that belongs to one account.

use rusqlite::params;
use tracing::{info, warn};

use crate::cache::{Cache, CacheError};

/// Tables with an `account_id`.  Bodies, raw messages, previews and the
/// search index go together with their row in `messages`.
const MAIL_TABLES: [&str; 8] = [
    "messages",
    "folders",
    "folder_sync_state",
    "jmap_emails",
    "jmap_listings",
    "jmap_token_logins",
    "outbox_messages",
    "sent_receipts",
];

/// Tables with a `nextcloud_account_id`.  Events and tasks go together
/// with their calendar or list.
const NEXTCLOUD_TABLES: [&str; 7] = [
    "contacts",
    "addressbook_sync_state",
    "calendars",
    "task_lists",
    "notes",
    "notes_sync_state",
    "server_answers",
];

impl Cache {
    /// Forget everything about a mail account, including mail that is
    /// still waiting in its outbox: nothing could send it anymore.
    pub fn wipe_account(&self, account_id: &str) -> Result<(), CacheError> {
        self.wipe_rows(&MAIL_TABLES, "account_id", account_id)
    }

    /// Forget everything about a Nextcloud, DAV or local source.
    pub fn wipe_nextcloud_account(&self, nc_account_id: &str) -> Result<(), CacheError> {
        self.wipe_rows(&NEXTCLOUD_TABLES, "nextcloud_account_id", nc_account_id)
    }

    fn wipe_rows(&self, tables: &[&str], column: &str, id: &str) -> Result<(), CacheError> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        for table in tables {
            tx.execute(
                &format!("DELETE FROM {table} WHERE {column} = ?1"),
                params![id],
            )?;
        }
        tx.commit()?;
        info!("Wiped cache entries for account '{id}'");
        Ok(())
    }

    /// Wipe every mail account that isn't in `active_ids`, in case
    /// [`Self::wipe_account`] didn't run when it was removed.  Otherwise
    /// the unified views would show mail nobody can open.
    ///
    /// Returns how many there were.
    pub fn prune_orphan_accounts(&self, active_ids: &[String]) -> Result<usize, CacheError> {
        let known = MAIL_TABLES
            .map(|table| format!("SELECT account_id FROM {table}"))
            .join(" UNION ");
        let mut orphans: Vec<String> = {
            let conn = self.conn()?;
            let mut stmt = conn.prepare(&known)?;
            stmt.query_map([], |r| r.get(0))?
                .collect::<Result<_, _>>()?
        };
        orphans.retain(|id| !active_ids.contains(id));
        for id in &orphans {
            self.wipe_account(id)?;
        }
        if !orphans.is_empty() {
            warn!("Pruned {} orphan account(s): {orphans:?}", orphans.len());
        }
        Ok(orphans.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    /// Every table with this column, straight from the schema.
    fn tables_with(conn: &Connection, column: &str) -> Vec<String> {
        conn.prepare(
            "SELECT m.name FROM sqlite_master m JOIN pragma_table_info(m.name) c
             WHERE m.type = 'table' AND c.name = ?1",
        )
        .unwrap()
        .query_map([column], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
    }

    /// Rows left in any table with this column.
    fn left(cache: &Cache, column: &str) -> Vec<String> {
        let conn = cache.conn().unwrap();
        tables_with(&conn, column)
            .into_iter()
            .filter(|table| {
                conn.prepare(&format!("SELECT 1 FROM {table}"))
                    .unwrap()
                    .exists([])
                    .unwrap()
            })
            .collect()
    }

    fn fill_mail(cache: &Cache) {
        cache
            .conn()
            .unwrap()
            .execute_batch(
                "INSERT INTO messages (account_id, folder, uid, internal_date, cached_at)
                     VALUES ('a', 'INBOX', 1, 0, 0);
                 INSERT INTO message_bodies (account_id, folder, uid, cached_at)
                     VALUES ('a', 'INBOX', 1, 0);
                 INSERT INTO raw_messages VALUES ('a', 'INBOX', 1, x'00');
                 INSERT INTO attachment_previews VALUES ('a', 'INBOX', 1, 0, 'image/png', x'00', 0);
                 INSERT INTO folders (account_id, name) VALUES ('a', 'INBOX');
                 INSERT INTO folder_sync_state (account_id, folder) VALUES ('a', 'INBOX');
                 INSERT INTO jmap_emails (account_id, mailbox_id, jmap_id) VALUES ('a', 'm', 'j');
                 INSERT INTO jmap_listings VALUES ('a', 'm', 's');
                 INSERT INTO jmap_token_logins VALUES ('a', 'https://x');
                 INSERT INTO outbox_messages (account_id, outgoing_json, queued_at)
                     VALUES ('a', '{}', 0);
                 INSERT INTO sent_receipts (account_id, message_id, requested_at)
                     VALUES ('a', 'x@y', 0);",
            )
            .unwrap();
    }

    /// Fails if a new table with an `account_id` isn't filled above or
    /// not wiped.
    #[test]
    fn nothing_is_left_of_a_mail_account() {
        let cache = Cache::open_in_memory().unwrap();
        fill_mail(&cache);
        let all = tables_with(&cache.conn().unwrap(), "account_id");
        assert_eq!(left(&cache, "account_id"), all);

        cache.wipe_account("other").unwrap();
        assert_eq!(left(&cache, "account_id"), all);

        cache.wipe_account("a").unwrap();
        assert!(left(&cache, "account_id").is_empty());
    }

    #[test]
    fn orphans_are_found_in_every_table() {
        let cache = Cache::open_in_memory().unwrap();
        cache
            .conn()
            .unwrap()
            .execute(
                "INSERT INTO outbox_messages (account_id, outgoing_json, queued_at)
                 VALUES ('gone', '{}', 0)",
                [],
            )
            .unwrap();
        fill_mail(&cache);
        assert_eq!(cache.prune_orphan_accounts(&["a".into()]).unwrap(), 1);
        assert_eq!(cache.count_outbox_for_account("gone").unwrap(), 0);
        assert_eq!(cache.count_outbox_for_account("a").unwrap(), 1);
    }

    #[test]
    fn nothing_is_left_of_a_nextcloud_account() {
        let cache = Cache::open_in_memory().unwrap();
        cache
            .conn()
            .unwrap()
            .execute_batch(
                "INSERT INTO contacts
                     (id, nextcloud_account_id, addressbook, vcard_uid, href, etag, vcard_raw,
                      cached_at) VALUES ('c', 'nc', 'b', 'u', 'h', 'e', '', 0);
                 INSERT INTO addressbook_sync_state (nextcloud_account_id, addressbook)
                     VALUES ('nc', 'b');
                 INSERT INTO calendars (id, nextcloud_account_id, path) VALUES ('cal', 'nc', 'p');
                 INSERT INTO calendar_events
                     (id, calendar_id, uid, href, etag, start_utc, end_utc, ics_raw, cached_at)
                     VALUES ('e', 'cal', 'u', 'h', 'e', 0, 0, '', 0);
                 INSERT INTO task_lists (id, nextcloud_account_id, path, name)
                     VALUES ('l', 'nc', 'p', 'n');
                 INSERT INTO tasks (task_list_id, uid, href, etag, cached_at)
                     VALUES ('l', 'u', 'h', 'e', 0);
                 INSERT INTO notes (nextcloud_account_id, note_id, etag, modified_unix, cached_at)
                     VALUES ('nc', 1, 'e', 0, 0);
                 INSERT INTO notes_sync_state VALUES ('nc', 0);
                 INSERT INTO server_answers VALUES ('nc', 'q', 'r', '', 1, 0);",
            )
            .unwrap();
        let all = tables_with(&cache.conn().unwrap(), "nextcloud_account_id");
        assert_eq!(left(&cache, "nextcloud_account_id"), all);

        cache.wipe_nextcloud_account("nc").unwrap();
        assert!(left(&cache, "nextcloud_account_id").is_empty());
        assert!(left(&cache, "calendar_id").is_empty());
        assert!(left(&cache, "task_list_id").is_empty());
    }
}
