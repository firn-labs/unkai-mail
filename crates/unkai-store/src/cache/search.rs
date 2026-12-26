//! Full-text search over the cached mail corpus (Issue #15).
//!
//! # How this works
//!
//! The cache schema (see `schema.rs`, migration v3 → v4) carries an
//! FTS5 virtual table `search_index` with the columns `subject`,
//! `from_addr`, `to_addrs`, `cc_addrs`, and `body`. Triggers keep it
//! in sync with `messages` / `message_bodies`, so every write through
//! the normal upsert paths also lands in the index for free.
//!
//! This module is the *read* side: parse a user query into field
//! filters + a free-text match expression, run it, and return
//! enriched envelopes with highlighted snippets.
//!
//! # Query syntax
//!
//! See [`unkai_core::search`], which parses it for all kinds of search.
//! Here the texts become an FTS5 expression (`column:term`) and the rest
//! `WHERE` clauses on the real columns.

use chrono::{DateTime, TimeZone, Utc};
use rusqlite::{ToSql, params_from_iter};
use serde::{Deserialize, Serialize};
use unkai_core::search::{MailQuery, SearchField, start_of_day};

use crate::cache::{Cache, CacheError};

/// Optional scope narrowing — the standard "current folder vs.
/// all folders" scope selector. `Current folder` is represented by
/// passing `Some(folder)`; "all folders across all accounts" is
/// the empty `SearchScope`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchScope {
    /// Limit to this account id, or all accounts if `None`.
    #[serde(default)]
    pub account_id: Option<String>,
    /// Limit to this folder, or all folders if `None`.
    #[serde(default)]
    pub folder: Option<String>,
    /// Maximum number of results. Defaults to 200 when zero / missing
    /// to keep a runaway query from choking the UI.
    #[serde(default)]
    pub limit: u32,
}

/// Additional explicit filters layered on top of the operator parse.
/// The UI can drive these as toggle chips without touching the query
/// string — keeps "has attachment" / "unread" one click away even when
/// the user is typing free text.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchFilters {
    #[serde(default)]
    pub unread_only: bool,
    #[serde(default)]
    pub flagged_only: bool,
    #[serde(default)]
    pub has_attachment: bool,
    /// Unix epoch seconds — inclusive lower bound.
    #[serde(default)]
    pub date_from: Option<i64>,
    /// Unix epoch seconds — inclusive upper bound.
    #[serde(default)]
    pub date_to: Option<i64>,
    /// For whoever must not read encrypted mail: words that are only in
    /// the decrypted text don't match.  Hiding the snippet isn't enough,
    /// as the hit alone tells that the word is in there, and one word
    /// after the other gives the whole text.
    #[serde(default)]
    pub ignore_encrypted_text: bool,
}

/// A single search hit. Carries enough fields to render a mail-list
/// row without a second lookup, plus a highlighted snippet for the
/// results pane.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub account_id: String,
    pub folder: String,
    pub uid: u32,
    pub from: String,
    pub subject: String,
    pub date: DateTime<Utc>,
    pub is_read: bool,
    pub is_starred: bool,
    pub has_attachments: bool,
    /// FTS5 `snippet()` output with `<mark>…</mark>` around matches.
    /// Empty string when the query is purely filter-based.
    pub snippet: String,
    /// Kebab-case `unkai_crypto::Protection` for the hit, same
    /// sourcing as the envelope read paths: `COALESCE(b.protection,
    /// m.protection)` (#440).  Consumers that surface snippets to
    /// third parties (the MCP mail tools) need this to know when a
    /// snippet was cut from decrypted E2E-encrypted plaintext —
    /// the FTS index stores whatever `message_bodies` holds, which
    /// for auto-unlock accounts is the decrypted text.  `None` =
    /// plain message or body not fetched yet.
    pub protection: Option<String>,
}

