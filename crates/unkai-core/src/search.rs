//! What the user typed into the search field, independent of who searches.
//!
//! [`MailQuery::parse`] is the only place that knows the syntax.  The local
//! index, IMAP and JMAP each translate the result into their own language,
//! so a query means the same everywhere.
//!
//! - `from:alice`, `to:bob`, `cc:carol`, `subject:foo`, `body:bar`
//! - `"exact phrase"` and plain words: anywhere in the mail
//! - `has:attachment`, `is:unread`, `is:read`, `is:flagged`
//! - `after:2026-01-31`: that day or later (`since:` alias)
//! - `before:2026-01-31`: strictly before that day
//! - `on:2026-01-31`: within that day
//! - `in:Sent`: only that folder (`folder:` alias); `in:anywhere` widens a
//!   search of one folder to all of them
//!
//! Dates are `YYYY-MM-DD`, `YYYY/MM/DD`, `DD.MM.YYYY`, or `YYYY-MM` and
//! `YYYY` for a whole month or year.  They mean days in the user's time
//! zone, as the mail list shows them.
//!
//! Everything has to match (AND).  A value ends at the next space, unless
//! it is in double quotes.  Nothing is an error: what makes no sense as an
//! operator is searched for as text.

use std::iter::Peekable;
use std::str::Chars;

use chrono::{DateTime, Local, NaiveDate, TimeZone, Utc};

