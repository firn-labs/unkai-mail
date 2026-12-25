//! iCalendar (`text/calendar`) → flat `CalendarEvent` mapping.
//!
//! `unkai_core::content_line` reads the lines and components. This module
//! walks the VEVENT properties to extract the handful of fields we
//! surface in the UI.
//!
//! # Scope of this module (important)
//!
//! - **One `CalendarEvent` per VEVENT block.** A recurring series
//!   lands as its master event (the first occurrence) plus one row
//!   per `RECURRENCE-ID` override. We capture the raw recurrence
//!   fields (RRULE, RDATE, EXDATE, RECURRENCE-ID) on every event so
//!   `unkai_caldav::expand` can turn a master into concrete
//!   occurrences without re-syncing.
//! - **Timezone handling.** Three cases, all resolved to UTC:
//!   - `…Z` suffix → exact UTC
//!   - `TZID` param → resolved by [`crate::time_zone`], which knows IANA
//!     and Windows names
//!   - no `Z`, no `TZID` (floating time) → treated as UTC
//!
//!   Unknown or mistyped TZIDs fall back to UTC with a warning.
//! - **All-day events** (`VALUE=DATE`) land as `00:00:00Z` … `23:59:59Z`
//!   on the same day, so the UI can treat them uniformly with timed
//!   events.

use chrono::{
    DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, Offset, TimeZone, Timelike, Utc,
};
use chrono_tz::Tz;

use unkai_core::UnkaiError;
use unkai_core::content_line::{
    self, Component, Property, escape, param_value, split_head, split_params, unescape,
};
use unkai_core::models::{CalendarEvent, EventAttendee, EventReminder};

use crate::time_zone;

/// Read the calendars in a text.  An error if there is text but no
/// calendar in it.
pub(crate) fn calendars(raw: &str) -> Result<Vec<Component>, UnkaiError> {
    let mut found = content_line::parse(raw);
    found.retain(|component| component.name == "VCALENDAR");
    if found.is_empty() && !raw.trim().is_empty() {
        return Err(UnkaiError::Protocol("this is no iCalendar data".into()));
    }
    Ok(found)
}

/// Parse one iCalendar body (the content of a `calendar-data` element
/// or a `.ics` file) into zero or more `CalendarEvent`s.
///
/// A single calendar object resource can contain multiple VEVENT
/// components (the master + override instances for a recurring
/// series). We return each VEVENT as its own event — the caller will
/// see duplicates for recurring series; de-duplication by UID + the
/// full RRULE expansion is the follow-up issue's problem.
///
/// Returns `Ok(vec)` even if the body contains no VEVENTs (some
/// calendar objects are just VTODO / VJOURNAL) — the caller decides
/// whether an empty slice is interesting.
pub fn parse_ics(raw: &str) -> Result<Vec<CalendarEvent>, UnkaiError> {
    let mut events: Vec<CalendarEvent> = Vec::new();
    for cal in calendars(raw)? {
        for ev in cal.all("VEVENT") {
            match event_from_ical(ev) {
                Ok(Some(e)) => events.push(e),
                Ok(None) => {
                    // Missing UID or DTSTART — skip rather than fail the
                    // whole sync. Log so we can spot recurring offenders.
                    tracing::warn!("Skipped VEVENT: missing required fields");
                }
                Err(e) => {
                    tracing::warn!("Skipped VEVENT: {e}");
                }
            }
        }
    }

    Ok(events)
}

/// Adapter that walks a parsed VEVENT (properties + nested VALARMs)
/// into a flat `CalendarEvent`.
fn event_from_ical(ev: &Component) -> Result<Option<CalendarEvent>, String> {
    let Some(mut event) = event_from_properties(&ev.properties)? else {
        return Ok(None);
    };
    event.reminders = ev.all("VALARM").filter_map(reminder_from_alarm).collect();
    Ok(Some(event))
}

/// Build a `CalendarEvent` from the properties of a VEVENT. Returns
/// `Ok(None)` if the event is missing UID or DTSTART (can't be
/// meaningfully represented).
fn event_from_properties(props: &[Property]) -> Result<Option<CalendarEvent>, String> {
    let mut uid: Option<String> = None;
    let mut summary: Option<String> = None;
    let mut description: Option<String> = None;
    let mut location: Option<String> = None;
    let mut dtstart: Option<DateTimeValue> = None;
    let mut dtend: Option<DateTimeValue> = None;
    let mut duration: Option<Duration> = None;
    let mut rrule: Option<String> = None;
    let mut rdate: Vec<DateTime<Utc>> = Vec::new();
    let mut exdate: Vec<DateTime<Utc>> = Vec::new();
    let mut recurrence_id: Option<DateTime<Utc>> = None;
    let mut url: Option<String> = None;
    let mut transparency: Option<String> = None;
    let mut attendees: Vec<EventAttendee> = Vec::new();
    let mut latitude: Option<f64> = None;
    let mut longitude: Option<f64> = None;

    for prop in props {
        let value = prop.value.as_str();
        match prop.name.as_str() {
            "UID" => uid = Some(value.to_string()),
            "SUMMARY" => summary = Some(unescape(value)),
            "DESCRIPTION" => description = Some(unescape(value)),
            "LOCATION" => location = Some(unescape(value)),
            "DTSTART" => dtstart = Some(parse_datetime_property(prop, value)?),
            "DTEND" => dtend = Some(parse_datetime_property(prop, value)?),
            "DURATION" => duration = parse_duration(value),
            "RRULE" => rrule = Some(value.to_string()),
            "RDATE" => rdate.extend(parse_datetime_list(prop, value)?),
            "EXDATE" => exdate.extend(parse_datetime_list(prop, value)?),
            "RECURRENCE-ID" => {
                // A single date-time value — reuse the list parser and
                // keep the first entry. RECURRENCE-ID is always a single
                // value in practice.
                if let Some(first) = parse_datetime_list(prop, value)?.into_iter().next() {
                    recurrence_id = Some(first);
                }
            }
            "URL" => url = Some(value.to_string()),
            "TRANSP" => transparency = Some(value.to_ascii_uppercase()),
            "ATTENDEE" => {
                if let Some(att) = attendee_from_property(prop, value) {
                    attendees.push(att);
                }
            }
            // RFC 5545 §3.8.1.6 — `GEO` carries `lat;lon` as a
            // semicolon-separated pair of FLOATs.  We tolerate the
            // common `lat,lon` typo (some clients emit it) so a
            // round-trip from a non-conforming sender doesn't drop
            // the pin.
            "GEO" => {
                if let Some((lat, lon)) = parse_geo_pair(value) {
                    latitude = Some(lat);
                    longitude = Some(lon);
                }
            }
            // Apple Calendar (and a few others that follow its
            // lead) skip the standard `GEO:` property and stash
            // the coordinates inside the value of an
            // `X-APPLE-STRUCTURED-LOCATION` property as a
            // `geo:lat,lon` URI.  Without this fallback, an event
            // created on an iPhone wouldn't surface a pin in
            // Unkai even though the data is right there in the
            // body — that's the bug the user hit.  We only
            // populate from this branch when the standard GEO
            // hasn't already set the coordinates, so a server
            // emitting both forms keeps the canonical one.
            "X-APPLE-STRUCTURED-LOCATION" => {
                if latitude.is_none()
                    && let Some((lat, lon)) = parse_apple_geo_uri(value)
                {
                    latitude = Some(lat);
                    longitude = Some(lon);
                }
            }
            _ => {}
        }
    }

    let Some(uid) = uid else { return Ok(None) };
    let Some(start_val) = dtstart else {
        return Ok(None);
    };

    let (start, end) = resolve_window(start_val, dtend, duration);

    Ok(Some(CalendarEvent {
        id: uid,
        summary: summary.unwrap_or_default(),
        description,
        start,
        end,
        location,
        rrule,
        rdate,
        exdate,
        recurrence_id,
        url,
        transparency,
        attendees,
        // Filled in by the caller from the VEVENT's nested VALARM
        // components — they aren't visible at the property level.
        reminders: Vec::new(),
        latitude,
        longitude,
    }))
}