impl Cache {
    /// Run a search against the local FTS5 index.
    ///
    /// Returns hits newest-first. The query is parsed by
    /// [`MailQuery`]; `scope` restricts to an account/folder and
    /// caps the result count; `filters` layers boolean toggles on
    /// top (UI chips). An empty query with only filters is valid and
    /// returns the newest matching messages — equivalent to a
    /// "Has attachments" sidebar filter on its own.
    pub fn search_emails(
        &self,
        query: &str,
        scope: &SearchScope,
        filters: &SearchFilters,
    ) -> Result<Vec<SearchHit>, CacheError> {
        let parsed = MailQuery::parse(query);
        let expression = match_expression(&parsed);
        let conn = self.conn()?;

        // Build SQL + bindings incrementally so we can toggle the
        // FTS5 join off when there's no text to match (pure filter
        // query) — saves a virtual-table scan.
        let mut sql = String::from(
            "SELECT m.account_id, m.folder, m.uid, m.from_addr, m.subject,
                    m.internal_date, m.is_read, m.is_starred,
                    COALESCE(b.has_attachments, 0) AS has_attachments,
                    COALESCE(b.protection, m.protection) AS protection,",
        );
        let mut params: Vec<Box<dyn ToSql>> = Vec::new();

        if !expression.is_empty() {
            // Snippet args: (table, col, start, end, ellipsis, tokens).
            // `col = -1` tells FTS5 "pick the best matching column".
            sql.push_str(" snippet(search_index, -1, '<mark>', '</mark>', '…', 16) AS snippet ");
            sql.push_str(
                "FROM search_index
                 INNER JOIN search_meta sm ON sm.rowid = search_index.rowid
                 INNER JOIN messages m
                   ON m.account_id = sm.account_id
                   AND m.folder = sm.folder
                   AND m.uid = sm.uid
                 LEFT JOIN message_bodies b
                   ON b.account_id = m.account_id
                   AND b.folder = m.folder
                   AND b.uid = m.uid
                 WHERE search_index MATCH ?
                   AND m.pending_action IS NULL",
            );
            params.push(Box::new(expression.clone()));
            if filters.ignore_encrypted_text {
                sql.push_str(
                    " AND (COALESCE(b.protection, m.protection, '')
                             NOT IN ('encrypted', 'signed-and-encrypted')
                           OR search_index.rowid IN (
                             SELECT rowid FROM search_index WHERE search_index MATCH ?))",
                );
                params.push(Box::new(format!(
                    "{{subject from_addr to_addrs cc_addrs}} : ({expression})"
                )));
            }
        } else {
            sql.push_str(
                " '' AS snippet
                 FROM messages m
                 LEFT JOIN message_bodies b
                   ON b.account_id = m.account_id
                   AND b.folder = m.folder
                   AND b.uid = m.uid
                 WHERE 1 = 1
                   AND m.pending_action IS NULL",
            );
        }

        // Apply scope + filters. Parameters are appended in the same
        // order we push them into `params`.
        if let Some(acc) = &scope.account_id {
            sql.push_str(" AND m.account_id = ?");
            params.push(Box::new(acc.clone()));
        }
        // Folder: an explicit `in:`/`folder:` operator beats the UI
        // scope selector (typing it is the more deliberate act), and
        // `in:anywhere` drops the restriction entirely. The operator
        // path matches case-insensitively because users type `in:sent`
        // while IMAP reports `Sent`; the scope path stays exact since
        // it carries a folder name the app itself supplied.
        if let Some(f) = &parsed.folder {
            sql.push_str(" AND m.folder = ? COLLATE NOCASE");
            params.push(Box::new(f.clone()));
        } else if let Some(f) = &scope.folder
            && !parsed.any_folder
        {
            sql.push_str(" AND m.folder = ?");
            params.push(Box::new(f.clone()));
        }
        if filters.unread_only {
            sql.push_str(" AND m.is_read = 0");
        }
        if filters.flagged_only {
            sql.push_str(" AND m.is_starred = 1");
        }
        if filters.has_attachment {
            sql.push_str(" AND COALESCE(b.has_attachments, 0) = 1");
        }
        // Date bounds: UI-filter bounds and operator bounds (`after:` /
        // `before:` / `on:`) intersect — every source only ever narrows.
        let parsed_from = parsed.since.map(|day| start_of_day(day).timestamp());
        let parsed_to = parsed.before.map(|day| start_of_day(day).timestamp() - 1);
        let date_from = match (filters.date_from, parsed_from) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        let date_to = match (filters.date_to, parsed_to) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        if let Some(from) = date_from {
            sql.push_str(" AND m.internal_date >= ?");
            params.push(Box::new(from));
        }
        if let Some(to) = date_to {
            sql.push_str(" AND m.internal_date <= ?");
            params.push(Box::new(to));
        }