/// The part of a mail a text has to be in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchField {
    Anywhere,
    From,
    To,
    Cc,
    Subject,
    Body,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchText {
    pub field: SearchField,
    pub text: String,
    /// The user put it in quotes, so longer words must not match.
    pub exact: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MailQuery {
    pub texts: Vec<SearchText>,
    /// `Some(true)` for unread mail, `Some(false)` for read mail.
    pub unread: Option<bool>,
    pub flagged: bool,
    pub has_attachment: bool,
    /// The first day that counts.
    pub since: Option<NaiveDate>,
    /// The first day that no longer counts.
    pub before: Option<NaiveDate>,
    /// From `in:`.  It beats the folder chosen in the UI.
    pub folder: Option<String>,
    /// From `in:anywhere`.
    pub any_folder: bool,
}

impl MailQuery {
    /// Takes linear time.
    pub fn parse(input: &str) -> Self {
        let mut query = Self::default();
        let mut chars = input.chars().peekable();
        while let Some(&c) = chars.peek() {
            if c.is_whitespace() {
                chars.next();
            } else if c == '"' {
                chars.next();
                let phrase = read_quoted(&mut chars);
                query.add_text(SearchField::Anywhere, phrase, true);
            } else {
                let word = read_word(&mut chars);
                match split_operator(&word) {
                    Some((op, value)) => {
                        let value = match value.strip_prefix('"') {
                            Some(start) => finish_quoted(start, &mut chars),
                            None => value.to_string(),
                        };
                        query.apply(op, value);
                    }
                    None => query.add_text(SearchField::Anywhere, word, false),
                }
            }
        }
        query
    }

    /// Whether it says nothing about the mail itself.  The folder doesn't
    /// count: `in:Sent` alone would find the whole folder.
    pub fn is_empty(&self) -> bool {
        let Self {
            texts,
            unread,
            flagged,
            has_attachment,
            since,
            before,
            folder: _,
            any_folder: _,
        } = self;
        texts.is_empty()
            && unread.is_none()
            && !flagged
            && !has_attachment
            && since.is_none()
            && before.is_none()
    }

    fn add_text(&mut self, field: SearchField, text: String, exact: bool) {
        if !text.trim().is_empty() {
            self.texts.push(SearchText { field, text, exact });
        }
    }

    fn apply(&mut self, op: &str, value: String) {
        let lower = value.to_ascii_lowercase();
        let field = match op.to_ascii_lowercase().as_str() {
            "from" => SearchField::From,
            "to" => SearchField::To,
            "cc" => SearchField::Cc,
            "subject" | "title" => SearchField::Subject,
            "body" => SearchField::Body,
            "has" | "hasattachment" | "hasattachments" => {
                self.has_attachment |= matches!(
                    lower.as_str(),
                    "attachment" | "attachments" | "yes" | "true" | "1"
                );
                return;
            }
            "is" | "state" => {
                match lower.as_str() {
                    "unread" | "new" => self.unread = Some(true),
                    "read" | "seen" => self.unread = Some(false),
                    "flagged" | "starred" | "important" => self.flagged = true,
                    _ => {}
                }
                return;
            }
            "in" | "folder" => {
                if matches!(lower.as_str(), "anywhere" | "all" | "any") {
                    self.any_folder = true;
                } else if !value.is_empty() {
                    self.folder = Some(value);
                }
                return;
            }
            date_op @ ("after" | "since" | "before" | "on") => {
                if let Some(period) = DatePeriod::parse(&value) {
                    match date_op {
                        "before" => self.end_before(period.start),
                        "on" => {
                            self.start_at(period.start);
                            self.end_before(period.next_start);
                        }
                        _ => self.start_at(period.start),
                    }
                    return;
                }
                return self.add_text(SearchField::Anywhere, format!("{op}:{value}"), false);
            }
            _ => return self.add_text(SearchField::Anywhere, format!("{op}:{value}"), false),
        };
        self.add_text(field, value, false);
    }

    /// Several dates only ever narrow the range.
    fn start_at(&mut self, day: NaiveDate) {
        self.since = Some(self.since.map_or(day, |known| known.max(day)));
    }

    fn end_before(&mut self, day: NaiveDate) {
        self.before = Some(self.before.map_or(day, |known| known.min(day)));
    }
}

fn read_word(chars: &mut Peekable<Chars<'_>>) -> String {
    let mut word = String::new();
    while let Some(c) = chars.next_if(|c| !c.is_whitespace()) {
        word.push(c);
    }
    word
}

/// The rest of a quoted text, whose opening quote was already read.
fn read_quoted(chars: &mut Peekable<Chars<'_>>) -> String {
    chars.by_ref().take_while(|&c| c != '"').collect()
}

/// A quoted value of which [`read_word`] already took `start`.
fn finish_quoted(start: &str, chars: &mut Peekable<Chars<'_>>) -> String {
    match start.strip_suffix('"') {
        Some(whole) => whole.to_string(),
        None => format!("{start}{}", read_quoted(chars)),
    }
}

/// Split `op:value`.  Only letters can be an operator.
fn split_operator(word: &str) -> Option<(&str, &str)> {
    let (op, value) = word.split_once(':')?;
    let is_operator = !op.is_empty() && op.chars().all(|c| c.is_ascii_alphabetic());
    (is_operator && !value.is_empty()).then_some((op, value))
}

/// When a day starts in the user's time zone.
///
/// If a clock change skips or repeats midnight, this takes the earliest
/// time that exists.  An hour off beats ignoring the date.
pub fn start_of_day(day: NaiveDate) -> DateTime<Utc> {
    let midnight = day.and_time(chrono::NaiveTime::MIN);
    match Local.from_local_datetime(&midnight).earliest() {
        Some(start) => start.with_timezone(&Utc),
        None => midnight.and_utc(),
    }
}

/// The day, month or year that a date in a query names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DatePeriod {
    start: NaiveDate,
    /// The first day after it.
    next_start: NaiveDate,
}