/// Build an `EventAttendee` from one `ATTENDEE` property.
///
/// The value carries the URI (e.g. `mailto:jane@example.com`); `CN` and
/// `PARTSTAT` come from the property parameters. We strip the
/// `mailto:` scheme so the UI can treat `email` as a plain address.
fn attendee_from_property(prop: &Property, value: &str) -> Option<EventAttendee> {
    let email = value
        .strip_prefix("mailto:")
        .or_else(|| value.strip_prefix("MAILTO:"))
        .unwrap_or(value)
        .trim()
        .to_string();
    if email.is_empty() {
        return None;
    }
    Some(EventAttendee {
        email,
        common_name: prop.param("CN").map(|s| s.to_string()),
        status: prop.param("PARTSTAT").map(|s| s.to_ascii_uppercase()),
        role: prop.param("ROLE").map(|s| s.to_ascii_uppercase()),
        force_send_reply: false,
    })
}

/// Build an `EventReminder` from a VALARM block. Only the relative
/// `TRIGGER` shape (`-PT15M`, `PT0S`, etc.) is decoded — absolute
/// `TRIGGER;VALUE=DATE-TIME:…` and `RELATED=END` are uncommon enough
/// that we skip them rather than misinterpret them. Skipped alarms log
/// a warning and round-trip via `ics_raw` instead of vanishing on PUT.
fn reminder_from_alarm(alarm: &Component) -> Option<EventReminder> {
    let trigger = alarm.property("TRIGGER")?;
    let value = trigger.value.as_str();

    let is_date_time = trigger
        .param("VALUE")
        .map(|v| v.eq_ignore_ascii_case("DATE-TIME"))
        .unwrap_or(false);
    if is_date_time {
        tracing::warn!("Skipping absolute VALARM TRIGGER {value:?}");
        return None;
    }

    let related_end = trigger
        .param("RELATED")
        .map(|v| v.eq_ignore_ascii_case("END"))
        .unwrap_or(false);
    if related_end {
        tracing::warn!("Skipping VALARM TRIGGER with RELATED=END {value:?}");
        return None;
    }

    let dur = parse_duration(value)?;
    // A negative duration means "before start", which is what we model
    // as a positive `trigger_minutes_before`. Flip the sign accordingly.
    let minutes_before = i32::try_from(-(dur.num_seconds() / 60)).ok()?;

    let action = alarm
        .property("ACTION")
        .map(|p| p.value.to_ascii_uppercase());

    Some(EventReminder {
        trigger_minutes_before: minutes_before,
        action,
    })
}

/// Resolve final (start, end) UTC timestamps from the parsed DTSTART,
/// optional DTEND, and optional DURATION.
///
/// Precedence per RFC 5545 §3.6.1:
/// - DTEND wins if present
/// - else DTSTART + DURATION
/// - else for all-day events: DTSTART .. end-of-day
/// - else: zero-length event at DTSTART
fn resolve_window(
    start_val: DateTimeValue,
    dtend: Option<DateTimeValue>,
    duration: Option<Duration>,
) -> (DateTime<Utc>, DateTime<Utc>) {
    let start = start_val.to_utc_start();

    let shortest = match start_val {
        DateTimeValue::Date(_) => start + Duration::seconds(86_399),
        DateTimeValue::DateTime(_) => start,
    };
    let end = match (dtend, duration) {
        (Some(e), _) => e.to_utc_end(),
        (None, Some(d)) => start.checked_add_signed(d).unwrap_or(start),
        (None, None) => shortest,
    };
    // Some programs write a DTEND that is the DTSTART or before it.
    (start, if end < start { shortest } else { end })
}

/// A DTSTART / DTEND value can be either a date-time or a pure date.
/// We keep the distinction so all-day events get sensible end times.
#[derive(Debug, Clone)]
pub(crate) enum DateTimeValue {
    DateTime(DateTime<Utc>),
    Date(NaiveDate),
}

impl DateTimeValue {
    /// Convert to the UTC start of this value: midnight for dates,
    /// the exact instant for date-times.
    pub(crate) fn to_utc_start(&self) -> DateTime<Utc> {
        match self {
            DateTimeValue::DateTime(dt) => *dt,
            DateTimeValue::Date(d) => {
                Utc.from_utc_datetime(&d.and_hms_opt(0, 0, 0).expect("0:00:00 is always valid"))
            }
        }
    }

    /// Convert to the UTC end sentinel: for dates, `DTEND` in iCalendar
    /// is *exclusive* at midnight (RFC 5545 §3.6.1) — a one-day event
    /// on May 1 is written `DTEND;VALUE=DATE:20260502`, meaning "up to
    /// but not including May 2". The UI wants an inclusive end, so we
    /// step back one day and snap to `23:59:59` on the last covered
    /// day. For date-times, DTEND is itself exclusive of the event
    /// but we preserve the raw instant — the UI already handles that.
    fn to_utc_end(&self) -> DateTime<Utc> {
        match self {
            DateTimeValue::DateTime(dt) => *dt,
            DateTimeValue::Date(d) => {
                let last = d.pred_opt().unwrap_or(*d);
                Utc.from_utc_datetime(
                    &last
                        .and_hms_opt(23, 59, 59)
                        .expect("23:59:59 is always valid"),
                )
            }
        }
    }
}

/// Parse a DTSTART / DTEND property value. Consults property
/// parameters to distinguish dates from date-times and to look up
/// the IANA timezone when TZID is set.
pub(crate) fn parse_datetime_property(
    prop: &Property,
    value: &str,
) -> Result<DateTimeValue, String> {
    let is_date_only = prop
        .param("VALUE")
        .map(|v| v.eq_ignore_ascii_case("DATE"))
        .unwrap_or(false)
        || value.len() == 8; // YYYYMMDD, no 'T'

    if is_date_only {
        return parse_date(value).map(DateTimeValue::Date);
    }

    let dt = parse_single_datetime(value, prop.param("TZID"))?;
    Ok(DateTimeValue::DateTime(dt))
}

/// Dates outside of this range are damaged, and adding a few hours to an
/// extreme one would panic.
fn is_sane(date: NaiveDate) -> bool {
    (1..=9998).contains(&date.year())
}

fn parse_date(value: &str) -> Result<NaiveDate, String> {
    NaiveDate::parse_from_str(value, "%Y%m%d")
        .ok()
        .filter(|date| is_sane(*date))
        .ok_or_else(|| format!("DATE value {value:?}"))
}

/// Parse one iCalendar DATE-TIME string to UTC. Understands the three
/// forms RFC 5545 §3.3.5 allows, in the context of an optional TZID:
///
/// 1. `20260420T153000Z` — exact UTC, TZID ignored if present (RFC
///    forbids combining but some exporters mess up; prefer the `Z`).
/// 2. `20260420T153000` **with** `TZID=America/New_York` — interpret
///    as local time in that zone. Unknown zones fall back to UTC with
///    a warning.
/// 3. `20260420T153000` **without** TZID — floating / no specific
///    zone. Treated as UTC; no way to do better without user context.
fn parse_single_datetime(value: &str, tzid: Option<&str>) -> Result<DateTime<Utc>, String> {
    let (local, is_utc) = match value.strip_suffix(['Z', 'z']) {
        Some(local) => (local, true),
        None => (value, false),
    };
    let local = NaiveDateTime::parse_from_str(local, "%Y%m%dT%H%M%S")
        .ok()
        .filter(|time| is_sane(time.date()))
        .ok_or_else(|| format!("DATE-TIME value {value:?}"))?;
    let zone = tzid.filter(|_| !is_utc).and_then(|id| {
        let zone = time_zone::find(id);
        if zone.is_none() {
            tracing::warn!("Unknown TZID {id:?} — treating DATE-TIME {value:?} as UTC");
        }
        zone
    });
    Ok(match zone {
        Some(zone) => time_zone::to_utc(local, zone),
        None => Utc.from_utc_datetime(&local),
    })
}

