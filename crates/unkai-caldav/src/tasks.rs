//! CalDAV VTODO support (#92).
//!
//! Nextcloud Tasks stores tasks as VTODO components inside the same
//! CalDAV collections the Calendar app uses for VEVENTs — collections
//! whose `supported-calendar-component-set` advertises VTODO.  This
//! module is the VTODO equivalent of [`discovery`], [`sync`], and
//! [`write`]: discovery filters by component support, the parser /
//! builder round-trip VTODO bodies, sync drives incremental pulls
//! via the same `sync-collection` REPORT pattern, and the write
//! helpers handle PUT (create / update) and DELETE with `If-Match`.
//!
//! The protocol shape is identical to the VEVENT path — the only
//! differences are:
//!
//! - PROPFIND on the calendar home asks for
//!   `<C:supported-calendar-component-set/>` and keeps only
//!   collections that include `VTODO`.
//! - `parse_vtodo_ics` walks `IcalCalendar::todos` instead of
//!   `.events` and maps to the `Task` model.
//! - `build_vtodo_ics` emits a VTODO body — RFC 5545 §3.6.2 — with
//!   the fields the editor surfaces (summary, description, due,
//!   priority, status, completed, url, categories).
//!
//! Out of scope for v1 (left as follow-ups):
//!
//! - Recurrence on tasks (`RRULE` / `RDATE`).
//! - Subtasks (`RELATED-TO=PARENT`).
//! - VALARM blocks on tasks (the Calendar reminder pipeline already
//!   handles them generically; future work will wire VTODO VALARMs
//!   into the same scheduler).

use chrono::{DateTime, NaiveDate, NaiveDateTime, TimeZone, Utc};
use chrono_tz::Tz;
use ical::parser::ical::IcalParser;
use serde::{Deserialize, Serialize};

use unkai_core::UnkaiError;
use unkai_core::models::{Task, TaskList, TrustedCert};

use unkai_dav::DavService;
use unkai_dav::collection::{Collection, list_collections};
use unkai_dav::sync::{Resource, SyncDelta, sync_collection};
use unkai_dav::write::{self, Reply, TASK, WriteOutcome};

// ── Discovery ──────────────────────────────────────────────────────

/// Discover every CalDAV collection on the server that accepts VTODO.
///
/// `home_url` is the calendar home, the same one
/// `discovery::list_calendars` takes. The Calendar and the Tasks app use
/// the same kind of collection, so the component set decides: it must
/// include `VTODO`.
pub async fn list_task_lists(
    nc_id: &str,
    home_url: &str,
    username: &str,
    app_password: &str,
    trusted_certs: &[TrustedCert],
) -> Result<Vec<TaskList>, UnkaiError> {
    let service = DavService::CalDav;
    let found = list_collections(service, home_url, username, app_password, trusted_certs).await?;
    Ok(found
        .into_iter()
        .filter_map(|c| to_task_list(c, nc_id))
        .collect())
}

/// `None` for a collection that refuses tasks, like the calendars
/// Nextcloud creates.
fn to_task_list(found: Collection, nc_id: &str) -> Option<TaskList> {
    found.accepts("VTODO").then(|| TaskList {
        id: format!("{nc_id}::{}", found.url),
        nextcloud_account_id: nc_id.to_string(),
        path: found.url,
        name: found.name,
        display_name: found.display_name.unwrap_or_default(),
        color: found.color,
        read_only: !found.can_write,
        // Local-only flags — discovery never writes them, the
        // cache overlays the user's persisted values when reading
        // back.
        hidden: false,
        muted: false,
    })
}

// ── Sync ───────────────────────────────────────────────────────────

/// One calendar object resource carrying VTODOs.  Same wire shape as
/// `RawEvent` — the multistatus XML response is identical apart from
/// the iCalendar body's component kind.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawTask {
    pub href: String,
    pub etag: String,
    pub tasks: Vec<Task>,
    pub ics_raw: String,
}

pub type TaskSyncDelta = SyncDelta<RawTask>;

