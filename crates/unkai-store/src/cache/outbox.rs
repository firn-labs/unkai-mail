//! The outbox (#276): mail waits in this table until a server took it.
//!
//! Whoever sends, replaces or deletes a row has to claim it first. Two
//! senders at once would send the mail twice, and a row that is being
//! sent can't be taken back any more. The claims are only kept in
//! memory, so a crash leaves none behind.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use chrono::Utc;
use rusqlite::{OptionalExtension, params};

use super::{Cache, CacheError};

/// How long to wait after a failed attempt. It doubles each time, up to
/// the longest.
const FIRST_RETRY_SECS: i64 = 30;
const LONGEST_RETRY_SECS: i64 = 15 * 60;

/// How long a mail stays back after Compose last said it is open. A
/// window that was closed or crashed must not hold it forever.
const HOLD_SECS: i64 = 5 * 60;

/// The IDs of the claimed rows, shared by all clones of a [`Cache`].
#[derive(Clone, Default)]
pub(super) struct Claims(Arc<Mutex<HashSet<i64>>>);

/// Rows that are open in Compose, and until when they stay back.
#[derive(Clone, Default)]
pub(super) struct Holds(Arc<Mutex<HashMap<i64, i64>>>);

impl Holds {
    fn lock(&self) -> MutexGuard<'_, HashMap<i64, i64>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Claims {
    fn lock(&self) -> MutexGuard<'_, HashSet<i64>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The right to send, replace or delete one outbox row, until dropped.
pub struct OutboxClaim {
    id: i64,
    claims: Claims,
}

impl Drop for OutboxClaim {
    fn drop(&mut self) {
        self.claims.lock().remove(&self.id);
    }
}

impl Cache {
    /// Claim a row. `None` if someone else is working on it.
    ///
    /// The row can be gone already, so read it only now.
    pub fn claim_outbox(&self, id: i64) -> Option<OutboxClaim> {
        self.outbox_claims.lock().insert(id).then(|| OutboxClaim {
            id,
            claims: self.outbox_claims.clone(),
        })
    }

    /// The user is editing this mail: don't send the old version behind
    /// their back. Compose repeats this while it is open.
    pub fn hold_outbox(&self, id: i64, now: i64) {
        self.outbox_holds.lock().insert(id, now + HOLD_SECS);
    }