/// Parse a comma-separated DATE-TIME list (`RDATE`, `EXDATE`). Each
/// entry shares the property's TZID. Entries that fail to parse are
/// skipped with a warning — a malformed RDATE shouldn't lose the rest
/// of the series.
///
/// `VALUE=DATE` lists (all-day exceptions) are currently returned as
/// midnight UTC for each date. Full all-day-in-local-zone handling is
/// a separate follow-up — today's expander treats these as the UTC
/// instants the parser produces.
pub(crate) fn parse_datetime_list(
    prop: &Property,
    value: &str,
) -> Result<Vec<DateTime<Utc>>, String> {
    let tzid = prop.param("TZID");
    let is_date_only = prop
        .param("VALUE")
        .map(|v| v.eq_ignore_ascii_case("DATE"))
        .unwrap_or(false);

    let mut out = Vec::new();
    for item in value.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let parsed = if is_date_only {
            parse_date(item).map(|d| DateTimeValue::Date(d).to_utc_start())
        } else {
            parse_single_datetime(item, tzid)
        };
        match parsed {
            Ok(dt) => out.push(dt),
            Err(e) => tracing::warn!("Skipping RDATE/EXDATE/RECURRENCE-ID item: {e}"),
        }
    }
    Ok(out)
}

/// Parse an RFC 5545 DURATION value — e.g. `PT1H30M`, `P1D`, `-PT15M`.
/// Returns `None` for unrecognisable input and for numbers no calendar
/// needs.
pub(crate) fn parse_duration(value: &str) -> Option<Duration> {
    let value = value.trim();
    let (is_negative, rest) = match value.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, value.strip_prefix('+').unwrap_or(value)),
    };
    let mut rest = rest.strip_prefix(['P', 'p'])?;
    let mut seconds = 0_i64;
    let mut in_time = false;
    while !rest.is_empty() {
        if let Some(time) = rest.strip_prefix(['T', 't']).filter(|_| !in_time) {
            in_time = true;
            rest = time;
            continue;
        }
        let unit_at = rest.find(|c: char| !c.is_ascii_digit())?;
        let number: i64 = rest[..unit_at].parse().ok()?;
        let unit = match (in_time, rest.as_bytes()[unit_at].to_ascii_uppercase()) {
            (false, b'W') => 7 * 86_400,
            (false, b'D') => 86_400,
            (true, b'H') => 3_600,
            (true, b'M') => 60,
            (true, b'S') => 1,
            _ => return None,
        };
        seconds = seconds.checked_add(number.checked_mul(unit)?)?;
        // All units are one byte.
        rest = &rest[unit_at + 1..];
    }
    Duration::try_seconds(if is_negative { -seconds } else { seconds })
}

// ───────────────────────────────────────────────────────────────────
// Writer: CalendarEvent → text/calendar
// ───────────────────────────────────────────────────────────────────

/// Render a `CalendarEvent` as a complete iCalendar object resource
/// suitable for `PUT` to a CalDAV server.
///
/// Only the fields the editor surfaces are written. Recurrence
/// (`rrule` / `rdate` / `exdate`) and `recurrence_id` round-trip if
/// they were present on the input — the editor doesn't expose them yet
/// but we don't want to silently drop them on update.
///
/// # All-day vs timed events
///
/// We pick `VALUE=DATE` rendering when the event spans a full day
/// boundary (`start` at 00:00 UTC and `end` at 23:59:59 UTC of the same
/// day, the shape `to_utc_end` produces). Everything else renders as a
/// timed `DATE-TIME` in UTC.
///
/// The output uses CRLF line endings and a 75-octet fold like the spec
/// requires (RFC 5545 §3.1) — most servers tolerate longer lines but
/// Apple Calendar refuses unfolded files outright, and Nextcloud
/// re-folds on read either way.
/// Render `event` as a CRLF-folded VCALENDAR/VEVENT body suitable for
/// PUTing to a CalDAV server.
///
/// `organizer_email` / `organizer_name` populate the VEVENT's
/// `ORGANIZER` property. RFC 5545 §3.6.1 makes ORGANIZER **required**
/// whenever any `ATTENDEE` is present, and Nextcloud's CalDAV layer
/// (Sabre/DAV) enforces this strictly — a PUT with attendees but no
/// organizer is rejected with `403 Forbidden`. Callers that don't have
/// an account context can pass `None`/`None`; the line is then only
/// omitted when there are no attendees.
pub fn build_ics(
    event: &CalendarEvent,
    organizer_email: Option<&str>,
    organizer_name: Option<&str>,
) -> String {
    build_ics_with_method(event, organizer_email, organizer_name, None)
}

/// Render `event` as a VCALENDAR/VEVENT, optionally tagged with an
/// iTIP `METHOD` line (RFC 5546 §3.2).  `None` produces the
/// CalDAV-compliant body `build_ics` returns; `Some("REQUEST")` is
/// what an outbound iMIP invite needs as its `text/calendar`
/// attachment payload, `Some("REPLY")` is what an attendee's
/// Accept / Decline / Tentative response carries.
///
/// CalDAV PUT bodies must NOT carry a METHOD line — Sabre/DAV
/// rejects them — so the `None` codepath is the one
/// `create_calendar_event` / `update_calendar_event` use.  The
/// new iMIP path in `main.rs::build_event_invite_ics` opts into
/// the `Some(...)` codepath.
pub fn build_ics_with_method(
    event: &CalendarEvent,
    organizer_email: Option<&str>,
    organizer_name: Option<&str>,
    method: Option<&str>,
) -> String {
    let mut lines: Vec<String> = Vec::new();
    lines.push("BEGIN:VCALENDAR".into());
    lines.push("VERSION:2.0".into());
    lines.push(format!(
        "PRODID:-//Unkai Mail//CalDAV {}//EN",
        env!("CARGO_PKG_VERSION")
    ));
    if let Some(m) = method {
        lines.push(format!("METHOD:{m}"));
    }
    push_vevent(
        &mut lines,
        event,
        organizer_email,
        organizer_name,
        method,
        &Form {
            all_day: is_all_day_window(event.start, event.end),
            zone: None,
            private: false,
        },
    );
    finish(lines)
}

/// A recurring event with its changed occurrences, or a single event.
pub struct Series<'a> {
    /// The master first, then one event per changed occurrence with its
    /// `recurrence_id`.  All share one `id`.
    pub events: &'a [CalendarEvent],
    /// Where the event takes place.  A recurring event needs it to stay
    /// at the same local time when the clocks change.
    pub zone: Option<Tz>,
    /// Hide it from others who can see the calendar.
    pub private: bool,
}

/// Render a whole series as one calendar object, the form CalDAV needs.
/// Leaves attendees out, because servers send them invitations.
pub fn build_ics_series(series: &Series<'_>) -> String {
    let Some(master) = series.events.first() else {
        return String::new();
    };
    let form = Form {
        all_day: is_all_day_window(master.start, master.end),
        zone: series.zone.filter(|_| master.rrule.is_some()),
        private: series.private,
    };
    let mut lines: Vec<String> = vec![
        "BEGIN:VCALENDAR".into(),
        "VERSION:2.0".into(),
        format!(
            "PRODID:-//Unkai Mail//CalDAV {}//EN",
            env!("CARGO_PKG_VERSION")
        ),
    ];
    if let Some(zone) = form.zone.filter(|_| !form.all_day) {
        push_vtimezone(&mut lines, zone, master.start.year());
    }
    for event in series.events {
        let event = CalendarEvent {
            attendees: Vec::new(),
            ..event.clone()
        };
        push_vevent(&mut lines, &event, None, None, None, &form);
    }
    finish(lines)
}

/// How the values of a VEVENT are written.
struct Form {
    /// The series is all-day, so its exceptions are dates, too.
    all_day: bool,
    /// Write times in this zone instead of UTC.
    zone: Option<Tz>,
    private: bool,
}