/// Sync one task list via RFC 6578 sync-collection + calendar-multiget.
///
/// Mirrors [`crate::sync::sync_calendar`] but produces `RawTask`s with
/// VTODO parsing.  Pass `prev_sync_token = None` for the initial pull;
/// the returned `new_sync_token` should be persisted so subsequent
/// calls are incremental.
pub async fn sync_tasks(
    task_list_id: &str,
    task_list_url: &str,
    username: &str,
    app_password: &str,
    prev_sync_token: Option<&str>,
    trusted_certs: &[TrustedCert],
) -> Result<TaskSyncDelta, UnkaiError> {
    let changes = sync_collection(
        DavService::CalDav,
        task_list_url,
        username,
        app_password,
        prev_sync_token,
        trusted_certs,
    )
    .await?;
    Ok(changes.filter_map(|resource| to_task(resource, task_list_id)))
}

/// `None` for objects that don't parse, and for those with events only:
/// a collection can hold both, and events belong to the calendar sync.
fn to_task(resource: Resource, task_list_id: &str) -> Option<RawTask> {
    let tasks = match parse_vtodo_ics(&resource.data, task_list_id, &resource.href, &resource.etag)
    {
        Ok(tasks) if tasks.is_empty() => return None,
        Ok(tasks) => tasks,
        Err(e) => {
            tracing::warn!(
                "Skipping unparseable VTODO object at {}: {e}",
                resource.href
            );
            return None;
        }
    };
    Some(RawTask {
        href: resource.href,
        etag: resource.etag,
        tasks,
        ics_raw: resource.data,
    })
}

// ── Parser ─────────────────────────────────────────────────────────

/// Parse one iCalendar body into zero or more `Task`s.
///
/// A single calendar object resource sometimes bundles a VEVENT and a
/// VTODO together (e.g. an exported file).  We pull out only the
/// VTODOs and let the calendar sync path handle the VEVENTs separately.
pub fn parse_vtodo_ics(
    raw: &str,
    task_list_id: &str,
    href: &str,
    etag: &str,
) -> Result<Vec<Task>, UnkaiError> {
    let reader = std::io::BufReader::new(raw.as_bytes());
    let parser = IcalParser::new(reader);
    let mut out = Vec::new();

    for cal_result in parser {
        let cal = cal_result.map_err(|e| UnkaiError::Protocol(format!("iCalendar parse: {e}")))?;
        for todo in &cal.todos {
            match task_from_properties(&todo.properties, task_list_id, href, etag, raw) {
                Ok(Some(t)) => out.push(t),
                Ok(None) => {
                    tracing::warn!("Skipped VTODO: missing UID");
                }
                Err(e) => {
                    tracing::warn!("Skipped VTODO: {e}");
                }
            }
        }
    }

    Ok(out)
}

fn task_from_properties(
    props: &[ical::property::Property],
    task_list_id: &str,
    href: &str,
    etag: &str,
    ics_raw: &str,
) -> Result<Option<Task>, String> {
    let mut uid: Option<String> = None;
    let mut summary: Option<String> = None;
    let mut description: Option<String> = None;
    let mut status: Option<String> = None;
    let mut priority: u8 = 0;
    let mut due: Option<DateTime<Utc>> = None;
    let mut completed: Option<DateTime<Utc>> = None;
    let mut created: Option<DateTime<Utc>> = None;
    let mut last_modified: Option<DateTime<Utc>> = None;
    let mut url: Option<String> = None;
    let mut categories: Vec<String> = Vec::new();

    for prop in props {
        let name = prop.name.to_ascii_uppercase();
        let Some(value) = prop.value.as_deref() else {
            continue;
        };
        match name.as_str() {
            "UID" => uid = Some(value.to_string()),
            "SUMMARY" => summary = Some(unescape_text(value)),
            "DESCRIPTION" => description = Some(unescape_text(value)),
            "STATUS" => status = Some(value.to_ascii_uppercase()),
            "PRIORITY" => {
                priority = value.parse::<u8>().unwrap_or(0);
            }
            "DUE" => due = parse_datetime_property(prop, value).ok(),
            "COMPLETED" => completed = parse_datetime_property(prop, value).ok(),
            "CREATED" => created = parse_datetime_property(prop, value).ok(),
            "LAST-MODIFIED" => last_modified = parse_datetime_property(prop, value).ok(),
            "URL" => url = Some(value.to_string()),
            "CATEGORIES" => {
                for cat in value.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    categories.push(unescape_text(cat));
                }
            }
            _ => {}
        }
    }

    let Some(uid) = uid else { return Ok(None) };
    let status = status.unwrap_or_else(|| "NEEDS-ACTION".to_string());

    Ok(Some(Task {
        uid,
        task_list_id: task_list_id.to_string(),
        href: href.to_string(),
        etag: etag.to_string(),
        summary: summary.unwrap_or_default(),
        description,
        status,
        priority,
        due,
        completed,
        created,
        last_modified,
        url,
        categories,
        ics_raw: ics_raw.to_string(),
    }))
}