    /// The rows whose next attempt is due, oldest first, without those on
    /// hold.
    ///
    /// Only the IDs: with its attachments a row can be many megabytes.
    pub fn due_outbox_ids(&self, now: i64) -> Result<Vec<i64>, CacheError> {
        let held = {
            let mut holds = self.outbox_holds.lock();
            holds.retain(|_, until| *until > now);
            holds.clone()
        };
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, attempt_count, last_attempt_at
             FROM outbox_messages
             ORDER BY queued_at, id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, Option<i64>>(2)?,
            ))
        })?;
        let mut due = Vec::new();
        for row in rows {
            let (id, attempts, last) = row?;
            let wait = FIRST_RETRY_SECS << (attempts - 1).clamp(0, 8);
            // The clock could have been set back since.
            let waited =
                last.is_none_or(|last| last > now || now - last >= wait.min(LONGEST_RETRY_SECS));
            if waited && !held.contains_key(&id) {
                due.push(id);
            }
        }
        Ok(due)
    }

    /// Queue a mail and return its ID. `replaces` is the row the user
    /// edited: it goes in the same step, so the mail is never lost and
    /// never there twice.
    pub fn enqueue_outbox(
        &self,
        input: &OutboxEnqueue,
        replaces: Option<&OutboxClaim>,
    ) -> Result<i64, CacheError> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO outbox_messages
               (account_id, outgoing_json, replied_to_json,
                from_header, to_display, subject,
                queued_at, attempt_count, last_attempt_at, last_error,
                skip_sent_copy)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, NULL, NULL, ?8)",
            params![
                input.account_id,
                input.outgoing_json,
                input.replied_to_json,
                input.from_header,
                input.to_display,
                input.subject,
                Utc::now().timestamp(),
                input.skip_sent_copy as i64,
            ],
        )?;
        let id = tx.last_insert_rowid();
        if let Some(claim) = replaces {
            tx.execute("DELETE FROM outbox_messages WHERE id = ?1", [claim.id])?;
        }
        tx.commit()?;
        Ok(id)
    }

    /// Snapshot of one queued message.  Returned by `list_outbox`
    /// for the UI.
    pub fn list_outbox(&self, account_id: &str) -> Result<Vec<OutboxRow>, CacheError> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {OUTBOX_COLUMNS}
             FROM outbox_messages
             WHERE account_id = ?1
             ORDER BY queued_at DESC"
        ))?;
        let rows = stmt.query_map(params![account_id], outbox_row_from_sql)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Every queued row across every account, oldest first.
    pub fn list_all_outbox(&self) -> Result<Vec<OutboxRow>, CacheError> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {OUTBOX_COLUMNS}
             FROM outbox_messages
             ORDER BY queued_at ASC"
        ))?;
        let rows = stmt.query_map(params![], outbox_row_from_sql)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Fetch one queued row by id.
    pub fn get_outbox(&self, id: i64) -> Result<Option<OutboxRow>, CacheError> {
        let conn = self.conn()?;
        let row = conn
            .query_row(
                &format!(
                    "SELECT {OUTBOX_COLUMNS}
                 FROM outbox_messages
                 WHERE id = ?1"
                ),
                params![id],
                outbox_row_from_sql,
            )
            .optional()?;
        Ok(row)
    }

    /// Bookkeeping after a drain attempt failed: bump the count,
    /// stamp the last attempt time, store the human-readable
    /// error.  Doesn't delete — the row stays for the next sweep.
    pub fn record_outbox_failure(&self, id: i64, error: &str) -> Result<(), CacheError> {
        let conn = self.conn()?;
        let now = Utc::now().timestamp();
        conn.execute(
            "UPDATE outbox_messages
             SET attempt_count = attempt_count + 1,
                 last_attempt_at = ?2,
                 last_error = ?3
             WHERE id = ?1",
            params![id, now, error],
        )?;
        Ok(())
    }

    /// Remember that these recipients got their copy of a queued mail.
    pub fn record_outbox_delivery(&self, id: i64, recipients: &[String]) -> Result<(), CacheError> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let known: Option<String> = tx
            .query_row(
                "SELECT delivered_to FROM outbox_messages WHERE id = ?1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        let mut all: Vec<String> = known
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default();
        all.extend_from_slice(recipients);
        let json = serde_json::to_string(&all).unwrap_or_else(|_| "[]".into());
        tx.execute(
            "UPDATE outbox_messages SET delivered_to = ?2 WHERE id = ?1",
            params![id, json],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Drop a queued row, because it was sent or the user deleted it.
    pub fn remove_outbox(&self, claim: &OutboxClaim) -> Result<(), CacheError> {
        let conn = self.conn()?;
        conn.execute("DELETE FROM outbox_messages WHERE id = ?1", [claim.id])?;
        Ok(())
    }

    /// Total queued rows across every account.  Cheap aggregate
    /// for the badge count on the synthetic "Outbox" sidebar
    /// folder.
    pub fn count_outbox(&self) -> Result<u32, CacheError> {
        let conn = self.conn()?;
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM outbox_messages", params![], |r| {
            r.get(0)
        })?;
        Ok(n.max(0) as u32)
    }

    /// Per-account count for the per-account sidebar badge.
    pub fn count_outbox_for_account(&self, account_id: &str) -> Result<u32, CacheError> {
        let conn = self.conn()?;
        let n: i64 = conn.query_row(
            "SELECT COUNT(*) FROM outbox_messages WHERE account_id = ?1",
            params![account_id],
            |r| r.get(0),
        )?;
        Ok(n.max(0) as u32)
    }

    /// Queued-row counts grouped by account (#290).  Drives the
    /// per-account decision of "render the synthetic Outbox folder
    /// in this sidebar?" — the previous global count caused the
    /// folder to leak into every account's sidebar whenever any
    /// account had a pending send.  Accounts with zero queued
    /// rows are omitted so the caller can `?? 0` without an
    /// "Outbox (0)" badge showing up.
    pub fn count_outbox_by_account(&self) -> Result<HashMap<String, u32>, CacheError> {
        let conn = self.conn()?;
        let mut stmt =
            conn.prepare("SELECT account_id, COUNT(*) FROM outbox_messages GROUP BY account_id")?;
        let rows = stmt.query_map([], |r| {
            let id: String = r.get(0)?;
            let n: i64 = r.get(1)?;
            Ok((id, n.max(0) as u32))
        })?;
        let mut out = HashMap::new();
        for r in rows {
            let (id, n) = r?;
            if n > 0 {
                out.insert(id, n);
            }
        }
        Ok(out)
    }
}