impl Form {
    /// Parameters and value of a date-time property.
    fn time(&self, dt: &DateTime<Utc>) -> String {
        match self.zone {
            Some(zone) => format!(
                ";TZID={}:{}",
                zone.name(),
                dt.with_timezone(&zone).format("%Y%m%dT%H%M%S")
            ),
            None => format!(":{}", format_utc_dt(dt)),
        }
    }

    /// The same for `RDATE`, `EXDATE` and `RECURRENCE-ID`.  They must
    /// have the type of the series' `DTSTART`.
    fn occurrences(&self, times: &[DateTime<Utc>]) -> String {
        if self.all_day {
            let dates: Vec<_> = times
                .iter()
                .map(|t| t.format("%Y%m%d").to_string())
                .collect();
            return format!(";VALUE=DATE:{}", dates.join(","));
        }
        let mut out = String::new();
        for time in times {
            let time = self.time(time);
            if out.is_empty() {
                out = time;
            } else {
                let value = time.rsplit(':').next().unwrap_or_default();
                out.push(',');
                out.push_str(value);
            }
        }
        out
    }
}

/// Describe a zone the way it works in `year`.  Most programs know the
/// zone by its name and ignore this, but the standard asks for it.
fn push_vtimezone(lines: &mut Vec<String>, zone: Tz, year: i32) {
    let offset = |t: DateTime<Utc>| {
        zone.offset_from_utc_datetime(&t.naive_utc())
            .fix()
            .local_minus_utc()
    };
    let format_offset = |seconds: i32| {
        let sign = if seconds < 0 { '-' } else { '+' };
        let minutes = seconds.abs() / 60;
        format!("{sign}{:02}{:02}", minutes / 60, minutes % 60)
    };
    let Some(new_year) = Utc.with_ymd_and_hms(year, 1, 1, 0, 0, 0).single() else {
        return;
    };
    let changes: Vec<_> = (0..366 * 24)
        .map(|hour| new_year + Duration::hours(hour))
        .take_while(|t| t.year() == year)
        .filter_map(|t| {
            let (before, after) = (offset(t - Duration::hours(1)), offset(t));
            (before != after).then_some((t, before, after))
        })
        .collect();

    lines.push("BEGIN:VTIMEZONE".into());
    lines.push(format!("TZID:{}", zone.name()));
    // Two changes are daylight saving time.  Anything else is a one-time
    // decision or no change at all.
    if let [first, second] = changes[..] {
        for (at, before, after) in [first, second] {
            let local = at + Duration::seconds(before.into());
            let kind = if after > before {
                "DAYLIGHT"
            } else {
                "STANDARD"
            };
            let is_last = (local + Duration::days(7)).month() != local.month();
            let nth = if is_last {
                -1
            } else {
                (local.day() as i32 - 1) / 7 + 1
            };
            let weekday = &local.weekday().to_string().to_uppercase()[..2];
            lines.push(format!("BEGIN:{kind}"));
            lines.push(format!("DTSTART:{}", local.format("%Y%m%dT%H%M%S")));
            lines.push(format!(
                "RRULE:FREQ=YEARLY;BYMONTH={};BYDAY={nth}{weekday}",
                local.month()
            ));
            lines.push(format!("TZOFFSETFROM:{}", format_offset(before)));
            lines.push(format!("TZOFFSETTO:{}", format_offset(after)));
            lines.push(format!("END:{kind}"));
        }
    } else {
        let offset = format_offset(offset(new_year));
        lines.push("BEGIN:STANDARD".into());
        lines.push("DTSTART:19700101T000000".into());
        lines.push(format!("TZOFFSETFROM:{offset}"));
        lines.push(format!("TZOFFSETTO:{offset}"));
        lines.push("END:STANDARD".into());
    }
    lines.push("END:VTIMEZONE".into());
}

fn finish(mut lines: Vec<String>) -> String {
    lines.push("END:VCALENDAR".into());
    content_line::join(lines)
}

fn push_vevent(
    lines: &mut Vec<String>,
    event: &CalendarEvent,
    organizer_email: Option<&str>,
    organizer_name: Option<&str>,
    method: Option<&str>,
    form: &Form,
) {
    lines.push("BEGIN:VEVENT".into());
    lines.push(format!("UID:{}", event.id));
    lines.push(format!("DTSTAMP:{}", format_utc_dt(&Utc::now())));

    if is_all_day_window(event.start, event.end) {
        lines.push(format!(
            "DTSTART;VALUE=DATE:{}",
            event.start.format("%Y%m%d")
        ));
        // DTEND for VALUE=DATE is exclusive, so the day after the
        // last-covered day. Our parser snapped end to 23:59:59 of the
        // last day, so step forward one day for the wire format.
        let exclusive_end = event
            .end
            .date_naive()
            .succ_opt()
            .unwrap_or(event.end.date_naive());
        lines.push(format!(
            "DTEND;VALUE=DATE:{}",
            exclusive_end.format("%Y%m%d")
        ));
    } else {
        lines.push(format!("DTSTART{}", form.time(&event.start)));
        lines.push(format!("DTEND{}", form.time(&event.end)));
    }

    if !event.summary.is_empty() {
        lines.push(format!("SUMMARY:{}", escape(&event.summary)));
    }
    if let Some(desc) = &event.description {
        lines.push(format!("DESCRIPTION:{}", escape(desc)));
    }
    if let Some(loc) = &event.location {
        lines.push(format!("LOCATION:{}", escape(loc)));
    }
    // RFC 5545 §3.8.1.6 — `GEO:lat;lon`.  Six decimal places give
    // ~11 cm precision, well past what any geocoder produces, and
    // strips trailing zeros so the line stays compact.
    if let (Some(lat), Some(lon)) = (event.latitude, event.longitude) {
        lines.push(format!("GEO:{};{}", format_geo(lat), format_geo(lon)));
    }
    if let Some(url) = &event.url {
        lines.push(format!("URL:{url}"));
    }
    if let Some(transp) = &event.transparency {
        lines.push(format!("TRANSP:{transp}"));
    }
    if let Some(rrule) = &event.rrule {
        lines.push(format!("RRULE:{rrule}"));
    }
    if !event.rdate.is_empty() {
        lines.push(format!("RDATE{}", form.occurrences(&event.rdate)));
    }
    if !event.exdate.is_empty() {
        lines.push(format!("EXDATE{}", form.occurrences(&event.exdate)));
    }
    if let Some(rid) = event.recurrence_id {
        lines.push(format!("RECURRENCE-ID{}", form.occurrences(&[rid])));
    }
    if form.private {
        lines.push("CLASS:PRIVATE".into());
    }
    if !event.attendees.is_empty()
        && let Some(email) = organizer_email
    {
        lines.push(organizer_line(email, organizer_name));
    }
    // For iMIP REQUESTs we enrich each ATTENDEE with the params
    // RFC-compliant clients need to surface RSVP UI: ROLE,
    // CUTYPE, and especially `RSVP=TRUE` (some clients hide the
    // Accept / Decline / Tentative buttons entirely when RSVP is
    // absent, treating the message as informational only).
    // CalDAV PUTs (method=None) don't need these — Sabre/DAV
    // tolerates them but the simpler shape is what we've been
    // round-tripping through the cache, so we only opt in for
    // the iMIP path to avoid disturbing existing data.
    let is_imip_request = matches!(method, Some("REQUEST"));
    for att in &event.attendees {
        lines.push(attendee_line(att, is_imip_request));
    }
    // SEQUENCE is required by RFC 5546 on every METHOD-tagged
    // body.  STATUS reflects the REQUEST/CANCEL distinction —
    // some clients use STATUS to render the cancelled-meeting
    // strikethrough on inbox previews.  REPLY messages don't
    // carry STATUS (it's the attendee's PARTSTAT that conveys
    // the answer, not the event status), so we skip it there.
    if method.is_some() {
        lines.push("SEQUENCE:0".into());
    }
    match method {
        Some("REQUEST") => lines.push("STATUS:CONFIRMED".into()),
        Some("CANCEL") => lines.push("STATUS:CANCELLED".into()),
        _ => {}
    }

    for reminder in &event.reminders {
        lines.extend(reminder_lines(reminder, &event.summary));
    }

    lines.push("END:VEVENT".into());
}

