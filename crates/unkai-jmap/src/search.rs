//! A search as a filter for `Email/query` (RFC 8621 §4.4.1).

use chrono::{NaiveDate, SecondsFormat};
use serde_json::{Value, json};
use unkai_core::search::{MailQuery, SearchField, SearchText, start_of_day};

/// Everything in one mailbox that matches.  The folder in the query is
/// ignored, as the caller already picked the mailbox.
pub(crate) fn filter(mailbox_id: &str, query: &MailQuery) -> Value {
    let mut conditions = vec![json!({ "inMailbox": mailbox_id })];
    if let Some(day) = query.since {
        conditions.push(json!({ "after": date(day) }));
    }
    if let Some(day) = query.before {
        conditions.push(json!({ "before": date(day) }));
    }
    if let Some(unread) = query.unread {
        let key = if unread { "notKeyword" } else { "hasKeyword" };
        conditions.push(json!({ key: "$seen" }));
    }
    if query.flagged {
        conditions.push(json!({ "hasKeyword": "$flagged" }));
    }
    if query.has_attachment {
        conditions.push(json!({ "hasAttachment": true }));
    }
    for text in &query.texts {
        let key = match text.field {
            SearchField::Anywhere => "text",
            SearchField::From => "from",
            SearchField::To => "to",
            SearchField::Cc => "cc",
            SearchField::Subject => "subject",
            SearchField::Body => "body",
        };
        conditions.push(json!({ key: search_text(text) }));
    }
    // One condition can't have the same property twice, as in
    // `subject:a subject:b`, so each gets its own.
    json!({ "operator": "AND", "conditions": conditions })
}

/// `after` includes this moment and `before` doesn't, as in our syntax.
fn date(day: NaiveDate) -> String {
    start_of_day(day).to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// The server splits a text at spaces and looks for each word, unless it is
/// in quotes.  Both kinds of quotes count, also a single one in a word.
fn search_text(text: &SearchText) -> String {
    let special = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '\\');
    if text.exact || text.text.contains(special) {
        let escaped = text.text.replace('\\', "\\\\").replace('"', "\\\"");
        format!("\"{escaped}\"")
    } else {
        text.text.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The conditions after the one for the mailbox.
    fn conditions(query: &str) -> Value {
        let mut filter = filter("in", &MailQuery::parse(query));
        assert_eq!(filter["operator"], "AND");
        let mut conditions = filter["conditions"].take();
        let mailbox = conditions.as_array_mut().unwrap().remove(0);
        assert_eq!(mailbox, json!({ "inMailbox": "in" }));
        conditions
    }

    #[test]
    fn texts_are_quoted_only_if_needed() {
        assert_eq!(
            conditions("from:alice subject:\"weekly update\" subject:x \"big\" don't a\\b in:Sent"),
            json!([
                { "from": "alice" },
                { "subject": "\"weekly update\"" },
                { "subject": "x" },
                { "text": "\"big\"" },
                { "text": "\"don't\"" },
                { "text": "\"a\\\\b\"" },
            ])
        );
    }

    #[test]
    fn states() {
        assert_eq!(
            conditions("is:unread is:flagged has:attachment"),
            json!([
                { "notKeyword": "$seen" },
                { "hasKeyword": "$flagged" },
                { "hasAttachment": true },
            ])
        );
        assert_eq!(conditions("is:read"), json!([{ "hasKeyword": "$seen" }]));
    }

    #[test]
    fn dates_are_moments_in_utc() {
        let day = |d| date(NaiveDate::from_ymd_opt(2026, 3, d).unwrap());
        assert!(day(1).ends_with('Z'));
        assert_eq!(
            conditions("on:2026-03-01"),
            json!([{ "after": day(1) }, { "before": day(2) }])
        );
    }
}