/// Row shape inserted into `outbox_messages` by
/// `Cache::enqueue_outbox`.  Mirrors the columns of the table —
/// kept as a separate struct so callers don't have to hand-build
/// a `params![]` tuple at every enqueue site.
#[derive(Debug, Clone)]
pub struct OutboxEnqueue {
    pub account_id: String,
    pub outgoing_json: String,
    pub replied_to_json: Option<String>,
    pub from_header: String,
    pub to_display: String,
    pub subject: String,
    pub skip_sent_copy: bool,
}

/// One queued message read out of `outbox_messages`.  Returned by
/// the `list_outbox` / `get_outbox` / `list_all_outbox` paths.
#[derive(Debug, Clone)]
pub struct OutboxRow {
    pub id: i64,
    pub account_id: String,
    pub outgoing_json: String,
    pub replied_to_json: Option<String>,
    pub from_header: String,
    pub to_display: String,
    pub subject: String,
    pub queued_at: i64,
    pub attempt_count: u32,
    pub last_attempt_at: Option<i64>,
    pub last_error: Option<String>,
    pub skip_sent_copy: bool,
    /// Bare addresses that already have their copy.
    pub delivered_to: Vec<String>,
}

/// What [`outbox_row_from_sql`] reads, in this order.
const OUTBOX_COLUMNS: &str = "id, account_id, outgoing_json, replied_to_json,
    from_header, to_display, subject,
    queued_at, attempt_count, last_attempt_at, last_error,
    skip_sent_copy, delivered_to";