pub(crate) fn organizer_line(email: &str, name: Option<&str>) -> String {
    let name = name.map_or(String::new(), |cn| format!(";CN={}", param_value(cn)));
    format!("ORGANIZER{name}:mailto:{email}")
}

pub(crate) fn attendee_line(att: &EventAttendee, is_imip_request: bool) -> String {
    let mut params = String::new();
    if let Some(cn) = &att.common_name {
        params.push_str(&format!(";CN={}", param_value(cn)));
    }
    // ROLE is emitted whenever the model carries one (so the
    // EventEditor's Required / Optional / Chair selection
    // round-trips through Nextcloud's Calendar UI).  iMIP
    // REQUESTs additionally guarantee the RFC 5545 default of
    // REQ-PARTICIPANT when the model is silent — some clients'
    // RSVP detection requires ROLE + RSVP=TRUE to be present.
    let role = att.role.as_deref().filter(|s| !s.is_empty());
    match (role, is_imip_request) {
        (Some(r), _) => params.push_str(&format!(";ROLE={}", param_value(r))),
        (None, true) => params.push_str(";ROLE=REQ-PARTICIPANT"),
        (None, false) => {}
    }
    if is_imip_request {
        params.push_str(";CUTYPE=INDIVIDUAL");
        params.push_str(";RSVP=TRUE");
    }
    if att.force_send_reply {
        // RFC 6638 §7.3 — tells Sabre's CalDAV-Schedule
        // plugin to dispatch a METHOD:REPLY iMIP for this
        // attendee unconditionally, bypassing its usual
        // "is this change significant?" heuristics.  Set by
        // the inbound-RSVP path on the responding
        // attendee's row.  Other clients ignore the
        // parameter; only the server reads it.
        params.push_str(";SCHEDULE-FORCE-SEND=REPLY");
    }
    let status = att.status.as_deref().unwrap_or("NEEDS-ACTION");
    params.push_str(&format!(";PARTSTAT={}", param_value(status)));
    format!("ATTENDEE{params}:mailto:{}", att.email.trim())
}

pub(crate) fn reminder_lines(reminder: &EventReminder, summary: &str) -> Vec<String> {
    vec![
        "BEGIN:VALARM".into(),
        format!("ACTION:{}", reminder.action.as_deref().unwrap_or("DISPLAY")),
        format!(
            "TRIGGER:{}",
            duration_to_trigger(reminder.trigger_minutes_before)
        ),
        format!("DESCRIPTION:{}", escape(summary)),
        "END:VALARM".into(),
    ]
}

/// Surgical edit of one `ATTENDEE` line in an iCalendar body,
/// preserving everything else byte-for-byte.  Used by the
/// inbound-RSVP flow: Sabre/DAV restricts what an attendee can
/// modify on an event (anything beyond their own ATTENDEE row's
/// `PARTSTAT` is treated as out-of-scope), and a full
/// regenerate via `build_ics` drops unknown properties /
/// re-orders things in ways that suppress Sabre's iTIP REPLY
/// dispatch even when the PARTSTAT change itself sticks.  This
/// helper edits **only** the matching attendee's parameters
/// (replaces `PARTSTAT`, optionally adds `SCHEDULE-FORCE-SEND=
/// REPLY`) and leaves the rest of the body identical to the
/// input.
///
/// `user_email` is matched case-insensitively against the
/// `mailto:` value of each ATTENDEE line; the first match wins.
/// When no line matches, every event in the body gets a new line for
/// the user.
pub fn surgical_set_partstat(
    ics: &str,
    user_email: &str,
    partstat: &str,
    force_send_reply: bool,
) -> String {
    let user_lc = user_email.trim().to_ascii_lowercase();

    // Strip top-level `METHOD:` and `PRODID:` lines along the
    // way:
    // - `METHOD:` is illegal on CalDAV PUT bodies (Sabre returns
    //   415 if present — the property is defined for iMIP
    //   transport only, not for stored calendar objects).  The
    //   inbound body almost always has `METHOD:REQUEST` so we
    //   have to drop it.
    // - `PRODID:` is replaced with our own so the stored body
    //   identifies as Unkai rather than the originating
    //   client.  Cosmetic but matches what every CalDAV
    //   client does.
    let mut emitted_prodid = false;
    let mut matched = false;
    let mut edited: Vec<String> = content_line::lines(ics)
        .filter(|line| !line.is_empty())
        .filter_map(|line| {
            let line = line.as_ref();
            if line.starts_with("METHOD:") || line.starts_with("METHOD;") {
                // Storage-illegal — drop entirely.
                return None;
            }
            if line.starts_with("PRODID:") || line.starts_with("PRODID;") {
                if emitted_prodid {
                    return None;
                }
                emitted_prodid = true;
                return Some(format!(
                    "PRODID:-//Unkai Mail//CalDAV {}//EN",
                    env!("CARGO_PKG_VERSION")
                ));
            }
            if !line.starts_with("ATTENDEE") {
                return Some(line.to_string());
            }
            let (head, tail) = match split_head(line) {
                Some(pair) => pair,
                None => return Some(line.to_string()),
            };
            let addr = tail
                .strip_prefix("mailto:")
                .or_else(|| tail.strip_prefix("MAILTO:"))
                .unwrap_or(tail)
                .trim()
                .to_ascii_lowercase();
            if addr != user_lc {
                return Some(line.to_string());
            }
            let new_head = rewrite_attendee_params(head, partstat, force_send_reply);
            matched = true;
            Some(format!("{new_head}:{tail}"))
        })
        .collect();
    // Invited through an alias or a forwarded mail: without a line for
    // the user the server has no answer to send.
    let user: String = user_lc.chars().filter(|c| !c.is_control()).collect();
    if !matched && !user.is_empty() {
        let head =
            rewrite_attendee_params("ATTENDEE;ROLE=REQ-PARTICIPANT", partstat, force_send_reply);
        let mut with_user = Vec::with_capacity(edited.len() + 1);
        for line in edited {
            if line == "END:VEVENT" {
                with_user.push(format!("{head}:mailto:{user}"));
            }
            with_user.push(line);
        }
        edited = with_user;
    }
    content_line::join(edited)
}

/// Rewrite the parameters on an ATTENDEE property line:
/// replace `PARTSTAT=...` with the given value (or append it
/// when absent), and add `SCHEDULE-FORCE-SEND=REPLY` when
/// `force_send_reply` is true (replacing any existing one).
/// Preserves all other parameters (CN, ROLE, CUTYPE, etc.) in
/// their original order and casing.
fn rewrite_attendee_params(head: &str, partstat: &str, force_send_reply: bool) -> String {
    // `head` is like `ATTENDEE` or `ATTENDEE;CN="Jane Doe";PARTSTAT=NEEDS-ACTION`.
    // Split on `;` outside of quoted strings to keep `CN="Last, First"` intact.
    let parts = split_params(head);
    let mut out: Vec<String> = Vec::with_capacity(parts.len() + 1);
    let mut wrote_partstat = false;
    let mut wrote_force = false;
    for (idx, p) in parts.iter().enumerate() {
        if idx == 0 {
            // The property name itself (`ATTENDEE`).
            out.push(p.to_string());
            continue;
        }
        let upper = p.to_ascii_uppercase();
        if upper.starts_with("PARTSTAT=") {
            out.push(format!("PARTSTAT={partstat}"));
            wrote_partstat = true;
        } else if upper.starts_with("SCHEDULE-FORCE-SEND=") {
            if force_send_reply {
                out.push("SCHEDULE-FORCE-SEND=REPLY".to_string());
                wrote_force = true;
            }
            // Drop the existing one when not forcing.
        } else {
            out.push(p.to_string());
        }
    }
    if !wrote_partstat {
        out.push(format!("PARTSTAT={partstat}"));
    }
    if force_send_reply && !wrote_force {
        out.push("SCHEDULE-FORCE-SEND=REPLY".to_string());
    }
    out.join(";")
}

