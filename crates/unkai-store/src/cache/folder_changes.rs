//! Moving cached mail to another place: renamed folders, and messages
//! and folders inside a local archive (#658).
//!
//! A message is identified by `(account_id, folder, uid)`, and that key
//! is repeated in several tables.  Everything that changes it has to go
//! through [`MESSAGE_TABLES`], or bodies and search hits get lost.

use std::collections::HashSet;

use rusqlite::{Transaction, params};
use tracing::info;
use unkai_core::models::Folder;

use crate::cache::{Cache, CacheError};

/// Every table with one row per message, keyed by its place.
///
/// `attachment_previews` is missing on purpose: previews are rebuilt on
/// demand, so they are dropped instead (see [`drop_previews`]).
const MESSAGE_TABLES: [&str; 4] = ["messages", "message_bodies", "raw_messages", "search_meta"];

impl Cache {
    /// Rename a folder and everything below it, keeping all messages.
    ///
    /// Used after an IMAP `RENAME`, which keeps the UIDs and takes the
    /// subfolders along, and for folders of an archive.  Nothing has to
    /// be downloaded again.
    pub fn rename_folder(
        &self,
        account_id: &str,
        old_name: &str,
        new_name: &str,
    ) -> Result<(), CacheError> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        // The tables refer to each other, so they are only consistent
        // again once all of them are updated.
        tx.pragma_update(None, "defer_foreign_keys", "ON")?;
        for old in folder_and_below(&tx, account_id, old_name)? {
            let new = format!("{new_name}{}", &old[old_name.len()..]);
            for table in MESSAGE_TABLES.iter().chain(&["folder_sync_state"]) {
                tx.execute(
                    &format!(
                        "UPDATE {table} SET folder = ?3 WHERE account_id = ?1 AND folder = ?2"
                    ),
                    params![account_id, old, new],
                )?;
            }
            drop_previews(&tx, account_id, &old)?;
            tx.execute(
                "UPDATE folders SET name = ?3 WHERE account_id = ?1 AND name = ?2",
                params![account_id, old, new],
            )?;
        }
        tx.commit()?;
        info!("Renamed cache rows: '{account_id}'/'{old_name}' -> '{new_name}'");
        Ok(())
    }

    /// Delete a folder, everything below it, and all mail in there.
    pub fn remove_folder_tree(&self, account_id: &str, name: &str) -> Result<(), CacheError> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        for folder in folder_and_below(&tx, account_id, name)? {
            for (table, column) in [
                ("messages", "folder"),
                ("folder_sync_state", "folder"),
                ("folders", "name"),
            ] {
                tx.execute(
                    &format!("DELETE FROM {table} WHERE account_id = ?1 AND {column} = ?2"),
                    params![account_id, folder],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Forget the mail of folders the server no longer has.  They were
    /// renamed or deleted on another device, or the account changed
    /// between IMAP and JMAP, which name folders differently.  A search
    /// would still find that mail, but nothing could open it.
    ///
    /// `before` is what [`Self::get_folders`] returned before asking the
    /// server: a folder created here since then isn't in its answer.  Mail
    /// with a reminder stays until that has fired, as it exists only here.
    ///
    /// Not for archives, where the cache is the only copy.  Returns how
    /// many messages were removed.
    pub fn forget_missing_folders(
        &self,
        account_id: &str,
        on_server: &[Folder],
        before: &[Folder],
    ) -> Result<usize, CacheError> {
        let is_inbox = |name: &str| name.eq_ignore_ascii_case("INBOX");
        // Every account has an inbox, so this can't be the whole list.
        if !on_server.iter().any(|f| is_inbox(&f.name)) {
            return Ok(0);
        }
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let names = |sql: &str| -> Result<HashSet<String>, CacheError> {
            let mut stmt = tx.prepare(sql)?;
            let rows = stmt.query_map([account_id], |r| r.get(0))?;
            Ok(rows.collect::<Result<_, _>>()?)
        };
        let mut keep = names("SELECT name FROM folders WHERE account_id = ?1")?;
        for folder in before {
            keep.remove(&folder.name);
        }
        keep.extend(on_server.iter().map(|f| f.name.clone()));

        let with_mail = names(
            "SELECT folder FROM messages WHERE account_id = ?1
             UNION SELECT folder FROM folder_sync_state WHERE account_id = ?1",
        )?;
        let mut removed = 0;
        for folder in with_mail {
            if is_inbox(&folder) || keep.contains(&folder) {
                continue;
            }
            removed += tx.execute(
                "DELETE FROM messages
                 WHERE account_id = ?1 AND folder = ?2 AND reminder_at IS NULL",
                params![account_id, folder],
            )?;
            // While mail is left, this says which UIDs it has.
            tx.execute(
                "DELETE FROM folder_sync_state
                 WHERE account_id = ?1 AND folder = ?2 AND NOT EXISTS (
                     SELECT 1 FROM messages WHERE account_id = ?1 AND folder = ?2)",
                params![account_id, folder],
            )?;
        }
        tx.commit()?;
        if removed > 0 {
            info!("Forgot {removed} message(s) of '{account_id}' in folders that are gone");
        }
        Ok(removed)
    }

    /// Move messages to another folder of the same local archive, all
    /// or none.  `false` if one of them no longer exists.
    ///
    /// The mail list expects newer mail to have higher UIDs, and the
    /// UIDs of an archive come from the date.  So a message keeps its
    /// UID, or takes the next free one above it.
    pub fn move_local_messages(
        &self,
        account_id: &str,
        from: &str,
        uids: &[u32],
        to: &str,
    ) -> Result<bool, CacheError> {
        let mut uids = uids.to_vec();
        uids.sort_unstable();
        uids.dedup();

        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        tx.pragma_update(None, "defer_foreign_keys", "ON")?;
        let mut unread = 0;
        {
            let mut is_read = tx.prepare(
                "SELECT is_read FROM messages
                 WHERE account_id = ?1 AND folder = ?2 AND uid = ?3",
            )?;
            let mut show = tx.prepare(
                "UPDATE messages SET pending_action = NULL
                 WHERE account_id = ?1 AND folder = ?2 AND uid = ?3",
            )?;
            let mut drop_preview = tx.prepare(
                "DELETE FROM attachment_previews
                 WHERE account_id = ?1 AND folder = ?2 AND uid = ?3",
            )?;
            let mut relocate = MESSAGE_TABLES
                .iter()
                .map(|table| {
                    tx.prepare(&format!(
                        "UPDATE {table} SET folder = ?4, uid = ?5
                         WHERE account_id = ?1 AND folder = ?2 AND uid = ?3"
                    ))
                })
                .collect::<Result<Vec<_>, _>>()?;

            // Going up, everything below `next` is already checked, so
            // a long run of taken UIDs is walked only once.
            let mut next = 0;
            for uid in uids {
                let read: Option<bool> = is_read
                    .query_map(params![account_id, from, uid], |r| r.get(0))?
                    .next()
                    .transpose()?;
                let Some(read) = read else {
                    return Ok(false);
                };
                unread += i64::from(!read);

                let mut new_uid = uid.max(next);
                while is_read.exists(params![account_id, to, new_uid])? {
                    new_uid += 1;
                }
                next = new_uid + 1;

                drop_preview.execute(params![account_id, from, uid])?;
                drop_preview.execute(params![account_id, to, new_uid])?;
                for table in &mut relocate {
                    table.execute(params![account_id, from, uid, to, new_uid])?;
                }
                // It was hidden while the move was under way.
                show.execute(params![account_id, to, new_uid])?;
            }
        }
        for (folder, change) in [(from, -unread), (to, unread)] {
            tx.execute(
                "UPDATE folders SET unread_count = MAX(COALESCE(unread_count, 0) + ?3, 0)
                 WHERE account_id = ?1 AND name = ?2",
                params![account_id, folder, change],
            )?;
        }
        tx.commit()?;
        Ok(true)
    }
}

/// The folder itself, then every folder whose path continues it.
fn folder_and_below(
    tx: &Transaction<'_>,
    account_id: &str,
    name: &str,
) -> Result<Vec<String>, CacheError> {
    let mut found = vec![name.to_string()];
    let mut stmt = tx.prepare(
        "SELECT name, COALESCE(delimiter, '/') FROM folders WHERE account_id = ?1 ORDER BY rowid",
    )?;
    let rows = stmt.query_map([account_id], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (folder, delimiter) = row?;
        let below = folder
            .strip_prefix(name)
            .is_some_and(|rest| !delimiter.is_empty() && rest.starts_with(&delimiter));
        if below {
            found.push(folder);
        }
    }
    Ok(found)
}

fn drop_previews(tx: &Transaction<'_>, account_id: &str, folder: &str) -> Result<(), CacheError> {
    tx.execute(
        "DELETE FROM attachment_previews WHERE account_id = ?1 AND folder = ?2",
        params![account_id, folder],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::{CompleteMessage, SearchFilters, SearchScope};
    use unkai_core::models::Email;

    const ACC: &str = "acc";

    fn cache(folders: &[&str]) -> Cache {
        let cache = Cache::open_in_memory().unwrap();
        let folders: Vec<_> = folders
            .iter()
            .map(|name| Folder {
                name: (*name).into(),
                delimiter: Some("/".into()),
                attributes: vec![],
                unread_count: Some(0),
            })
            .collect();
        cache.upsert_folders(ACC, &folders).unwrap();
        cache
    }

    fn add(cache: &Cache, folder: &str, uid: u32, subject: &str) {
        let email: Email = serde_json::from_value(serde_json::json!({
            "id": "", "account_id": ACC, "folder": folder,
            "from": "ada@example.com", "to": ["bob@example.com"], "cc": [],
            "subject": subject, "body_text": format!("text of {subject}"), "body_html": null,
            "date": "2019-05-01T10:00:00Z", "is_read": false, "is_starred": false,
            "has_attachments": false, "attachments": [],
        }))
        .unwrap();
        cache
            .insert_complete_messages(&[CompleteMessage {
                email,
                uid,
                is_answered: false,
                raw: subject.as_bytes().to_vec(),
            }])
            .unwrap();
        cache.recount_unread(ACC).unwrap();
    }

    fn unread(cache: &Cache, folder: &str) -> Option<u32> {
        let folders = cache.get_folders(ACC).unwrap();
        folders.iter().find(|f| f.name == folder)?.unread_count
    }

    /// Body, original and search hit must all be found at one place.
    fn assert_complete(cache: &Cache, folder: &str, uid: u32, subject: &str) {
        let email = cache.get_message(ACC, folder, uid).unwrap().unwrap();
        assert_eq!(email.body_text, Some(format!("text of {subject}")));
        let raw = cache.get_raw_message(ACC, folder, uid).unwrap().unwrap();
        assert_eq!(raw, subject.as_bytes());
        let hits = cache
            .search_emails(subject, &SearchScope::default(), &SearchFilters::default())
            .unwrap();
        let places: Vec<_> = hits.iter().map(|h| (h.folder.as_str(), h.uid)).collect();
        assert_eq!(places, [(folder, uid)]);
    }

    #[test]
    fn renaming_keeps_messages_and_takes_subfolders_along() {
        let cache = cache(&["Work", "Work/2019", "Workshop"]);
        add(&cache, "Work", 1, "alpha");
        add(&cache, "Work/2019", 1, "beta");
        add(&cache, "Workshop", 1, "gamma");

        cache.rename_folder(ACC, "Work", "Büro").unwrap();

        let folders = cache.get_folders(ACC).unwrap();
        let names: Vec<_> = folders.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Büro", "Büro/2019", "Workshop"]);
        assert_complete(&cache, "Büro", 1, "alpha");
        assert_complete(&cache, "Büro/2019", 1, "beta");
        assert_complete(&cache, "Workshop", 1, "gamma");
    }

    #[test]
    fn a_rename_onto_an_existing_folder_changes_nothing() {
        let cache = cache(&["A", "B"]);
        add(&cache, "A", 1, "alpha");
        add(&cache, "B", 1, "beta");
        assert!(cache.rename_folder(ACC, "A", "B").is_err());
        assert_complete(&cache, "A", 1, "alpha");
        assert_complete(&cache, "B", 1, "beta");
    }

    #[test]
    fn deleting_takes_subfolders_and_mail_along() {
        let cache = cache(&["Work", "Work/2019", "Workshop"]);
        add(&cache, "Work", 1, "alpha");
        add(&cache, "Work/2019", 1, "beta");
        add(&cache, "Workshop", 1, "gamma");

        cache.remove_folder_tree(ACC, "Work").unwrap();

        assert_eq!(cache.get_folders(ACC).unwrap().len(), 1);
        let gone = cache.get_raw_message(ACC, "Work/2019", 1).unwrap();
        assert!(gone.is_none());
        assert_complete(&cache, "Workshop", 1, "gamma");
    }

    #[test]
    fn mail_of_folders_that_are_gone_is_forgotten() {
        let cache = cache(&["INBOX", "Old", "Kept"]);
        add(&cache, "INBOX", 1, "alpha");
        add(&cache, "Old", 1, "beta");
        add(&cache, "Old", 2, "gamma");
        add(&cache, "Kept", 1, "delta");
        // Left behind when an earlier version refreshed the list.
        add(&cache, "Older", 1, "epsilon");
        cache.set_message_reminder(ACC, "Old", 2, Some(77)).unwrap();
        let before = cache.get_folders(ACC).unwrap();
        // Created here while the server was still listing.
        cache.insert_folder(ACC, "New").unwrap();
        add(&cache, "New", 1, "zeta");

        let on_server: Vec<_> = before.iter().filter(|f| f.name != "Old").cloned().collect();
        let forget = |on_server| cache.forget_missing_folders(ACC, on_server, &before);
        assert_eq!(forget(&on_server[1..]).unwrap(), 0, "a list without inbox");
        assert_eq!(forget(&on_server).unwrap(), 2);

        let find = |word| {
            cache
                .search_emails(word, &SearchScope::default(), &SearchFilters::default())
                .unwrap()
                .len()
        };
        assert_eq!((find("beta"), find("epsilon")), (0, 0));
        for (folder, uid, subject) in [
            ("INBOX", 1, "alpha"),
            ("Old", 2, "gamma"),
            ("Kept", 1, "delta"),
            ("New", 1, "zeta"),
        ] {
            assert_complete(&cache, folder, uid, subject);
        }

        // The reminder has fired.
        cache.set_message_reminder(ACC, "Old", 2, None).unwrap();
        assert_eq!(forget(&on_server).unwrap(), 1);
        assert_eq!(find("gamma"), 0);
    }

    #[test]
    fn moved_messages_stay_complete_and_avoid_taken_uids() {
        let cache = cache(&["A", "B"]);
        add(&cache, "A", 5, "alpha");
        add(&cache, "A", 6, "beta");
        add(&cache, "A", 9, "gamma");
        add(&cache, "B", 5, "delta");
        cache.mark_message_pending(ACC, "A", 5, "move:B").unwrap();

        assert!(cache.move_local_messages(ACC, "A", &[6, 5], "B").unwrap());

        assert_complete(&cache, "B", 5, "delta");
        assert_complete(&cache, "B", 6, "alpha");
        assert_complete(&cache, "B", 7, "beta");
        assert_complete(&cache, "A", 9, "gamma");
        assert_eq!(cache.get_envelopes(ACC, "B", 10).unwrap().len(), 3);
        assert_eq!(unread(&cache, "A"), Some(1));
        assert_eq!(unread(&cache, "B"), Some(3));
    }

    #[test]
    fn a_missing_message_stops_the_whole_move() {
        let cache = cache(&["A", "B"]);
        add(&cache, "A", 5, "alpha");
        assert!(!cache.move_local_messages(ACC, "A", &[5, 6], "B").unwrap());
        assert_complete(&cache, "A", 5, "alpha");
        assert_eq!(unread(&cache, "A"), Some(1));
        assert_eq!(unread(&cache, "B"), Some(0));
    }
}
