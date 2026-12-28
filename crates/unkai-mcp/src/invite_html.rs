//! The meeting card of `create_meeting_invite` (#441).
//!
//! It looks the same as the one in the app (`ui/src/lib/inviteHtml.ts`),
//! because both are built from the parts in `inviteCard.html` and the
//! texts in `ui/messages`.  Only the date line differs, see
//! [`format_range`].

use std::collections::HashMap;
use std::sync::LazyLock;

use chrono::{DateTime, Datelike, Local, TimeZone, Utc};

const TEMPLATE: &str = include_str!("../../../ui/src/lib/inviteCard.html");

/// The language of a card.  The recipient reads it, so it is chosen per
/// mail (#701).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Language {
    En,
    De,
}

impl Language {
    pub(crate) const ALL: [Language; 2] = [Language::En, Language::De];

    pub(crate) fn code(self) -> &'static str {
        match self {
            Language::En => "en",
            Language::De => "de",
        }
    }

    pub(crate) fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.code() == code)
    }

    /// The message `invite_card_<name>`, the same one the app uses.
    pub(crate) fn text(self, name: &str) -> &'static str {
        static EN: LazyLock<Messages> =
            LazyLock::new(|| messages(include_str!("../../../ui/messages/en.json")));
        static DE: LazyLock<Messages> =
            LazyLock::new(|| messages(include_str!("../../../ui/messages/de.json")));
        let messages = match self {
            Language::En => &EN,
            Language::De => &DE,
        };
        messages.get(name).expect("the card has this text")
    }

    fn date<Tz: TimeZone>(self, d: &DateTime<Tz>) -> String {
        const DAYS: [&str; 7] = [
            "Montag",
            "Dienstag",
            "Mittwoch",
            "Donnerstag",
            "Freitag",
            "Samstag",
            "Sonntag",
        ];
        const MONTHS: [&str; 12] = [
            "Januar",
            "Februar",
            "März",
            "April",
            "Mai",
            "Juni",
            "Juli",
            "August",
            "September",
            "Oktober",
            "November",
            "Dezember",
        ];
        match self {
            Language::En => d.naive_local().format("%A, %B %-d").to_string(),
            Language::De => format!(
                "{}, {}. {}",
                DAYS[d.weekday().num_days_from_monday() as usize],
                d.day(),
                MONTHS[d.month0() as usize]
            ),
        }
    }
}

type Messages = HashMap<String, String>;

/// The texts of the cards, without the prefix of their keys.
fn messages(json: &str) -> Messages {
    let all: HashMap<String, serde_json::Value> =
        serde_json::from_str(json).expect("the messages are valid JSON");
    all.into_iter()
        .filter_map(|(key, value)| {
            let name = key.strip_prefix("invite_card_")?;
            Some((name.to_string(), value.as_str()?.to_string()))
        })
        .collect()
}

/// Text in HTML and in attributes.
fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// Fill in one part of the template.  The values are HTML, so escape text
/// before.  They are not looked at again: a title may contain braces.
fn part(name: &str, values: &[(&str, &str)]) -> String {
    let mut rest = TEMPLATE
        .split("<!-- part: ")
        .skip(1)
        .find_map(|part| part.strip_prefix(name)?.strip_prefix(" -->"))
        .expect("the template has this part")
        .trim();
    let mut out = String::new();
    while let Some((before, after)) = rest.split_once("{{") {
        let (key, after) = after.split_once("}}").expect("braces come in pairs");
        out.push_str(before);
        if let Some((_, value)) = values.iter().find(|(name, _)| *name == key) {
            out.push_str(value);
        }
        rest = after;
    }
    out + rest
}

fn row(emoji: &str, label: &str, value: &str) -> String {
    part(
        "row",
        &[("emoji", emoji), ("label", label), ("value", value)],
    )
}

/// Format a start/end pair as the single human line the "When" row
/// carries: `Tuesday, May 6 · 14:00 – 15:00` (same-day) or
/// `Tuesday, May 6 14:00 – Wednesday, May 7 15:00` (cross-day).
/// Always a 24-hour clock — the app itself knows which variant of the
/// language the user has, Rust doesn't.
pub(crate) fn format_range<Tz: TimeZone>(
    start: &DateTime<Tz>,
    end: &DateTime<Tz>,
    language: Language,
) -> String {
    let date = |d: &DateTime<Tz>| language.date(d);
    let time = |d: &DateTime<Tz>| d.naive_local().format("%H:%M").to_string();
    let same_day =
        start.year() == end.year() && start.month() == end.month() && start.day() == end.day();
    if same_day {
        format!("{} · {} – {}", date(start), time(start), time(end))
    } else {
        format!(
            "{} {} – {} {}",
            date(start),
            time(start),
            date(end),
            time(end)
        )
    }
}

/// Input for [`meeting_invite_html`] — mirrors the TS
/// `MeetingInvite` interface (timestamps arrive as UTC and are
/// rendered in the machine's local timezone, like the webview's
/// `Date` does).
pub(crate) struct MeetingInviteCard {
    pub summary: String,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub location: Option<String>,
    pub description: Option<String>,
    pub talk_url: Option<String>,
    pub language: Language,
}

/// Render the card.
pub(crate) fn meeting_invite_html(card: &MeetingInviteCard) -> String {
    meeting_invite_html_in(card, &Local)
}