/// Detect the all-day shape `to_utc_end` produces: midnight start and
/// 23:59:59 end on a day boundary. Anything off by even a second falls
/// through to timed rendering — better to over-quote times than to
/// turn a 23-hour meeting into an "all-day" event by mistake.
pub(crate) fn is_all_day_window(start: DateTime<Utc>, end: DateTime<Utc>) -> bool {
    let s = start.time();
    let e = end.time();
    s.hour() == 0
        && s.minute() == 0
        && s.second() == 0
        && e.hour() == 23
        && e.minute() == 59
        && e.second() == 59
}

pub(crate) fn format_utc_dt(dt: &DateTime<Utc>) -> String {
    dt.format("%Y%m%dT%H%M%SZ").to_string()
}

/// Parse a `GEO:` value (RFC 5545 §3.8.1.6 — `lat;lon`) into a
/// pair of floats.  Tolerates a comma separator (some clients emit
/// `lat,lon` despite the spec) and ignores values that don't fit
/// the WGS-84 lat/lon ranges so a junk `GEO` line doesn't poison
/// the event.
fn parse_geo_pair(value: &str) -> Option<(f64, f64)> {
    let raw = value.trim();
    let (lhs, rhs) = raw.split_once(';').or_else(|| raw.split_once(','))?;
    let lat: f64 = lhs.trim().parse().ok()?;
    let lon: f64 = rhs.trim().parse().ok()?;
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return None;
    }
    Some((lat, lon))
}

/// Parse the value of an `X-APPLE-STRUCTURED-LOCATION` property.
///
/// Apple Calendar (and some other Apple-ecosystem clients) skips
/// the standard RFC 5545 `GEO:` property and stashes coordinates
/// inside an Apple-specific extension whose value is an RFC 5870
/// `geo:` URI of the form `geo:lat,lon[;u=accuracy]`.  We pull
/// the lat/lon out of the path component and ignore everything
/// after a `;` or `?` (URI parameters / query).
///
/// Examples we accept:
///
///   - `geo:52.520008,13.404954`
///   - `geo:52.520008,13.404954;u=70`
///   - `geo:52.520008,13.404954?q=Berlin`
fn parse_apple_geo_uri(value: &str) -> Option<(f64, f64)> {
    let raw = value.trim();
    let body = raw
        .strip_prefix("geo:")
        .or_else(|| raw.strip_prefix("GEO:"))?;
    // Drop URI params (`;u=…`) / queries (`?q=…`) so they don't
    // break the float parse.
    let core = body.split([';', '?']).next()?;
    let (lhs, rhs) = core.split_once(',')?;
    let lat: f64 = lhs.trim().parse().ok()?;
    let lon: f64 = rhs.trim().parse().ok()?;
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return None;
    }
    Some((lat, lon))
}