        // Fold operator-based filters from the parsed query.
        if parsed.unread == Some(true) {
            sql.push_str(" AND m.is_read = 0");
        } else if parsed.unread == Some(false) {
            sql.push_str(" AND m.is_read = 1");
        }
        if parsed.flagged {
            sql.push_str(" AND m.is_starred = 1");
        }
        if parsed.has_attachment {
            sql.push_str(" AND COALESCE(b.has_attachments, 0) = 1");
        }

        sql.push_str(" ORDER BY m.internal_date DESC LIMIT ?");
        let limit = if scope.limit == 0 { 200 } else { scope.limit };
        params.push(Box::new(limit as i64));

        let mut stmt = conn.prepare(&sql)?;
        let param_refs: Vec<&dyn ToSql> = params.iter().map(|p| &**p).collect();
        let rows = stmt.query_map(params_from_iter(param_refs.iter()), |r| {
            let ts: i64 = r.get(5)?;
            let date = Utc.timestamp_opt(ts, 0).single().unwrap_or_else(Utc::now);
            Ok(SearchHit {
                account_id: r.get(0)?,
                folder: r.get(1)?,
                uid: r.get::<_, i64>(2)? as u32,
                from: r.get(3)?,
                subject: r.get(4)?,
                date,
                is_read: r.get::<_, i64>(6)? != 0,
                is_starred: r.get::<_, i64>(7)? != 0,
                has_attachments: r.get::<_, i64>(8)? != 0,
                protection: r.get(9)?,
                snippet: r.get(10)?,
            })
        })?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }
}

// ── FTS5 expression ─────────────────────────────────────────────

/// The `MATCH` expression for the texts of a query.  FTS5 combines terms
/// with AND.
fn match_expression(query: &MailQuery) -> String {
    let terms = query.texts.iter().map(|t| {
        let term = if t.exact {
            fts_phrase(&t.text)
        } else {
            fts_term(&t.text)
        };
        let column = match t.field {
            SearchField::Anywhere => return term,
            SearchField::From => "from_addr",
            SearchField::To => "to_addrs",
            SearchField::Cc => "cc_addrs",
            SearchField::Subject => "subject",
            SearchField::Body => "body",
        };
        format!("{column}:{term}")
    });
    terms.collect::<Vec<_>>().join(" ")
}

/// Sanitise and wrap a free-text term for FTS5.
///
/// We want "as-you-type" matching — a user typing `dam` should already
/// see hits for `damm`, `damage`, etc. FTS5 expresses that with the
/// `"term"*` prefix-match operator.  The quotes are always there, or
/// `OR` and `NOT` would be operators and a sentence with them an error.
///
/// Only plain letters/digits get the `*`: with punctuation in it,
/// `c++` would become `c*` and match nearly everything.
fn fts_term(word: &str) -> String {
    let all_safe = word.chars().all(|c| c.is_alphanumeric() || c == '_');
    if all_safe {
        format!("\"{word}\"*")
    } else {
        fts_phrase(word)
    }
}

/// Wrap a phrase in FTS5 phrase syntax. Unlike [`fts_term`], phrases
/// are always quoted — the user explicitly asked for exact match by
/// typing the surrounding quotes, so we don't want to silently convert
/// them into a prefix search.
fn fts_phrase(phrase: &str) -> String {
    // FTS5 stops reading at a NUL.
    let escaped = phrase.replace('"', "\"\"").replace('\0', " ");
    format!("\"{escaped}\"")
}

