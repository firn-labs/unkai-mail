//! A search as an IMAP `SEARCH` criterion (RFC 3501 §6.4.4).

use chrono::NaiveDate;
use unkai_core::search::{MailQuery, SearchField};

/// Empty if the query is.  A `SEARCH` runs in one folder, so the folder in
/// the query is ignored.
pub(crate) fn criterion(query: &MailQuery) -> String {
    let mut parts: Vec<String> = Vec::new();
    // Dates are those of the server, without time zones.
    if let Some(day) = query.since {
        parts.push(format!("SINCE {}", date(day)));
    }
    if let Some(day) = query.before {
        parts.push(format!("BEFORE {}", date(day)));
    }
    if let Some(unread) = query.unread {
        parts.push(if unread { "UNSEEN" } else { "SEEN" }.into());
    }
    if query.flagged {
        parts.push("FLAGGED".into());
    }
    if query.has_attachment {
        // IMAP can't ask for attachments.  This is what nearly all mail
        // programs send if there are some.
        parts.push("HEADER Content-Type \"multipart/mixed\"".into());
    }
    for text in &query.texts {
        let key = match text.field {
            SearchField::Anywhere => "TEXT",
            SearchField::From => "FROM",
            SearchField::To => "TO",
            SearchField::Cc => "CC",
            SearchField::Subject => "SUBJECT",
            SearchField::Body => "BODY",
        };
        parts.push(format!("{key} \"{}\"", quote(&text.text)));
    }
    parts.join(" ")
}

/// `1-Jan-2026`.  chrono's `%b` is English on every system.
fn date(day: NaiveDate) -> String {
    day.format("%-d-%b-%Y").to_string()
}

/// Escape for a quoted string (RFC 3501 §4.3).  Line breaks aren't allowed
/// there and would start a new command.
fn quote(s: &str) -> String {
    s.replace(char::is_control, " ")
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(query: &str) -> String {
        criterion(&MailQuery::parse(query))
    }

    #[test]
    fn a_search_can_not_contain_a_second_command() {
        assert_eq!(quote("a\r\nb \"c\""), "a  b \\\"c\\\"");
    }

    #[test]
    fn fields_and_text() {
        assert_eq!(
            of("from:alice budget \"big plan\""),
            "FROM \"alice\" TEXT \"budget\" TEXT \"big plan\""
        );
    }

    #[test]
    fn dates() {
        assert_eq!(of("after:2026-01-05"), "SINCE 5-Jan-2026");
        assert_eq!(of("before:2026-02-01"), "BEFORE 1-Feb-2026");
        assert_eq!(of("on:31.01.2026"), "SINCE 31-Jan-2026 BEFORE 1-Feb-2026");
        assert_eq!(of("before:lunch"), "TEXT \"before:lunch\"");
    }

    #[test]
    fn states_are_not_searched_as_text() {
        assert_eq!(of("is:unread is:flagged"), "UNSEEN FLAGGED");
        assert_eq!(of("is:read"), "SEEN");
        assert_eq!(
            of("has:attachment"),
            "HEADER Content-Type \"multipart/mixed\""
        );
    }

    #[test]
    fn the_folder_is_left_out() {
        assert_eq!(of("in:Sent budget"), "TEXT \"budget\"");
        assert_eq!(of("in:Sent"), "");
    }
}