/// Render an f64 latitude / longitude as a compact decimal — six
/// places (~ 11 cm) is past what any geocoder produces.  Strips
/// trailing zeros so a clean integer doesn't trail `.000000` and
/// uses `'.'` regardless of locale (RFC 5545 floats are always
/// decimal-point).
pub(crate) fn format_geo(v: f64) -> String {
    let s = format!("{:.6}", v);
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "-" {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Render a "minutes before start" trigger as `-PT15M` / `PT0S` /
/// `PT5M` (negative value means "after start"). Pulls hours and
/// minutes apart so the wire format matches what most servers store
/// internally.
fn duration_to_trigger(minutes_before: i32) -> String {
    if minutes_before == 0 {
        return "PT0M".into();
    }
    let abs = minutes_before.unsigned_abs();
    let hours = abs / 60;
    let mins = abs % 60;
    let mut body = String::from("PT");
    if hours > 0 {
        body.push_str(&format!("{hours}H"));
    }
    if mins > 0 || hours == 0 {
        body.push_str(&format!("{mins}M"));
    }
    if minutes_before > 0 {
        format!("-{body}")
    } else {
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIMPLE_UTC: &str = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
PRODID:-//test//test//EN\r\n\
BEGIN:VEVENT\r\n\
UID:evt-1@example.com\r\n\
SUMMARY:Team standup\r\n\
DESCRIPTION:Daily sync\\nBring coffee\r\n\
LOCATION:Zoom\r\n\
DTSTART:20260420T090000Z\r\n\
DTEND:20260420T093000Z\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

    #[test]
    fn parses_simple_utc_event() {
        let events = parse_ics(SIMPLE_UTC).unwrap();
        assert_eq!(events.len(), 1);
        let e = &events[0];
        assert_eq!(e.id, "evt-1@example.com");
        assert_eq!(e.summary, "Team standup");
        assert_eq!(e.description.as_deref(), Some("Daily sync\nBring coffee"));
        assert_eq!(e.location.as_deref(), Some("Zoom"));
        assert_eq!(e.start.to_rfc3339(), "2026-04-20T09:00:00+00:00");
        assert_eq!(e.end.to_rfc3339(), "2026-04-20T09:30:00+00:00");
        // Non-recurring: all the new fields should be empty.
        assert!(e.rrule.is_none());
        assert!(e.rdate.is_empty());
        assert!(e.exdate.is_empty());
        assert!(e.recurrence_id.is_none());
    }

    #[test]
    fn an_answer_changes_only_the_line_of_the_user() {
        let invite = SIMPLE_UTC.replace(
            "END:VEVENT",
            "ATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:Alex@example.com\r\n\
             ATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:jane@example.com\r\nEND:VEVENT",
        );
        let answered = surgical_set_partstat(&invite, "alex@example.com", "ACCEPTED", false);
        assert!(answered.contains("ATTENDEE;PARTSTAT=ACCEPTED:mailto:Alex@example.com"));
        assert!(answered.contains("ATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:jane@example.com"));
        assert_eq!(answered.matches("ATTENDEE").count(), 2);
    }

    #[test]
    fn an_answer_from_an_uninvited_address_adds_a_line() {
        let invite = SIMPLE_UTC.replace(
            "END:VEVENT",
            "ATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:team@example.com\r\nEND:VEVENT",
        );
        let answered =
            surgical_set_partstat(&invite, "alex@example.com\r\nX-BAD:1", "ACCEPTED", true);
        assert!(!answered.contains("\r\nX-BAD"));

        let answered = surgical_set_partstat(&invite, "alex@example.com", "ACCEPTED", true);
        let event = &parse_ics(&answered).unwrap()[0];
        let status = |email: &str| {
            let found = event.attendees.iter().find(|a| a.email == email);
            found.and_then(|a| a.status.clone())
        };
        assert_eq!(status("alex@example.com").as_deref(), Some("ACCEPTED"));
        assert_eq!(status("team@example.com").as_deref(), Some("NEEDS-ACTION"));
    }

    #[test]
    fn parses_multiple_vevents_in_one_file() {
        // A calendar export carries many VEVENTs in one VCALENDAR —
        // the .ics import (#518) walks all of them, so the parser
        // must return every event, in file order, each with its own
        // UID intact.
        let ics = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
BEGIN:VEVENT\r\n\
UID:first@example.com\r\n\
SUMMARY:First\r\n\
DTSTART:20260420T090000Z\r\n\
DTEND:20260420T093000Z\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:second@example.com\r\n\
SUMMARY:Second\r\n\
DTSTART:20260421T140000Z\r\n\
DTEND:20260421T150000Z\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";
        let events = parse_ics(ics).unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].id, "first@example.com");
        assert_eq!(events[0].summary, "First");
        assert_eq!(events[1].id, "second@example.com");
        assert_eq!(events[1].summary, "Second");
    }

    #[test]
    fn captures_rrule_rdate_exdate() {
        let ics = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
BEGIN:VEVENT\r\n\
UID:weekly@example.com\r\n\
SUMMARY:Weekly sync\r\n\
DTSTART:20260420T090000Z\r\n\
DTEND:20260420T093000Z\r\n\
RRULE:FREQ=WEEKLY;BYDAY=MO\r\n\
RDATE:20260501T090000Z,20260515T090000Z\r\n\
EXDATE:20260504T090000Z\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";
        let events = parse_ics(ics).unwrap();
        assert_eq!(events.len(), 1);
        let e = &events[0];
        assert_eq!(e.rrule.as_deref(), Some("FREQ=WEEKLY;BYDAY=MO"));
        assert_eq!(e.rdate.len(), 2);
        assert_eq!(e.rdate[0].to_rfc3339(), "2026-05-01T09:00:00+00:00");
        assert_eq!(e.rdate[1].to_rfc3339(), "2026-05-15T09:00:00+00:00");
        assert_eq!(e.exdate.len(), 1);
        assert_eq!(e.exdate[0].to_rfc3339(), "2026-05-04T09:00:00+00:00");
    }

    #[test]
    fn geo_roundtrips_through_parse_and_build() {
        // Standard semicolon-separated form.
        let ics = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
BEGIN:VEVENT\r\n\
UID:geo@example.com\r\n\
SUMMARY:Coffee\r\n\
DTSTART:20260510T100000Z\r\n\
DTEND:20260510T110000Z\r\n\
LOCATION:Café Hartmann\r\n\
GEO:52.520008;13.404954\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";
        let events = parse_ics(ics).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].latitude, Some(52.520008));
        assert_eq!(events[0].longitude, Some(13.404954));

        // Round-trip: build_ics emits the same `GEO:` shape.
        let rebuilt = crate::build_ics(&events[0], None, None);
        assert!(
            rebuilt.contains("GEO:52.520008;13.404954"),
            "expected GEO line, got:\n{rebuilt}"
        );
    }

    #[test]
    fn geo_tolerates_comma_separator_and_rejects_out_of_range() {
        // Some clients emit `lat,lon` despite the spec — accept it.
        assert_eq!(super::parse_geo_pair("52.5,13.4"), Some((52.5, 13.4)));
        // Out-of-range values (bogus) → None.
        assert_eq!(super::parse_geo_pair("999;0"), None);
        assert_eq!(super::parse_geo_pair("0;999"), None);
        assert_eq!(super::parse_geo_pair("not-a-number"), None);
    }

    #[test]
    fn apple_structured_location_falls_back_to_geo_uri() {
        // Real-shape iPhone Calendar event: standard GEO is
        // *absent*, the coordinates live in
        // X-APPLE-STRUCTURED-LOCATION's value.  Without the
        // fallback parser, latitude/longitude would stay None.
        let ics = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
BEGIN:VEVENT\r\n\
UID:apple@example.com\r\n\
SUMMARY:Coffee\r\n\
DTSTART:20260510T100000Z\r\n\
DTEND:20260510T110000Z\r\n\
LOCATION:Café Hartmann\\, Schillerstraße 12\\, 10625 Berlin\r\n\
X-APPLE-STRUCTURED-LOCATION;VALUE=URI;X-APPLE-RADIUS=70;X-TITLE=Café Hartmann:geo:52.520008,13.404954\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";
        let events = parse_ics(ics).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].latitude, Some(52.520008));
        assert_eq!(events[0].longitude, Some(13.404954));
    }

    #[test]
    fn apple_geo_uri_parser_handles_params_and_queries() {
        assert_eq!(
            super::parse_apple_geo_uri("geo:52.520008,13.404954"),
            Some((52.520008, 13.404954))
        );
        assert_eq!(
            super::parse_apple_geo_uri("geo:52.520008,13.404954;u=70"),
            Some((52.520008, 13.404954))
        );
        assert_eq!(
            super::parse_apple_geo_uri("geo:52.520008,13.404954?q=Berlin"),
            Some((52.520008, 13.404954))
        );
        // Missing `geo:` prefix → not our property's shape.
        assert_eq!(super::parse_apple_geo_uri("52.520008,13.404954"), None);
        // Out-of-range → rejected.
        assert_eq!(super::parse_apple_geo_uri("geo:999,0"), None);
    }

    #[test]
    fn standard_geo_wins_over_apple_fallback() {
        // When both forms are present, the RFC 5545 `GEO:`
        // property is canonical and takes precedence — the
        // Apple-specific URI may carry slightly different
        // precision and we want round-trip stability.
        let ics = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
BEGIN:VEVENT\r\n\
UID:both@example.com\r\n\
SUMMARY:Coffee\r\n\
DTSTART:20260510T100000Z\r\n\
DTEND:20260510T110000Z\r\n\
GEO:52.520008;13.404954\r\n\
X-APPLE-STRUCTURED-LOCATION;VALUE=URI:geo:52.500000,13.400000\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";
        let events = parse_ics(ics).unwrap();
        assert_eq!(events[0].latitude, Some(52.520008));
        assert_eq!(events[0].longitude, Some(13.404954));
    }

    #[test]
    fn captures_recurrence_id_override() {
        // An override VEVENT for the April 27 occurrence of a weekly
        // series — same UID as the master, but RECURRENCE-ID set.
        let ics = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
BEGIN:VEVENT\r\n\
UID:weekly@example.com\r\n\
SUMMARY:Moved to 10am\r\n\
DTSTART:20260427T100000Z\r\n\
DTEND:20260427T103000Z\r\n\
RECURRENCE-ID:20260427T090000Z\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";
        let events = parse_ics(ics).unwrap();
        assert_eq!(events.len(), 1);
        let e = &events[0];
        assert!(e.rrule.is_none());
        assert_eq!(
            e.recurrence_id.map(|t| t.to_rfc3339()).as_deref(),
            Some("2026-04-27T09:00:00+00:00")
        );
    }

    #[test]
    fn tzid_resolves_to_utc_via_chrono_tz() {
        // 15:00 America/New_York on 2026-04-20 is UTC-4 (EDT), so
        // expected UTC is 19:00.
        let ics = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
BEGIN:VEVENT\r\n\
UID:ny-mtg@example.com\r\n\
SUMMARY:NY meeting\r\n\
DTSTART;TZID=America/New_York:20260420T150000\r\n\
DTEND;TZID=America/New_York:20260420T160000\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";
        let events = parse_ics(ics).unwrap();
        assert_eq!(events.len(), 1);
        let e = &events[0];
        assert_eq!(e.start.to_rfc3339(), "2026-04-20T19:00:00+00:00");
        assert_eq!(e.end.to_rfc3339(), "2026-04-20T20:00:00+00:00");
    }

    #[test]
    fn unknown_tzid_falls_back_to_utc() {
        let ics = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
BEGIN:VEVENT\r\n\
UID:bogus-tz@example.com\r\n\
SUMMARY:Bad TZ\r\n\
DTSTART;TZID=Mars/Olympus:20260420T150000\r\n\
DTEND;TZID=Mars/Olympus:20260420T160000\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";
        let events = parse_ics(ics).unwrap();
        assert_eq!(events.len(), 1);
        let e = &events[0];
        // Falls back to treating the naive time as UTC.
        assert_eq!(e.start.to_rfc3339(), "2026-04-20T15:00:00+00:00");
    }

    const ALL_DAY: &str = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
BEGIN:VEVENT\r\n\
UID:evt-allday@example.com\r\n\
SUMMARY:Holiday\r\n\
DTSTART;VALUE=DATE:20260501\r\n\
DTEND;VALUE=DATE:20260502\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

    #[test]
    fn parses_all_day_event() {
        let events = parse_ics(ALL_DAY).unwrap();
        assert_eq!(events.len(), 1);
        let e = &events[0];
        // DTSTART=May 1, DTEND=May 2 means a single-day event on May 1
        // (DTEND is exclusive). Start = UTC midnight of May 1, end snaps
        // to 23:59:59 on the *last covered day* (May 1), not on DTEND.
        assert_eq!(e.start.to_rfc3339(), "2026-05-01T00:00:00+00:00");
        assert_eq!(e.end.to_rfc3339(), "2026-05-01T23:59:59+00:00");
    }

    const WITH_DURATION: &str = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