// ── Tests ───────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::Cache;
    use chrono::{Duration, Local, NaiveDate};
    use unkai_core::models::Email;

    fn open() -> Cache {
        Cache::open_in_memory().expect("open in-memory cache")
    }

    fn email(uid: u32, folder: &str, subject: &str, body: &str, from: &str) -> Email {
        Email {
            id: format!("{folder}:{uid}"),
            account_id: "acc".into(),
            folder: folder.into(),
            from: from.into(),
            to: vec!["bob@example.com".into()],
            cc: vec![],
            bcc: Vec::new(),
            subject: subject.into(),
            body_text: Some(body.into()),
            body_html: None,
            date: Utc::now() - Duration::seconds(uid as i64),
            is_read: false,
            is_starred: false,
            has_attachments: false,
            attachments: vec![],
            message_id: None,
            in_reply_to: None,
            references_ids: Vec::new(),
            protection: None,
            encrypted_with: None,
            signature_status: None,
            signer_fingerprint: None,
            is_pinned: false,
            reminder_at: None,
            priority: None,
            priority_override: None,
            mdn_requested_to: None,
            mdn_handled: None,
            has_calendar: false,
        }
    }

    #[test]
    fn plain_words_match_longer_ones_and_phrases_do_not() {
        // Typing `dam` already finds `damage`.
        let expression = |query| match_expression(&MailQuery::parse(query));
        assert_eq!(
            expression("from:alice \"quarterly report\" budget subject:\"a b\""),
            "from_addr:\"alice\"* \"quarterly report\" \"budget\"* subject:\"a b\""
        );
        assert_eq!(expression("c++ before:lunch"), "\"c++\" \"before:lunch\"");
        assert_eq!(expression("is:unread after:2026"), "");
    }

    /// Local noon on the given day, as the UTC instant the cache
    /// stores. Noon keeps the tests timezone-proof: whatever offset
    /// the machine runs, noon local is safely inside the local day
    /// the date operators resolve against.
    fn local_noon(y: i32, m: u32, d: u32) -> DateTime<Utc> {
        let naive = NaiveDate::from_ymd_opt(y, m, d)
            .unwrap()
            .and_hms_opt(12, 0, 0)
            .unwrap();
        Local
            .from_local_datetime(&naive)
            .earliest()
            .unwrap()
            .with_timezone(&Utc)
    }

    #[test]
    fn search_matches_subject_and_body() {
        let cache = open();
        cache
            .upsert_message(&email(
                1,
                "INBOX",
                "Budget planning Q2",
                "Please review the attached spreadsheet.",
                "alice@example.com",
            ))
            .unwrap();
        cache
            .upsert_message(&email(
                2,
                "INBOX",
                "Lunch tomorrow?",
                "Want to grab lunch?",
                "bob@example.com",
            ))
            .unwrap();

        let hits = cache
            .search_emails("budget", &SearchScope::default(), &SearchFilters::default())
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].subject, "Budget planning Q2");
        assert!(hits[0].snippet.contains("<mark>"));
    }

    #[test]
    fn search_hit_carries_protection() {
        // #440: consumers that hand snippets to third parties (the
        // MCP mail tools) decide redaction from the hit itself, so
        // the body row's protection has to ride along.
        let cache = open();
        let mut encrypted = email(1, "INBOX", "Plans", "the secret rendezvous point", "a@x.de");
        encrypted.protection = Some("encrypted".into());
        cache.upsert_message(&encrypted).unwrap();
        cache
            .upsert_message(&email(2, "INBOX", "Plans", "the public agenda", "b@x.de"))
            .unwrap();

        let hits = cache
            .search_emails("plans", &SearchScope::default(), &SearchFilters::default())
            .unwrap();
        assert_eq!(hits.len(), 2);
        let by_uid = |uid| hits.iter().find(|h| h.uid == uid).unwrap();
        assert_eq!(by_uid(1).protection.as_deref(), Some("encrypted"));
        assert_eq!(by_uid(2).protection, None);

        // Pure-filter queries go through the no-FTS branch — the
        // column must be projected there too.
        let filters = SearchFilters {
            unread_only: true,
            ..Default::default()
        };
        let hits = cache
            .search_emails("", &SearchScope::default(), &filters)
            .unwrap();
        assert_eq!(hits.len(), 2);
        let by_uid = |uid| hits.iter().find(|h| h.uid == uid).unwrap();
        assert_eq!(by_uid(1).protection.as_deref(), Some("encrypted"));
    }

    #[test]
    fn encrypted_text_can_be_left_out() {
        let cache = open();
        for (uid, protection) in [(1, "encrypted"), (2, "signed-and-encrypted"), (3, "signed")] {
            let mut mail = email(uid, "INBOX", "Plans", "meet at the harbour", "a@x.de");
            mail.protection = Some(protection.into());
            cache.upsert_message(&mail).unwrap();
        }
        let search = |query: &str, ignore_encrypted_text| {
            let filters = SearchFilters {
                ignore_encrypted_text,
                ..Default::default()
            };
            let hits = cache
                .search_emails(query, &SearchScope::default(), &filters)
                .unwrap();
            let mut uids: Vec<_> = hits.iter().map(|h| h.uid).collect();
            uids.sort();
            uids
        };
        for query in [
            "harbour",
            "body:harbour",
            "\"the harbour\"",
            "plans harbour",
            "subject:plans body:harbour",
        ] {
            assert_eq!(search(query, true), [3], "{query}");
            assert_eq!(search(query, false), [1, 2, 3], "{query}");
        }
        // What isn't encrypted is still found.
        for query in ["plans", "subject:plans", "from:x.de plans", ""] {
            assert_eq!(search(query, true), [1, 2, 3], "{query}");
        }
    }

    #[test]
    fn search_filters_by_scope() {
        let cache = open();
        cache
            .upsert_message(&email(1, "INBOX", "Alpha", "hello", "a@x.de"))
            .unwrap();
        cache
            .upsert_message(&email(2, "Sent", "Alpha", "hello", "a@x.de"))
            .unwrap();

        let scope = SearchScope {
            account_id: Some("acc".into()),
            folder: Some("Sent".into()),
            limit: 10,
        };
        let hits = cache
            .search_emails("alpha", &scope, &SearchFilters::default())
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].folder, "Sent");
    }

    #[test]
    fn search_operator_from() {
        let cache = open();
        cache
            .upsert_message(&email(1, "INBOX", "Hi", "body", "alice@example.com"))
            .unwrap();
        cache
            .upsert_message(&email(2, "INBOX", "Hi", "body", "bob@example.com"))
            .unwrap();

        let hits = cache
            .search_emails(
                "from:alice",
                &SearchScope::default(),
                &SearchFilters::default(),
            )
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert!(hits[0].from.contains("alice"));
    }

    #[test]
    fn search_operators_combine_with_and() {
        // Multiple operators (the advanced-search panel emits e.g.
        // `from:… subject:…`) must intersect — a hit has to satisfy
        // every operator, not any one of them.
        let cache = open();
        cache
            .upsert_message(&email(
                1,
                "INBOX",
                "Status report",
                "body",
                "alice@example.com",
            ))
            .unwrap();
        cache
            .upsert_message(&email(
                2,
                "INBOX",
                "Lunch plans",
                "body",
                "alice@example.com",
            ))
            .unwrap();
        cache
            .upsert_message(&email(
                3,
                "INBOX",
                "Status report",
                "body",
                "bob@example.com",
            ))
            .unwrap();

        // Bare-word operands, typed by hand.
        let hits = cache
            .search_emails(
                "from:alice subject:report",
                &SearchScope::default(),
                &SearchFilters::default(),
            )
            .unwrap();
        assert_eq!(hits.len(), 1, "bare operands must AND");
        assert_eq!(hits[0].uid, 1);

        // Full-address operand — what a contact pick in the advanced
        // panel commits into `from:`.
        let hits = cache
            .search_emails(
                "from:alice@example.com subject:report",
                &SearchScope::default(),
                &SearchFilters::default(),
            )
            .unwrap();
        assert_eq!(hits.len(), 1, "address operand must AND with subject");
        assert_eq!(hits[0].uid, 1);

        // Operator + state filter + free text all intersect too.
        let hits = cache
            .search_emails(
                "report from:bob",
                &SearchScope::default(),
                &SearchFilters::default(),
            )
            .unwrap();
        assert_eq!(hits.len(), 1, "free text must AND with operators");
        assert_eq!(hits[0].uid, 3);
    }

    #[test]
    fn search_filter_unread_only() {
        let cache = open();
        let mut read_mail = email(1, "INBOX", "one", "body", "a@x.de");
        read_mail.is_read = true;
        let unread_mail = email(2, "INBOX", "two", "body", "b@x.de");
        cache.upsert_message(&read_mail).unwrap();
        cache.upsert_message(&unread_mail).unwrap();

        let filters = SearchFilters {
            unread_only: true,
            ..Default::default()
        };
        let hits = cache
            .search_emails("", &SearchScope::default(), &filters)
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].uid, 2);
    }

    #[test]
    fn search_filter_has_attachment() {
        let cache = open();
        let plain = email(1, "INBOX", "no att", "body", "a@x.de");
        let mut att = email(2, "INBOX", "with att", "body", "b@x.de");
        att.has_attachments = true;
        cache.upsert_message(&plain).unwrap();
        cache.upsert_message(&att).unwrap();

        let hits = cache
            .search_emails(
                "",
                &SearchScope::default(),
                &SearchFilters {
                    has_attachment: true,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert!(hits[0].has_attachments);
    }

    #[test]
    fn search_empty_query_returns_recent() {
        let cache = open();
        for i in 0..5 {
            cache
                .upsert_message(&email(i + 1, "INBOX", &format!("subj {i}"), "b", "a@x.de"))
                .unwrap();
        }
        let hits = cache
            .search_emails("", &SearchScope::default(), &SearchFilters::default())
            .unwrap();
        assert_eq!(hits.len(), 5);
    }

    /// Nothing the user can type may be an FTS5 syntax error.
    #[test]
    fn search_never_fails_on_the_input() {
        let cache = open();
        cache
            .upsert_message(&email(1, "INBOX", "Now OR never", "text", "a@example.com"))
            .unwrap();
        let search = |query: &str| {
            cache
                .search_emails(query, &SearchScope::default(), &SearchFilters::default())
                .unwrap_or_else(|e| panic!("{query:?}: {e}"))
                .len()
        };
        for query in [
            "now OR never",
            "or",
            "subject:OR",
            "from:\"\" never",
            "from:\" \"",
        ] {
            assert_eq!(search(query), 1, "{query:?}");
        }
        for query in ["NOT now AND", "NEAR(", "from:OR"] {
            assert_eq!(search(query), 0, "{query:?}");
        }
        for query in [
            "-", "*", "\"", "(", ")", "a:b:c", "^x", "from:-", "'", "{a}", "\"\"\"\"", "x\0y",
        ] {
            search(query);
        }
    }

    #[test]
    fn search_matches_partial_prefix() {
        // User typed "dam" — we expect hits on "damm" and "damage"
        // via FTS5's prefix-match operator, not just exact "dam".
        let cache = open();
        cache
            .upsert_message(&email(1, "INBOX", "Damm das Tor", "body", "a@x.de"))
            .unwrap();
        cache
            .upsert_message(&email(
                2,
                "INBOX",
                "report",
                "damage assessment overdue",
                "b@x.de",
            ))
            .unwrap();
        cache
            .upsert_message(&email(3, "INBOX", "unrelated", "nothing", "c@x.de"))
            .unwrap();

        let hits = cache
            .search_emails("dam", &SearchScope::default(), &SearchFilters::default())
            .unwrap();
        assert_eq!(hits.len(), 2);
        // Snippet should wrap the partial match.
        assert!(hits.iter().all(|h| h.snippet.contains("<mark>")));
    }

    #[test]
    fn search_results_newest_first() {
        let cache = open();
        cache
            .upsert_message(&email(1, "INBOX", "budget old", "b", "a@x.de"))
            .unwrap();
        cache
            .upsert_message(&email(2, "INBOX", "budget new", "b", "a@x.de"))
            .unwrap();

        let hits = cache
            .search_emails("budget", &SearchScope::default(), &SearchFilters::default())
            .unwrap();
        assert_eq!(hits.len(), 2);
        // uid 1 has the smaller offset per the `email()` helper
        // (`now - uid seconds`), so it's the newer message.
        assert_eq!(hits[0].uid, 1);
        assert_eq!(hits[1].uid, 2);
    }

    /// Three messages spread across three months, searched with every
    /// date-operator shape.
    #[test]
    fn search_date_operators() {
        let cache = open();
        let dates = [
            (1, local_noon(2026, 1, 15)),
            (2, local_noon(2026, 2, 15)),
            (3, local_noon(2026, 3, 15)),
        ];
        for (uid, date) in dates {
            let mut e = email(uid, "INBOX", "monthly report", "body", "a@x.de");
            e.date = date;
            cache.upsert_message(&e).unwrap();
        }

        let uids = |query: &str| -> Vec<u32> {
            let mut hits: Vec<u32> = cache
                .search_emails(query, &SearchScope::default(), &SearchFilters::default())
                .unwrap()
                .into_iter()
                .map(|h| h.uid)
                .collect();
            hits.sort_unstable();
            hits
        };

        assert_eq!(uids("report after:2026-02-01"), vec![2, 3]);
        assert_eq!(uids("report before:2026-02-01"), vec![1]);
        assert_eq!(uids("report on:2026-02-15"), vec![2]);
        assert_eq!(uids("report on:2026-02"), vec![2]);
        assert_eq!(uids("report after:2026-01-20 before:2026-03-01"), vec![2]);
        // Date operators also work with no text at all (pure-filter
        // branch, no FTS join).
        assert_eq!(uids("on:2026-03"), vec![3]);
    }

    #[test]
    fn search_in_operator_overrides_scope() {
        let cache = open();
        cache
            .upsert_message(&email(1, "INBOX", "Alpha", "hello", "a@x.de"))
            .unwrap();
        cache
            .upsert_message(&email(2, "Sent", "Alpha", "hello", "a@x.de"))
            .unwrap();

        let inbox_scope = SearchScope {
            account_id: Some("acc".into()),
            folder: Some("INBOX".into()),
            limit: 10,
        };

        // `in:` beats the scope's folder — lower-case operand matches
        // the real folder name case-insensitively.
        let hits = cache
            .search_emails("alpha in:sent", &inbox_scope, &SearchFilters::default())
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].folder, "Sent");

        // `in:anywhere` widens a folder-scoped search to all folders.
        let hits = cache
            .search_emails("alpha in:anywhere", &inbox_scope, &SearchFilters::default())
            .unwrap();
        assert_eq!(hits.len(), 2);

        // Without either operator the scope still applies.
        let hits = cache
            .search_emails("alpha", &inbox_scope, &SearchFilters::default())
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].folder, "INBOX");
    }

    #[test]
    fn the_index_follows_deleted_changed_and_moved_mail() {
        let cache = open();
        let add = |uid, subject, body| {
            cache
                .upsert_message(&email(uid, "INBOX", subject, body, "a@x.de"))
                .unwrap();
        };
        let found = |word: &str| -> Vec<(String, u32)> {
            cache
                .search_emails(word, &SearchScope::default(), &SearchFilters::default())
                .unwrap()
                .into_iter()
                .map(|hit| (hit.folder, hit.uid))
                .collect()
        };
        let inbox = |uid| vec![("INBOX".to_string(), uid)];

        // Deleting the newest mail used to shift everything after it.
        add(1, "alpha", "apple");
        add(2, "bravo", "banana");
        cache.remove_envelope("acc", "INBOX", 2).unwrap();
        add(3, "charlie", "cherry");
        add(4, "delta", "date");
        assert!(found("bravo").is_empty() && found("banana").is_empty());
        assert_eq!(found("charlie"), inbox(3));
        assert_eq!(found("cherry"), inbox(3));
        assert_eq!(found("delta"), inbox(4));

        // The same mail again, then with another text.
        add(4, "delta", "date");
        assert_eq!(found("date"), inbox(4));
        add(4, "echo", "elder");
        assert!(found("delta").is_empty() && found("date").is_empty());
        assert_eq!(found("echo"), inbox(4));
        assert_eq!(found("elder"), inbox(4));

        cache.rename_folder("acc", "INBOX", "Old").unwrap();
        assert_eq!(found("cherry"), [("Old".to_string(), 3)]);
    }
}