/// [`meeting_invite_html`] in a given time zone, for the tests.
fn meeting_invite_html_in<Tz: TimeZone>(card: &MeetingInviteCard, tz: &Tz) -> String {
    fn filled(text: &Option<String>) -> Option<String> {
        let text = text.as_deref()?.trim();
        (!text.is_empty()).then(|| esc(text))
    }
    let text = |name| card.language.text(name);
    let range = format_range(
        &card.start.with_timezone(tz),
        &card.end.with_timezone(tz),
        card.language,
    );
    let talk_url = filled(&card.talk_url);

    let mut rows = vec![row(
        "📅",
        text("when"),
        &part("strong", &[("text", &esc(&range))]),
    )];
    if let Some(location) = filled(&card.location) {
        rows.push(row("📍", text("where"), &location));
    }
    if let Some(url) = &talk_url {
        rows.push(row("💬", text("talk_room"), &part("link", &[("url", url)])));
    }
    if let Some(notes) = filled(&card.description) {
        let notes = notes.replace("\r\n", "\n").replace('\n', "<br />");
        rows.push(row("📝", text("notes"), &notes));
    }
    let button = talk_url.map_or(String::new(), |url| {
        part("button", &[("url", &url), ("text", text("talk_join"))])
    });
    let footer = part(
        "footer",
        &[
            ("text", text("meeting_footer")),
            ("hint", text("accept_hint")),
        ],
    );
    part(
        "card",
        &[
            ("kind", "meeting-invite"),
            ("title", &esc(&card.summary)),
            ("subtitle", text("meeting_subtitle")),
            ("rows", &rows.join("\n")),
            ("button", &button),
            ("footer", &footer),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn escape_covers_the_five_specials() {
        assert_eq!(
            esc(r#"<a & "b" 'c'>"#),
            "&lt;a &amp; &quot;b&quot; &#39;c&#39;&gt;"
        );
    }

    #[test]
    fn format_range_same_day_and_cross_day() {
        let start = Utc.with_ymd_and_hms(2026, 5, 5, 14, 0, 0).unwrap();
        let end = Utc.with_ymd_and_hms(2026, 5, 5, 15, 0, 0).unwrap();
        assert_eq!(
            format_range(&start, &end, Language::En),
            "Tuesday, May 5 · 14:00 – 15:00"
        );
        assert_eq!(
            format_range(&start, &end, Language::De),
            "Dienstag, 5. Mai · 14:00 – 15:00"
        );
        let end = Utc.with_ymd_and_hms(2026, 5, 6, 9, 30, 0).unwrap();
        assert_eq!(
            format_range(&start, &end, Language::En),
            "Tuesday, May 5 14:00 – Wednesday, May 6 09:30"
        );
    }

    #[test]
    fn meeting_card_renders_optional_rows_and_escapes() {
        let card = MeetingInviteCard {
            summary: "Q3 <Planning> & {{rows}}".into(),
            start: Utc.with_ymd_and_hms(2026, 5, 5, 14, 0, 0).unwrap(),
            end: Utc.with_ymd_and_hms(2026, 5, 5, 15, 0, 0).unwrap(),
            location: Some("Room 5 & annex".into()),
            description: Some("Agenda:\n1. Numbers\n2. <Plans>".into()),
            talk_url: Some("https://cloud.example.com/call/xyz".into()),
            language: Language::En,
        };
        let html = meeting_invite_html_in(&card, &Utc);
        assert!(
            html.starts_with("<div data-unkai-block=\"meeting-invite\" style=\"max-width:560px;")
        );
        // Inline styles only, and no images.
        assert!(!html.contains("<style") && !html.contains("<img") && !html.contains("class="));
        assert!(html.contains("Q3 &lt;Planning&gt; &amp; {{rows}}"));
        assert!(html.contains("Tuesday, May 5 · 14:00 – 15:00"));
        assert!(html.contains("Room 5 &amp; annex"));
        assert!(html.contains("Agenda:<br />1. Numbers<br />2. &lt;Plans&gt;"));
        assert!(html.contains("href=\"https://cloud.example.com/call/xyz\""));
        assert!(html.contains("Join Talk meeting →"));
        assert_eq!(html.matches("{{").count(), 1);

        let html = meeting_invite_html_in(
            &MeetingInviteCard {
                language: Language::De,
                ..card
            },
            &Utc,
        );
        assert!(html.contains("Dienstag, 5. Mai · 14:00 – 15:00"));
        assert!(html.contains("An Talk-Besprechung teilnehmen →"));
        for english in ["When", "Where", "Notes", "Talk room", "Join", "Accept"] {
            assert!(!html.contains(english), "{english}");
        }
        assert_eq!(html.matches("{{").count(), 1);
    }

    #[test]
    fn meeting_card_without_talk_url_has_no_cta() {
        let card = MeetingInviteCard {
            summary: "Coffee".into(),
            start: Utc.with_ymd_and_hms(2026, 5, 5, 14, 0, 0).unwrap(),
            end: Utc.with_ymd_and_hms(2026, 5, 5, 15, 0, 0).unwrap(),
            location: None,
            description: None,
            talk_url: None,
            language: Language::En,
        };
        let html = meeting_invite_html_in(&card, &Utc);
        assert!(!html.contains("Join Talk meeting"));
        assert!(!html.contains("📍"));
        assert!(!html.contains("📝"));
        assert!(html.contains("📅"));
    }
}