BEGIN:VEVENT\r\n\
UID:evt-dur@example.com\r\n\
SUMMARY:Long meeting\r\n\
DTSTART:20260420T140000Z\r\n\
DURATION:PT1H30M\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

    #[test]
    fn parses_multi_day_all_day_event() {
        // A three-day all-day event (May 1, 2, 3) is written in iCal
        // as DTSTART=May 1 / DTEND=May 4 (DTEND exclusive). Inclusive
        // end should land at May 3 23:59:59.
        let ics = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
BEGIN:VEVENT\r\n\
UID:evt-multiday@example.com\r\n\
SUMMARY:Conference\r\n\
DTSTART;VALUE=DATE:20260501\r\n\
DTEND;VALUE=DATE:20260504\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";
        let events = parse_ics(ics).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].start.to_rfc3339(), "2026-05-01T00:00:00+00:00");
        assert_eq!(events[0].end.to_rfc3339(), "2026-05-03T23:59:59+00:00");
    }

    #[test]
    fn dtstart_plus_duration() {
        let events = parse_ics(WITH_DURATION).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].end.to_rfc3339(), "2026-04-20T15:30:00+00:00");
    }

    #[test]
    fn skips_vevent_without_uid() {
        let ics = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
BEGIN:VEVENT\r\n\
SUMMARY:No UID\r\n\
DTSTART:20260420T090000Z\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";
        let events = parse_ics(ics).unwrap();
        assert_eq!(events.len(), 0);
    }

    #[test]
    fn duration_parser_handles_common_shapes() {
        assert_eq!(parse_duration("PT1H"), Some(Duration::hours(1)));
        assert_eq!(parse_duration("PT30M"), Some(Duration::minutes(30)));
        assert_eq!(parse_duration("PT1H30M"), Some(Duration::minutes(90)));
        assert_eq!(parse_duration("P1D"), Some(Duration::days(1)));
        assert_eq!(parse_duration("P1W"), Some(Duration::days(7)));
        assert_eq!(parse_duration("-PT15M"), Some(Duration::minutes(-15)));
    }

    fn berlin_series() -> Vec<CalendarEvent> {
        let at = |text: &str| text.parse::<DateTime<Utc>>().unwrap();
        let master = parse_ics(SIMPLE_UTC).unwrap().remove(0);
        let master = CalendarEvent {
            // 09:00 in Berlin, before and after the clocks change.
            start: at("2024-03-04T08:00:00Z"),
            end: at("2024-03-04T09:00:00Z"),
            rrule: Some("FREQ=WEEKLY;COUNT=10".into()),
            exdate: vec![at("2024-03-11T08:00:00Z"), at("2024-04-08T07:00:00Z")],
            ..master
        };
        let moved = CalendarEvent {
            start: at("2024-04-16T12:00:00Z"),
            end: at("2024-04-16T13:00:00Z"),
            recurrence_id: Some(at("2024-04-15T07:00:00Z")),
            rrule: None,
            exdate: vec![],
            ..master.clone()
        };
        vec![master, moved]
    }

    #[test]
    fn a_series_keeps_its_local_time_and_exceptions() {
        let events = berlin_series();
        let ics = build_ics_series(&Series {
            events: &events,
            zone: Some(chrono_tz::Europe::Berlin),
            private: true,
        });
        let text = ics.replace("\r\n ", "");
        for line in [
            "DTSTART;TZID=Europe/Berlin:20240304T090000",
            "EXDATE;TZID=Europe/Berlin:20240311T090000,20240408T090000",
            "RECURRENCE-ID;TZID=Europe/Berlin:20240415T090000",
            "RRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU",
            "RRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU",
            "DTSTART:20241027T030000",
            "CLASS:PRIVATE",
        ] {
            assert!(text.lines().any(|l| l == line), "{line} not in\n{text}");
        }
        let read = parse_ics(&ics).unwrap();
        assert_eq!(read.len(), 2);
        for (read, wrote) in read.iter().zip(&events) {
            assert_eq!((read.start, read.end), (wrote.start, wrote.end));
            assert_eq!(read.exdate, wrote.exdate);
            assert_eq!(read.recurrence_id, wrote.recurrence_id);
        }
    }

    #[test]
    fn describes_time_zones() {
        let describe = |zone| {
            let mut lines = Vec::new();
            push_vtimezone(&mut lines, zone, 2024);
            lines.join("\n")
        };
        let new_york = describe(chrono_tz::America::New_York);
        assert!(new_york.contains("BYMONTH=3;BYDAY=2SU\nTZOFFSETFROM:-0500\nTZOFFSETTO:-0400"));
        assert!(new_york.contains("DTSTART:20241103T020000"));
        let sydney = describe(chrono_tz::Australia::Sydney);
        assert!(sydney.contains("BEGIN:STANDARD\nDTSTART:20240407T030000"));
        assert!(describe(chrono_tz::Asia::Kolkata).contains("TZOFFSETTO:+0530"));
    }

    #[test]
    fn exceptions_of_an_all_day_series_are_dates() {
        let mut event = parse_ics(ALL_DAY).unwrap().remove(0);
        event.rrule = Some("FREQ=DAILY".into());
        event.exdate = vec![event.start + Duration::days(1)];
        let ics = build_ics(&event, None, None);
        assert!(ics.contains("EXDATE;VALUE=DATE:"), "{ics}");
        assert_eq!(parse_ics(&ics).unwrap()[0].exdate, event.exdate);
    }

    fn event(lines: &str) -> CalendarEvent {
        let ics = format!(
            "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:1\r\n{lines}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
        );
        parse_ics(&ics).unwrap().remove(0)
    }

    #[test]
    fn reads_durations() {
        for (text, seconds) in [
            ("PT15M", 900),
            ("PT1H30M", 5400),
            ("P1DT2H", 93_600),
            ("P2W", 1_209_600),
            ("-PT05M", -300),
            ("PT00H30M", 1800),
            ("P0D", 0),
        ] {
            assert_eq!(
                parse_duration(text),
                Duration::try_seconds(seconds),
                "{text}"
            );
        }
        for bad in [
            "",
            "15M",
            "PT",
            "PT5",
            "P5ä",
            "PT5M3",
            "P1H",
            "PTT1H",
            "P9223372036854775807D",
            "PT9223372036854775807S",
        ] {
            let read = parse_duration(bad);
            assert!(read.is_none() || bad == "PT", "{bad}: {read:?}");
        }
    }

    #[test]
    fn damaged_times_do_not_crash() {
        let start = event("DTSTART:20260105T100000Z\r\nDURATION:P99999999999D").start;
        for lines in [
            "DTSTART:20260105T100000Z\r\nDTEND:20260105T090000Z",
            "DTSTART:20260105T100000Z\r\nDTEND:20260105T100000Z",
            "DTSTART:20260105T100000Z\r\nDURATION:-PT5M",
        ] {
            let event = event(lines);
            assert_eq!((event.start, event.end), (start, start), "{lines}");
        }
        for start in ["99991231T235959", "00000101T000000", "+2621420101T000000"] {
            let ics = format!(
                "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:1\r\nDTSTART;TZID=Asia/Tokyo:{start}\r\n\
                 DURATION:P9999W\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
            );
            assert!(parse_ics(&ics).unwrap().is_empty());
        }
    }

    #[test]
    fn a_day_that_ends_on_itself_is_one_day() {
        let day = event("DTSTART;VALUE=DATE:20260105\r\nDTEND;VALUE=DATE:20260105");
        assert!(is_all_day_window(day.start, day.end));
        assert_eq!(day.end.date_naive(), day.start.date_naive());
    }

    #[test]
    fn knows_the_zone_names_of_windows() {
        let event = event("DTSTART;TZID=\"W. Europe Standard Time\":20260105T100000");
        assert_eq!(event.start.to_rfc3339(), "2026-01-05T09:00:00+00:00");
    }

    #[test]
    fn one_bad_line_does_not_cost_the_calendar() {
        let event = event("DTSTART:20260105T100000Z\r\nwhat is this\r\nSUMMARY:Team \r\n lunch");
        assert_eq!(event.summary, "Team lunch");
        assert!(parse_ics("<html>").is_err());
        assert!(parse_ics("").unwrap().is_empty());
    }
}