impl DatePeriod {
    fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        let day = |y: &str, m: &str, d: &str| {
            let start = NaiveDate::from_ymd_opt(y.parse().ok()?, m.parse().ok()?, d.parse().ok()?)?;
            let next_start = start.succ_opt()?;
            Some(Self { start, next_start })
        };
        if s.contains('.') {
            let parts: Vec<&str> = s.split('.').collect();
            let [d, m, y] = parts[..] else { return None };
            return day(y, m, d);
        }
        let parts: Vec<&str> = s.split(['-', '/']).collect();
        match parts[..] {
            [y] => {
                // `before:5` is a typo rather than the year 5.
                let year: i32 = y.parse().ok().filter(|y| (1000..=9999).contains(y))?;
                Some(Self {
                    start: NaiveDate::from_ymd_opt(year, 1, 1)?,
                    next_start: NaiveDate::from_ymd_opt(year + 1, 1, 1)?,
                })
            }
            [y, m] => {
                let start = NaiveDate::from_ymd_opt(y.parse().ok()?, m.parse().ok()?, 1)?;
                let next_start = start.checked_add_months(chrono::Months::new(1))?;
                Some(Self { start, next_start })
            }
            [y, m, d] => day(y, m, d),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    /// Field, text and whether it is exact.
    fn texts(input: &str) -> Vec<(SearchField, String, bool)> {
        let query = MailQuery::parse(input);
        let texts = query.texts.into_iter();
        texts.map(|t| (t.field, t.text, t.exact)).collect()
    }

    #[test]
    fn words_phrases_and_fields() {
        use SearchField::*;
        assert_eq!(
            texts("\"quarterly report\" urgent From:alice subject:\"weekly update\" x"),
            [
                (Anywhere, "quarterly report".into(), true),
                (Anywhere, "urgent".into(), false),
                (From, "alice".into(), false),
                (Subject, "weekly update".into(), false),
                (Anywhere, "x".into(), false),
            ]
        );
        assert_eq!(
            texts("to:\"bob\" cc:c"),
            [(To, "bob".into(), false), (Cc, "c".into(), false)]
        );
    }

    #[test]
    fn unfinished_and_unknown_input_is_never_lost_or_an_error() {
        use SearchField::*;
        let word = |s: &str| vec![(Anywhere, s.to_string(), false)];
        assert_eq!(
            texts("https://example.com/foo"),
            word("https://example.com/foo")
        );
        assert_eq!(texts("before:lunch"), word("before:lunch"));
        assert_eq!(texts("subject:"), word("subject:"));
        assert_eq!(
            texts("subject:\"wee kly"),
            [(Subject, "wee kly".into(), false)]
        );
        assert_eq!(texts("from:\" a\""), [(From, " a".into(), false)]);
        assert!(MailQuery::parse(" \"\" from:\"\" has:x is:y \"").is_empty());
    }

    #[test]
    fn states() {
        let query = MailQuery::parse("is:unread is:flagged has:attachment");
        assert!(query.texts.is_empty() && !query.is_empty());
        assert_eq!(query.unread, Some(true));
        assert!(query.flagged && query.has_attachment);
        assert_eq!(MailQuery::parse("is:read").unread, Some(false));
    }

    #[test]
    fn dates_name_a_day_a_month_or_a_year() {
        let period = |s| DatePeriod::parse(s).map(|p| (p.start, p.next_start));
        let day = Some((date(2026, 1, 31), date(2026, 2, 1)));
        for s in ["2026-01-31", "2026/01/31", "31.01.2026"] {
            assert_eq!(period(s), day, "{s}");
        }
        assert_eq!(
            period("2026-12"),
            Some((date(2026, 12, 1), date(2027, 1, 1)))
        );
        assert_eq!(period("2026"), Some((date(2026, 1, 1), date(2027, 1, 1))));
        for s in ["tomorrow", "2026-13-01", "5", "1.2", "1.2.2026.3"] {
            assert_eq!(period(s), None, "{s}");
        }
    }

    #[test]
    fn date_operators_narrow_the_range() {
        let range = |s| {
            let query = MailQuery::parse(s);
            assert!(query.texts.is_empty());
            (query.since, query.before)
        };
        assert_eq!(
            range("after:2026-01-01 before:2026-02-01 since:2025"),
            (Some(date(2026, 1, 1)), Some(date(2026, 2, 1)))
        );
        assert_eq!(
            range("on:2026-03 before:2026-03-10"),
            (Some(date(2026, 3, 1)), Some(date(2026, 3, 10)))
        );
    }

    #[test]
    fn folders() {
        let query = MailQuery::parse("folder:\"Project X\" budget");
        assert_eq!(query.folder.as_deref(), Some("Project X"));
        assert_eq!(query.texts.len(), 1);
        let query = MailQuery::parse("in:anywhere");
        assert!(query.any_folder && query.folder.is_none() && query.is_empty());
    }
}