/// Parse a DUE / COMPLETED / CREATED / LAST-MODIFIED property value.
/// Supports the same three forms VEVENT DTSTART uses: UTC (`…Z`), TZID-
/// qualified local time, and floating (no TZID, no Z — treated as UTC).
/// All-day dues (`VALUE=DATE`) land as midnight UTC of that day.
fn parse_datetime_property(
    prop: &ical::property::Property,
    value: &str,
) -> Result<DateTime<Utc>, String> {
    let is_date_only = property_param(prop, "VALUE")
        .map(|v| v.eq_ignore_ascii_case("DATE"))
        .unwrap_or(false)
        || value.len() == 8;

    if is_date_only {
        let d = NaiveDate::parse_from_str(value, "%Y%m%d")
            .map_err(|e| format!("DATE value {value:?}: {e}"))?;
        return Ok(Utc.from_utc_datetime(
            &d.and_hms_opt(0, 0, 0)
                .ok_or("0:00:00 should always be valid")?,
        ));
    }

    if let Some(stripped) = value.strip_suffix('Z') {
        let dt = NaiveDateTime::parse_from_str(stripped, "%Y%m%dT%H%M%S")
            .map_err(|e| format!("UTC DATE-TIME {value:?}: {e}"))?;
        return Ok(Utc.from_utc_datetime(&dt));
    }

    let naive = NaiveDateTime::parse_from_str(value, "%Y%m%dT%H%M%S")
        .map_err(|e| format!("DATE-TIME {value:?}: {e}"))?;

    if let Some(tz_name) = property_param(prop, "TZID") {
        if let Ok(tz) = tz_name.parse::<Tz>() {
            match tz.from_local_datetime(&naive) {
                chrono::LocalResult::Single(dt) => return Ok(dt.with_timezone(&Utc)),
                chrono::LocalResult::Ambiguous(e, _) => return Ok(e.with_timezone(&Utc)),
                chrono::LocalResult::None => {
                    tracing::warn!(
                        "VTODO DATE-TIME {value:?} falls in DST gap for {tz_name} — treating as UTC"
                    );
                }
            }
        } else {
            tracing::warn!("VTODO unknown TZID {tz_name:?} — treating {value:?} as UTC");
        }
    }

    Ok(Utc.from_utc_datetime(&naive))
}

fn property_param<'a>(prop: &'a ical::property::Property, name: &str) -> Option<&'a str> {
    prop.params
        .as_ref()?
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .and_then(|(_, vs)| vs.first())
        .map(|s| s.as_str())
}

fn unescape_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') | Some('N') => out.push('\n'),
                Some(',') => out.push(','),
                Some(';') => out.push(';'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

// ── Builder ────────────────────────────────────────────────────────

/// What a VTODO can say that `Task` has no field for.
#[derive(Debug, Clone, Default)]
pub struct VtodoOptions<'a> {
    /// See [`build_vtodo_ics`].
    pub due_tz_iana: Option<&'a str>,
    /// The due date is a day, without a time.  `Task::due` is midnight
    /// UTC of that day, as `parse_vtodo_ics` returns it.
    pub due_is_day: bool,
    /// The day work begins.  Only together with `due_is_day`, because
    /// both must have the same form.
    pub start: Option<NaiveDate>,
    /// 1..=100.
    pub percent_complete: Option<u8>,
    /// Hide the details from others who can see the list.
    pub private: bool,
}