fn outbox_row_from_sql(r: &rusqlite::Row<'_>) -> rusqlite::Result<OutboxRow> {
    Ok(OutboxRow {
        id: r.get(0)?,
        account_id: r.get(1)?,
        outgoing_json: r.get(2)?,
        replied_to_json: r.get(3)?,
        from_header: r.get(4)?,
        to_display: r.get(5)?,
        subject: r.get(6)?,
        queued_at: r.get(7)?,
        attempt_count: r.get::<_, i64>(8)?.max(0) as u32,
        last_attempt_at: r.get(9)?,
        last_error: r.get(10)?,
        skip_sent_copy: r.get::<_, i64>(11)? != 0,
        delivered_to: serde_json::from_str(&r.get::<_, String>(12)?).unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mail(account: &str, subject: &str) -> OutboxEnqueue {
        OutboxEnqueue {
            account_id: account.into(),
            outgoing_json: "{}".into(),
            replied_to_json: None,
            from_header: "x@x".into(),
            to_display: "y@y".into(),
            subject: subject.into(),
            skip_sent_copy: false,
        }
    }

    #[test]
    fn a_row_is_only_claimed_once() {
        let cache = Cache::open_in_memory().unwrap();
        let id = cache.enqueue_outbox(&mail("acc", "a"), None).unwrap();
        let claim = cache.claim_outbox(id).expect("free");
        assert!(cache.clone().claim_outbox(id).is_none());
        drop(claim);
        assert!(cache.claim_outbox(id).is_some());
    }

    #[test]
    fn a_mail_stays_while_it_is_edited() {
        let cache = Cache::open_in_memory().unwrap();
        let id = cache.enqueue_outbox(&mail("acc", "a"), None).unwrap();
        let now = Utc::now().timestamp();
        cache.clone().hold_outbox(id, now);
        assert!(cache.due_outbox_ids(now + 60).unwrap().is_empty());
        // The edited version can still take its place.
        assert!(cache.claim_outbox(id).is_some());
        assert_eq!(cache.due_outbox_ids(now + HOLD_SECS).unwrap(), [id]);
    }

    #[test]
    fn an_edited_mail_takes_the_place_of_the_old_one() {
        let cache = Cache::open_in_memory().unwrap();
        let old = cache.enqueue_outbox(&mail("acc", "old"), None).unwrap();
        let claim = cache.claim_outbox(old).unwrap();
        let new = cache
            .enqueue_outbox(&mail("acc", "new"), Some(&claim))
            .unwrap();
        let ids: Vec<i64> = cache
            .list_all_outbox()
            .unwrap()
            .iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(ids, [new]);
    }

    #[test]
    fn a_failing_mail_is_tried_less_and_less() {
        let cache = Cache::open_in_memory().unwrap();
        let id = cache.enqueue_outbox(&mail("acc", "a"), None).unwrap();
        let now = Utc::now().timestamp();
        let due = |at| !cache.due_outbox_ids(at).unwrap().is_empty();
        assert!(due(now));
        cache.record_outbox_failure(id, "no").unwrap();
        assert!(!due(now + 10));
        assert!(due(now + 40));
        for _ in 0..20 {
            cache.record_outbox_failure(id, "no").unwrap();
        }
        assert!(!due(now + 600));
        assert!(due(now + LONGEST_RETRY_SECS + 10));
    }

    #[test]
    fn outbox_enqueue_list_count_remove_roundtrip() {
        let cache = Cache::open_in_memory().unwrap();
        assert_eq!(cache.count_outbox().unwrap(), 0);
        assert!(cache.list_outbox("acc-a").unwrap().is_empty());

        let id = cache
            .enqueue_outbox(&OutboxEnqueue {
                account_id: "acc-a".into(),
                outgoing_json: r#"{"from":"a@x","to":["b@x"],"cc":[],"bcc":[],"reply_to":null,"subject":"hi","body_text":"hello","body_html":null,"attachments":[]}"#.into(),
                replied_to_json: None,
                from_header: "a@x".into(),
                to_display: "b@x".into(),
                subject: "hi".into(),
                skip_sent_copy: false,
            }, None)
            .unwrap();
        assert!(id > 0);
        assert_eq!(cache.count_outbox().unwrap(), 1);
        assert_eq!(cache.count_outbox_for_account("acc-a").unwrap(), 1);
        assert_eq!(cache.count_outbox_for_account("acc-other").unwrap(), 0);

        for name in ["b@x", "c@x"] {
            cache.record_outbox_delivery(id, &[name.into()]).unwrap();
        }
        let delivered = cache.get_outbox(id).unwrap().unwrap().delivered_to;
        assert_eq!(delivered, ["b@x", "c@x"]);
        // Per-account map: acc-a present with 1, acc-other omitted.
        let by_acc = cache.count_outbox_by_account().unwrap();
        assert_eq!(by_acc.get("acc-a").copied(), Some(1));
        assert!(!by_acc.contains_key("acc-other"));

        let rows = cache.list_outbox("acc-a").unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].subject, "hi");
        assert_eq!(rows[0].attempt_count, 0);
        assert!(rows[0].last_error.is_none());

        // Failure bookkeeping bumps the count + records the error,
        // but the row stays for the next sweep.
        cache
            .record_outbox_failure(id, "Connection refused")
            .unwrap();
        let rows = cache.list_outbox("acc-a").unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].attempt_count, 1);
        assert_eq!(rows[0].last_error.as_deref(), Some("Connection refused"));
        assert!(rows[0].last_attempt_at.is_some());

        // get_outbox returns the same shape by id.
        let one = cache.get_outbox(id).unwrap().unwrap();
        assert_eq!(one.id, id);
        assert_eq!(one.subject, "hi");

        // Removal drops the row + clears the count.
        let claim = cache.claim_outbox(id).unwrap();
        cache.remove_outbox(&claim).unwrap();
        assert_eq!(cache.count_outbox().unwrap(), 0);
        assert!(cache.list_outbox("acc-a").unwrap().is_empty());
        assert!(cache.get_outbox(id).unwrap().is_none());
        assert!(cache.count_outbox_by_account().unwrap().is_empty());
    }

    #[test]
    fn outbox_list_all_orders_oldest_first() {
        let cache = Cache::open_in_memory().unwrap();
        let a = cache.enqueue_outbox(&mail("acc-a", "first"), None).unwrap();
        // Sleep one second so the queued_at timestamps differ —
        // SQLite's strftime resolution is per-second.
        std::thread::sleep(std::time::Duration::from_secs(1));
        let b = cache
            .enqueue_outbox(&mail("acc-b", "second"), None)
            .unwrap();

        let all = cache.list_all_outbox().unwrap();
        assert_eq!(all.len(), 2);
        // The drain sweep relies on oldest-first so the user's
        // earlier sends ship before later ones.
        assert_eq!(all[0].id, a);
        assert_eq!(all[0].subject, "first");
        assert_eq!(all[1].id, b);
        assert_eq!(all[1].subject, "second");
    }
}