/// Render a `Task` as a complete iCalendar VTODO body suitable
/// for PUT to a CalDAV server.
///
/// `due_tz_iana` opts the DUE property into TZID-anchored local
/// time rather than UTC.  When `Some(zone)` and `zone` parses as
/// a valid IANA timezone, DUE is rendered as
/// `DUE;TZID=<zone>:YYYYMMDDTHHMMSS` (the local wall-clock time
/// for the user's zone).  This is what most third-party CalDAV
/// clients — notably the iOS Reminders / Apple Calendar pair —
/// want to display reminders as "5pm in your zone" rather than
/// "the UTC instant that happens to map to 5pm right now".
/// When `None` (or an unrecognised zone), DUE falls back to the
/// `DUE:YYYYMMDDTHHMMSSZ` UTC form, which is still RFC 5545 §3.8.2.3
/// valid but can render as a literal GMT time on some readers.
///
/// `DTSTAMP`, `CREATED`, `LAST-MODIFIED`, and `COMPLETED` all
/// stay UTC per RFC 5545 §3.8.7 — they record actual instants,
/// not wall-clock-in-some-zone, so TZID-anchoring would be
/// wrong.
pub fn build_vtodo_ics(task: &Task, due_tz_iana: Option<&str>) -> String {
    build_vtodo_ics_with(
        task,
        &VtodoOptions {
            due_tz_iana,
            ..Default::default()
        },
    )
}

/// [`build_vtodo_ics`] with everything a VTODO can say.
pub fn build_vtodo_ics_with(task: &Task, options: &VtodoOptions<'_>) -> String {
    let mut lines: Vec<String> = Vec::new();
    lines.push("BEGIN:VCALENDAR".into());
    lines.push("VERSION:2.0".into());
    lines.push(format!(
        "PRODID:-//Unkai Mail//CalDAV {}//EN",
        env!("CARGO_PKG_VERSION")
    ));
    lines.push("BEGIN:VTODO".into());
    lines.push(format!("UID:{}", task.uid));
    lines.push(format!("DTSTAMP:{}", format_utc_dt(&Utc::now())));
    if let Some(c) = task.created {
        lines.push(format!("CREATED:{}", format_utc_dt(&c)));
    } else {
        lines.push(format!("CREATED:{}", format_utc_dt(&Utc::now())));
    }
    lines.push(format!(
        "LAST-MODIFIED:{}",
        format_utc_dt(&task.last_modified.unwrap_or_else(Utc::now))
    ));
    if !task.summary.is_empty() {
        lines.push(format!("SUMMARY:{}", escape_text(&task.summary)));
    }
    if let Some(desc) = &task.description
        && !desc.is_empty()
    {
        lines.push(format!("DESCRIPTION:{}", escape_text(desc)));
    }
    if !task.status.is_empty() {
        lines.push(format!("STATUS:{}", task.status));
    }
    if task.priority > 0 {
        lines.push(format!("PRIORITY:{}", task.priority));
    }
    if let Some(percent) = options.percent_complete {
        lines.push(format!("PERCENT-COMPLETE:{percent}"));
    }
    if options.private {
        lines.push("CLASS:PRIVATE".into());
    }
    if options.due_is_day {
        if let Some(start) = options.start {
            lines.push(format!("DTSTART;VALUE=DATE:{}", start.format("%Y%m%d")));
        }
        if let Some(due) = task.due {
            lines.push(format!("DUE;VALUE=DATE:{}", due.format("%Y%m%d")));
        }
    } else if let Some(due) = task.due {
        let resolved_tz: Option<Tz> = options
            .due_tz_iana
            .filter(|s| !s.is_empty())
            .and_then(|name| name.parse::<Tz>().ok());
        if let Some(tz) = resolved_tz {
            let local = due.with_timezone(&tz);
            // `TZID=<iana name>` parameter + local wall-clock
            // time (no `Z` suffix).  Compliant clients look up
            // their own tzdata for `<iana name>` and display the
            // value as wall-clock-in-that-zone rather than as a
            // UTC instant.
            lines.push(format!(
                "DUE;TZID={}:{}",
                tz.name(),
                local.format("%Y%m%dT%H%M%S")
            ));
        } else {
            lines.push(format!("DUE:{}", format_utc_dt(&due)));
        }
    }
    if let Some(c) = task.completed {
        lines.push(format!("COMPLETED:{}", format_utc_dt(&c)));
    }
    if let Some(url) = &task.url
        && !url.is_empty()
    {
        lines.push(format!("URL:{url}"));
    }
    if !task.categories.is_empty() {
        let joined = task
            .categories
            .iter()
            .map(|c| escape_text(c))
            .collect::<Vec<_>>()
            .join(",");
        lines.push(format!("CATEGORIES:{joined}"));
    }
    lines.push("END:VTODO".into());
    lines.push("END:VCALENDAR".into());

    let folded: Vec<String> = lines.iter().map(|l| crate::ical::fold_line(l)).collect();
    folded.join("\r\n") + "\r\n"
}

fn format_utc_dt(dt: &DateTime<Utc>) -> String {
    dt.format("%Y%m%dT%H%M%SZ").to_string()
}

fn escape_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            ',' => out.push_str("\\,"),
            ';' => out.push_str("\\;"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            _ => out.push(c),
        }
    }
    out
}

// ── Write helpers ──────────────────────────────────────────────────

/// Create a new task in `task_list_url`. `AlreadyExists` if the list has
/// one with this UID.
pub async fn create_task(
    task_list_url: &str,
    username: &str,
    app_password: &str,
    uid: &str,
    ics: &str,
    trusted_certs: &[TrustedCert],
) -> Result<WriteOutcome, UnkaiError> {
    let (user, password) = (username, app_password);
    write::create(TASK, task_list_url, user, password, uid, ics, trusted_certs).await
}

/// Update an existing task at `href`, gated on `if_match_etag`.
pub async fn update_task(
    href: &str,
    username: &str,
    app_password: &str,
    if_match_etag: &str,
    ics: &str,
    trusted_certs: &[TrustedCert],
) -> Result<WriteOutcome, UnkaiError> {
    let (user, password, etag) = (username, app_password, if_match_etag);
    write::update(TASK, href, user, password, etag, ics, trusted_certs).await
}

/// Delete a task at `href`, gated on `if_match_etag`.
pub async fn delete_task(
    href: &str,
    username: &str,
    app_password: &str,
    if_match_etag: &str,
    trusted_certs: &[TrustedCert],
) -> Result<(), UnkaiError> {
    let (user, password, etag) = (username, app_password, if_match_etag);
    write::delete(
        TASK,
        href,
        user,
        password,
        etag,
        Reply::Default,
        trusted_certs,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use unkai_dav::collection::parse_collections;

    const SIMPLE_VTODO: &str = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
PRODID:-//test//test//EN\r\n\
BEGIN:VTODO\r\n\
UID:task-1@example.com\r\n\
SUMMARY:Pick up groceries\r\n\
DESCRIPTION:Milk\\, eggs\\, bread\r\n\
STATUS:NEEDS-ACTION\r\n\
PRIORITY:5\r\n\
DUE:20260420T170000Z\r\n\
CREATED:20260418T120000Z\r\n\
LAST-MODIFIED:20260418T120000Z\r\n\
END:VTODO\r\n\
END:VCALENDAR\r\n";

    #[test]
    fn parses_simple_vtodo() {
        let tasks = parse_vtodo_ics(SIMPLE_VTODO, "tl-1", "https://x/t.ics", "etag1").unwrap();
        assert_eq!(tasks.len(), 1);
        let t = &tasks[0];
        assert_eq!(t.uid, "task-1@example.com");
        assert_eq!(t.summary, "Pick up groceries");
        assert_eq!(t.description.as_deref(), Some("Milk, eggs, bread"));
        assert_eq!(t.status, "NEEDS-ACTION");
        assert_eq!(t.priority, 5);
        assert_eq!(
            t.due.map(|d| d.to_rfc3339()).as_deref(),
            Some("2026-04-20T17:00:00+00:00")
        );
        assert!(!t.is_completed());
    }

    #[test]
    fn parses_completed_vtodo() {
        let ics = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
BEGIN:VTODO\r\n\
UID:done@example.com\r\n\
SUMMARY:Done\r\n\
STATUS:COMPLETED\r\n\
COMPLETED:20260419T093000Z\r\n\
END:VTODO\r\n\
END:VCALENDAR\r\n";
        let tasks = parse_vtodo_ics(ics, "tl-1", "https://x/d.ics", "etag2").unwrap();
        assert_eq!(tasks.len(), 1);
        let t = &tasks[0];
        assert!(t.is_completed());
        assert_eq!(
            t.completed.map(|d| d.to_rfc3339()).as_deref(),
            Some("2026-04-19T09:30:00+00:00")
        );
    }

    #[test]
    fn vevent_only_body_yields_no_tasks() {
        let ics = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
BEGIN:VEVENT\r\n\
UID:evt-1@example.com\r\n\
SUMMARY:Meeting\r\n\
DTSTART:20260420T090000Z\r\n\
DTEND:20260420T093000Z\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";
        let tasks = parse_vtodo_ics(ics, "tl-1", "https://x/e.ics", "etag3").unwrap();
        assert_eq!(tasks.len(), 0);
    }

    #[test]
    fn build_roundtrips_essentials() {
        let due = Utc.with_ymd_and_hms(2026, 5, 1, 12, 0, 0).unwrap();
        let task = Task {
            uid: "round@example.com".into(),
            task_list_id: "tl-1".into(),
            href: "https://x/r.ics".into(),
            etag: "etag-r".into(),
            summary: "Round-trip".into(),
            description: Some("A note with, commas; and a\nnewline".into()),
            status: "NEEDS-ACTION".into(),
            priority: 3,
            due: Some(due),
            completed: None,
            created: Some(Utc.with_ymd_and_hms(2026, 4, 1, 0, 0, 0).unwrap()),
            last_modified: Some(Utc.with_ymd_and_hms(2026, 4, 1, 0, 0, 0).unwrap()),
            url: Some("mail://acc/INBOX/42".into()),
            categories: vec!["Work".into(), "Mail".into()],
            ics_raw: String::new(),
        };
        // No TZID — UTC-Z fallback for the no-zone caller.
        let body = build_vtodo_ics(&task, None);
        assert!(body.contains("BEGIN:VTODO"));
        assert!(body.contains("UID:round@example.com"));
        assert!(body.contains("SUMMARY:Round-trip"));
        assert!(body.contains("PRIORITY:3"));
        assert!(body.contains("DUE:20260501T120000Z"));
        assert!(body.contains("STATUS:NEEDS-ACTION"));
        assert!(body.contains("URL:mail://acc/INBOX/42"));
        assert!(body.contains("CATEGORIES:Work,Mail"));
        // Round-trip back through the parser.
        let parsed = parse_vtodo_ics(&body, "tl-1", "https://x/r.ics", "etag-r").unwrap();
        assert_eq!(parsed.len(), 1);
        let t = &parsed[0];
        assert_eq!(t.summary, "Round-trip");
        assert_eq!(
            t.description.as_deref(),
            Some("A note with, commas; and a\nnewline")
        );
        assert_eq!(t.priority, 3);
        assert_eq!(t.url.as_deref(), Some("mail://acc/INBOX/42"));
        assert_eq!(t.categories, vec!["Work".to_string(), "Mail".to_string()]);
    }

    #[test]
    fn build_emits_tzid_when_zone_provided() {
        // DUE = 2026-05-01 12:00 UTC = 2026-05-01 14:00 Berlin (CEST).
        // With TZID=Europe/Berlin we expect the local 14:00 wall-clock
        // anchored to that zone, not the UTC Z form — the iOS
        // Reminders / Apple Calendar pair displays this correctly as
        // 2pm local rather than as a literal GMT instant.
        let due = Utc.with_ymd_and_hms(2026, 5, 1, 12, 0, 0).unwrap();
        let task = Task {
            uid: "tz@example.com".into(),
            task_list_id: "tl-1".into(),
            href: String::new(),
            etag: String::new(),
            summary: "TZ test".into(),
            description: None,
            status: "NEEDS-ACTION".into(),
            priority: 0,
            due: Some(due),
            completed: None,
            created: None,
            last_modified: None,
            url: None,
            categories: Vec::new(),
            ics_raw: String::new(),
        };
        let body = build_vtodo_ics(&task, Some("Europe/Berlin"));
        assert!(
            body.contains("DUE;TZID=Europe/Berlin:20260501T140000"),
            "expected TZID-anchored DUE line, got:\n{body}"
        );
        assert!(!body.contains("DUE:20260501T120000Z"));
        // Round-trip should resolve back to the same UTC instant.
        let parsed = parse_vtodo_ics(&body, "tl-1", "https://x/tz.ics", "etag-tz").unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].due, Some(due));
    }

    #[test]
    fn build_falls_back_to_utc_for_unknown_zone() {
        // `Mars/Olympus` doesn't parse — we fall back to UTC-Z
        // rather than emit a malformed TZID.
        let due = Utc.with_ymd_and_hms(2026, 5, 1, 12, 0, 0).unwrap();
        let task = Task {
            uid: "bad-tz@example.com".into(),
            task_list_id: "tl-1".into(),
            href: String::new(),
            etag: String::new(),
            summary: "Bad TZ".into(),
            description: None,
            status: "NEEDS-ACTION".into(),
            priority: 0,
            due: Some(due),
            completed: None,
            created: None,
            last_modified: None,
            url: None,
            categories: Vec::new(),
            ics_raw: String::new(),
        };
        let body = build_vtodo_ics(&task, Some("Mars/Olympus"));
        assert!(body.contains("DUE:20260501T120000Z"));
        assert!(!body.contains("TZID="));
    }

    #[test]
    fn only_collections_that_take_tasks_are_lists() {
        let collection = |name: &str, props: &str| {
            format!(
                r#"<d:response><d:href>/cal/{name}/</d:href><d:propstat><d:prop>
                <d:resourcetype><d:collection/><c:calendar/></d:resourcetype>{props}
                </d:prop></d:propstat></d:response>"#
            )
        };
        let accepts = |kind: &str| {
            format!(
                r#"<c:supported-calendar-component-set><c:comp name="{kind}"/></c:supported-calendar-component-set>"#
            )
        };
        let may = |what: &str| {
            format!(
                "<d:current-user-privilege-set><d:privilege><d:{what}/></d:privilege></d:current-user-privilege-set>"
            )
        };
        let xml = format!(
            r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">{}{}{}{}</d:multistatus>"#,
            collection("events", &accepts("VEVENT")),
            collection("tasks", &(accepts("VTODO") + &may("write-content"))),
            collection("shared", &(accepts("VTODO") + &may("write-properties"))),
            collection("unknown", ""),
        );
        let lists: Vec<_> = parse_collections(DavService::CalDav, &xml, "https://x")
            .unwrap()
            .into_iter()
            .filter_map(|c| to_task_list(c, "nc1"))
            .collect();
        assert_eq!(lists[0].id, "nc1::https://x/cal/tasks/");
        let found: Vec<_> = lists
            .iter()
            .map(|l| (l.name.as_str(), l.read_only))
            .collect();
        assert_eq!(
            found,
            [("tasks", false), ("shared", true), ("unknown", false)]
        );
    }
}
