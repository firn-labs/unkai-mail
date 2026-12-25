//! RFC 5545 recurrence expansion.
//!
//! Issue #47 slice 4. The sync/store pipeline caches the VEVENT master
//! plus any `RECURRENCE-ID` overrides as separate rows. To actually
//! *render* a calendar, we need concrete occurrences over the visible
//! window: expand the master's `RRULE`, splice in `RDATE` extras, drop
//! `EXDATE` cancellations, and swap in overrides for any instance that
//! was modified server-side.
//!
//! # Why the `rrule` crate
//!
//! Recurrence looks simple until it isn't — UNTIL with TZID, BYDAY
//! combined with COUNT, DST shifts that slide a 09:00 meeting forward
//! or backward an hour, yearly BYMONTHDAY=-1 for "last day of the
//! month"… the RFC has a lot of corners. `rrule` is a pure-Rust
//! implementation that passes the upstream RFC test corpus, so we let
//! it do the heavy lifting and keep this module to orchestration.
//!
//! # Override + EXDATE semantics
//!
//! - An override's `recurrence_id` names the *original* occurrence it
//!   replaces, so the rule doesn't produce that one.  It is irrelevant
//!   whether the server also put it into the master's `EXDATE`.
//! - The override itself counts with its own times: one that was moved
//!   into the window is shown, one that was moved out isn't.
//!
//! # Limits
//!
//! Rules come from other people's invitations too, and `FREQ=SECONDLY`
//! never ends.  We stop at the end of the window, after [`MAX_STEPS`]
//! occurrences of the series or [`MAX_SHOWN`] in the window.
//!
//! # Failure mode
//!
//! A malformed RRULE (rare but possible with home-grown calendar
//! servers) would otherwise blank out an entire calendar view. We
//! log at `warn` and fall back to rendering the master as a single
//! event so the panel remains useful. The bad series is visible; the
//! others aren't affected.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use rrule::{RRuleError, RRuleSet};
use tracing::warn;

use unkai_core::models::CalendarEvent;

use crate::time_zone;

/// Occurrences to go through before the window.  Enough for ten years
/// of an hourly event.
const MAX_STEPS: usize = 100_000;

/// Occurrences to show.  Enough for a year of an hourly event.
const MAX_SHOWN: usize = 10_000;

/// Expand one recurring master into concrete occurrences inside
/// `[range_start, range_end)`.
///
/// `overrides` must be the RECURRENCE-ID overrides that correspond to
/// this master (same UID + calendar). Pass an empty slice for events
/// that have none. The caller is responsible for grouping — this
/// function doesn't check UID equality.
///
/// `tzid` is the zone the series was written in.  It decides when a
/// 09:00 meeting happens after the clocks change.  `None` for UTC and
/// for all-day events.
///
/// Returns a ready-to-render `Vec<CalendarEvent>`. Each synthesized
/// occurrence gets a stable composite id (`{master.id}::occ::{epoch}`)
/// so Svelte keyed-each loops can tell them apart.
pub fn expand_event(
    master: &CalendarEvent,
    overrides: &[&CalendarEvent],
    tzid: Option<&str>,
    range_start: DateTime<Utc>,
    range_end: DateTime<Utc>,
) -> Vec<CalendarEvent> {
    let is_visible = |event: &CalendarEvent| event.end >= range_start && event.start < range_end;
    if master.rrule.is_none() && master.rdate.is_empty() {
        return Some(master)
            .filter(|event| is_visible(event))
            .cloned()
            .into_iter()
            .collect();
    }

    let starts = match starts(master, tzid) {
        Ok(starts) => starts,
        Err(err) => {
            warn!(
                event_id = %master.id,
                error = %err,
                "RRULE parse failed; falling back to master only"
            );
            let events = [master].into_iter().chain(overrides.iter().copied());
            return events.filter(|event| is_visible(event)).cloned().collect();
        }
    };

    // By second, because that's what the database keeps.
    let replaced: HashSet<i64> = overrides
        .iter()
        .filter_map(|event| Some(event.recurrence_id?.timestamp()))
        .collect();
    let duration = (master.end - master.start).max(Duration::zero());
    let mut out: Vec<CalendarEvent> = overrides
        .iter()
        .filter(|event| is_visible(event))
        .map(|event| (*event).clone())
        .collect();

    for (step, start) in starts.enumerate() {
        if start >= range_end {
            break;
        }
        if step + 1 >= MAX_STEPS || out.len() >= MAX_SHOWN {
            warn!(event_id = %master.id, "a series has too many occurrences to show them all");
            break;
        }
        let Some(end) = start.checked_add_signed(duration) else {
            break;
        };
        if end < range_start || replaced.contains(&start.timestamp()) {
            continue;
        }
        // The recurrence fields are cleared so the UI never sees an
        // occurrence pretending to be a series itself.
        out.push(CalendarEvent {
            id: format!("{}::occ::{}", master.id, start.timestamp()),
            start,
            end,
            rrule: None,
            rdate: Vec::new(),
            exdate: Vec::new(),
            recurrence_id: Some(start),
            ..master.clone()
        });
    }
    out.sort_by_key(|event| event.start);
    out
}

/// When the occurrences of a series start, in order and at most
/// [`MAX_STEPS`] of them.  Changed ones count with their original time.
pub(crate) fn starts(
    master: &CalendarEvent,
    tzid: Option<&str>,
) -> Result<impl Iterator<Item = DateTime<Utc>> + use<>, RRuleError> {
    let zone = tzid.and_then(time_zone::find);
    let set: RRuleSet = build_ical_text(master, zone).parse()?;
    // A rule that never matches would otherwise be searched forever.
    let starts = set.limit().into_iter().take(MAX_STEPS);
    Ok(starts.map(|start| start.with_timezone(&Utc)))
}

/// Everything the calendar shows between two times: single events, and
/// the occurrences of recurring ones.
///
/// An override belongs to the master whose ID is the first part of its
/// own.  `time_zones` has the zones of the masters that have one.
pub fn expand_events(
    singletons: Vec<CalendarEvent>,
    masters: &[CalendarEvent],
    overrides: &[CalendarEvent],
    time_zones: &HashMap<String, String>,
    range_start: DateTime<Utc>,
    range_end: DateTime<Utc>,
) -> Vec<CalendarEvent> {
    let mut by_master: HashMap<&str, Vec<&CalendarEvent>> = HashMap::new();
    for event in overrides {
        if let Some((master, _)) = event.id.rsplit_once("::") {
            by_master.entry(master).or_default().push(event);
        }
    }
    let mut out = singletons;
    for master in masters {
        let id = master.id.as_str();
        out.extend(expand_event(
            master,
            by_master.get(id).map_or(&[], Vec::as_slice),
            time_zones.get(id).map(String::as_str),
            range_start,
            range_end,
        ));
    }
    out
}

/// Build the minimal iCalendar text `RRuleSet::from_str` expects.
///
/// With a zone the rule is applied to local times, so occurrences and
/// exceptions on both sides of a clock change line up.
fn build_ical_text(master: &CalendarEvent, zone: Option<chrono_tz::Tz>) -> String {
    let time = |name: &str, times: &[DateTime<Utc>]| {
        let param = zone.map_or(String::new(), |z| format!(";TZID={}", z.name()));
        let values: Vec<String> = times
            .iter()
            .map(|t| match zone {
                Some(zone) => t.with_timezone(&zone).format("%Y%m%dT%H%M%S").to_string(),
                None => fmt_ical_utc(*t),
            })
            .collect();
        format!("{name}{param}:{}\n", values.join(","))
    };
    let mut s = time("DTSTART", &[master.start]);
    if let Some(rule) = &master.rrule {
        s.push_str("RRULE:");
        s.push_str(&normalise_rrule(rule, zone));
        s.push('\n');
    }
    let mut extra = master.rdate.clone();
    // Without a rule the crate would leave out the first occurrence.
    if master.rrule.is_none() && !extra.contains(&master.start) {
        extra.push(master.start);
    }
    if !extra.is_empty() {
        s.push_str(&time("RDATE", &extra));
    }
    if !master.exdate.is_empty() {
        s.push_str(&time("EXDATE", &master.exdate));
    }
    s
}

fn fmt_ical_utc(dt: DateTime<Utc>) -> String {
    dt.format("%Y%m%dT%H%M%SZ").to_string()
}

/// Pre-flight fix-up for RRULE strings before we hand them to the
/// `rrule` crate.
///
/// Three real-world quirks motivate this:
///
/// - **UNTIL without `Z`.** Nextcloud's auto-generated birthday
///   calendar (`contact-birthdays`) emits rules like
///   `FREQ=YEARLY;UNTIL=20261231T235959`. We render `DTSTART` in UTC
///   (it's stored that way in the cache), and the strict RFC 5545
///   reading is that `UNTIL` must match `DTSTART`'s form. The crate
///   refuses, which would blank out every contact's birthday. So we
///   turn any bare date-time `UNTIL`, a local time of the series, into
///   UTC.
///
/// - **Date-only UNTIL against UTC DTSTART.** Same birthday calendar,
///   different shape — `FREQ=YEARLY;UNTIL=20261231`. The `rrule`
///   crate reads a bare 8-char date as floating-local, then refuses
///   it because our DTSTART is UTC ("Allowed timezones for UNTIL with
///   the given start date timezone are: ["UTC"]"). We expand the date
///   to its last second in the zone of the series.
///
/// - **Case mangling.** Some servers echo lowercase parameter names
///   (`until=…`). We normalise the parameter name while we're here so
///   the UNTIL fix-up catches both cases.
fn normalise_rrule(rule: &str, zone: Option<chrono_tz::Tz>) -> String {
    let end_of_day = NaiveTime::from_hms_opt(23, 59, 59).expect("a valid time");
    let read = |value: &str| {
        let day = NaiveDate::parse_from_str(value, "%Y%m%d");
        NaiveDateTime::parse_from_str(value, "%Y%m%dT%H%M%S")
            .or(day.map(|day| day.and_time(end_of_day)))
            .ok()
            .filter(|_| matches!(value.len(), 8 | 15))
    };
    rule.split(';')
        .map(|part| {
            let (name, value) = match part.split_once('=') {
                Some(pair) => pair,
                None => return part.to_string(),
            };
            if !name.eq_ignore_ascii_case("UNTIL") {
                return part.to_string();
            }
            if let Some(until) = read(value) {
                let until = zone.map_or(until.and_utc(), |zone| time_zone::to_utc(until, zone));
                return format!("UNTIL={}", fmt_ical_utc(until));
            }
            part.to_string()
        })
        .collect::<Vec<_>>()
        .join(";")
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn master(
        id: &str,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
        rrule: Option<&str>,
    ) -> CalendarEvent {
        CalendarEvent {
            id: id.into(),
            summary: "Weekly Sync".into(),
            description: None,
            start,
            end,
            location: None,
            rrule: rrule.map(str::to_string),
            rdate: vec![],
            exdate: vec![],
            recurrence_id: None,
            url: None,
            transparency: None,
            attendees: vec![],
            reminders: vec![],
            latitude: None,
            longitude: None,
        }
    }

    #[test]
    fn non_recurring_in_window_returns_master() {
        let s = Utc.with_ymd_and_hms(2026, 5, 1, 9, 0, 0).unwrap();
        let e = Utc.with_ymd_and_hms(2026, 5, 1, 10, 0, 0).unwrap();
        let m = master("m1", s, e, None);
        let out = expand_event(
            &m,
            &[],
            None,
            Utc.with_ymd_and_hms(2026, 5, 1, 0, 0, 0).unwrap(),
            Utc.with_ymd_and_hms(2026, 5, 2, 0, 0, 0).unwrap(),
        );
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].id, "m1");
    }

    #[test]
    fn non_recurring_outside_window_is_dropped() {
        let s = Utc.with_ymd_and_hms(2026, 5, 1, 9, 0, 0).unwrap();
        let e = Utc.with_ymd_and_hms(2026, 5, 1, 10, 0, 0).unwrap();
        let m = master("m1", s, e, None);
        let out = expand_event(
            &m,
            &[],
            None,
            Utc.with_ymd_and_hms(2026, 6, 1, 0, 0, 0).unwrap(),
            Utc.with_ymd_and_hms(2026, 6, 2, 0, 0, 0).unwrap(),
        );
        assert!(out.is_empty());
    }

    #[test]
    fn weekly_rrule_expands_to_four_occurrences() {
        // Start Mon 2026-05-04 09:00 UTC, weekly, 4 weeks ahead.
        let s = Utc.with_ymd_and_hms(2026, 5, 4, 9, 0, 0).unwrap();
        let e = Utc.with_ymd_and_hms(2026, 5, 4, 10, 0, 0).unwrap();
        let m = master("cal1::weekly", s, e, Some("FREQ=WEEKLY;COUNT=10"));
        let out = expand_event(
            &m,
            &[],
            None,
            s,
            Utc.with_ymd_and_hms(2026, 6, 1, 0, 0, 0).unwrap(),
        );
        // 2026-05-04, 05-11, 05-18, 05-25 → 4 instances in May.
        assert_eq!(out.len(), 4);
        assert!(
            out[0]
                .start
                .date_naive()
                .to_string()
                .starts_with("2026-05-04")
        );
        assert!(
            out[3]
                .start
                .date_naive()
                .to_string()
                .starts_with("2026-05-25")
        );
        // Each synthesised instance preserves duration.
        for inst in &out {
            assert_eq!(inst.end - inst.start, chrono::Duration::hours(1));
            assert!(inst.rrule.is_none(), "occurrence must not carry RRULE");
            assert!(
                inst.recurrence_id.is_some(),
                "occurrence sets recurrence_id"
            );
        }
        // Distinct ids so the UI's keyed each doesn't dedupe.
        let ids: std::collections::HashSet<&str> = out.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids.len(), 4);
    }

    #[test]
    fn exdate_removes_occurrence() {
        let s = Utc.with_ymd_and_hms(2026, 5, 4, 9, 0, 0).unwrap();
        let e = Utc.with_ymd_and_hms(2026, 5, 4, 10, 0, 0).unwrap();
        let mut m = master("cal1::weekly", s, e, Some("FREQ=WEEKLY;COUNT=4"));
        // Cancel the second instance.
        m.exdate = vec![Utc.with_ymd_and_hms(2026, 5, 11, 9, 0, 0).unwrap()];
        let out = expand_event(
            &m,
            &[],
            None,
            s,
            Utc.with_ymd_and_hms(2026, 7, 1, 0, 0, 0).unwrap(),
        );
        assert_eq!(out.len(), 3);
        assert!(
            !out.iter()
                .any(|ev| ev.start == Utc.with_ymd_and_hms(2026, 5, 11, 9, 0, 0).unwrap()),
            "cancelled instance must not appear"
        );
    }

    #[test]
    fn override_replaces_matching_occurrence() {
        let s = Utc.with_ymd_and_hms(2026, 5, 4, 9, 0, 0).unwrap();
        let e = Utc.with_ymd_and_hms(2026, 5, 4, 10, 0, 0).unwrap();
        let m = master("cal1::weekly", s, e, Some("FREQ=WEEKLY;COUNT=3"));

        let rid = Utc.with_ymd_and_hms(2026, 5, 11, 9, 0, 0).unwrap();
        let ov = CalendarEvent {
            id: format!("cal1::weekly::{}", rid.timestamp()),
            summary: "Weekly Sync (moved)".into(),
            description: None,
            start: Utc.with_ymd_and_hms(2026, 5, 11, 14, 0, 0).unwrap(),
            end: Utc.with_ymd_and_hms(2026, 5, 11, 15, 0, 0).unwrap(),
            location: Some("Room 2".into()),
            rrule: None,
            rdate: vec![],
            exdate: vec![],
            recurrence_id: Some(rid),
            url: None,
            transparency: None,
            attendees: vec![],
            reminders: vec![],
            latitude: None,
            longitude: None,
        };

        let out = expand_event(
            &m,
            &[&ov],
            None,
            s,
            Utc.with_ymd_and_hms(2026, 7, 1, 0, 0, 0).unwrap(),
        );
        assert_eq!(out.len(), 3);
        let moved = out
            .iter()
            .find(|ev| ev.summary == "Weekly Sync (moved)")
            .expect("override instance present");
        assert_eq!(moved.location.as_deref(), Some("Room 2"));
        assert_eq!(
            moved.start,
            Utc.with_ymd_and_hms(2026, 5, 11, 14, 0, 0).unwrap()
        );
    }

    #[test]
    fn override_moved_out_of_window_is_dropped() {
        let s = Utc.with_ymd_and_hms(2026, 5, 4, 9, 0, 0).unwrap();
        let e = Utc.with_ymd_and_hms(2026, 5, 4, 10, 0, 0).unwrap();
        let m = master("cal1::weekly", s, e, Some("FREQ=WEEKLY;COUNT=3"));

        let rid = Utc.with_ymd_and_hms(2026, 5, 11, 9, 0, 0).unwrap();
        let ov = CalendarEvent {
            id: format!("cal1::weekly::{}", rid.timestamp()),
            summary: "Moved far into the future".into(),
            description: None,
            // Moved entirely out of our query window.
            start: Utc.with_ymd_and_hms(2026, 9, 1, 9, 0, 0).unwrap(),
            end: Utc.with_ymd_and_hms(2026, 9, 1, 10, 0, 0).unwrap(),
            location: None,
            rrule: None,
            rdate: vec![],
            exdate: vec![],
            recurrence_id: Some(rid),
            url: None,
            transparency: None,
            attendees: vec![],
            reminders: vec![],
            latitude: None,
            longitude: None,
        };

        // Window only covers May.
        let out = expand_event(
            &m,
            &[&ov],
            None,
            s,
            Utc.with_ymd_and_hms(2026, 6, 1, 0, 0, 0).unwrap(),
        );
        // We should see occurrences for 05-04 and 05-18, but NOT the
        // override that was pushed to September.
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|e| e.summary != "Moved far into the future"));
    }

    #[test]
    fn window_bound_is_half_open_on_upper_edge() {
        let s = Utc.with_ymd_and_hms(2026, 5, 4, 9, 0, 0).unwrap();
        let e = Utc.with_ymd_and_hms(2026, 5, 4, 10, 0, 0).unwrap();
        let m = master("cal1::weekly", s, e, Some("FREQ=WEEKLY;COUNT=10"));
        // End the window exactly on the 2nd occurrence — it must be
        // excluded (half-open `[start, end)`).
        let end = Utc.with_ymd_and_hms(2026, 5, 11, 9, 0, 0).unwrap();
        let out = expand_event(&m, &[], None, s, end);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].start, s);
    }

    #[test]
    fn rdate_adds_extra_occurrence() {
        let s = Utc.with_ymd_and_hms(2026, 5, 4, 9, 0, 0).unwrap();
        let e = Utc.with_ymd_and_hms(2026, 5, 4, 10, 0, 0).unwrap();
        let mut m = master("cal1::weekly", s, e, Some("FREQ=WEEKLY;COUNT=2"));
        // Splice an ad-hoc one-off extra occurrence on the Friday.
        m.rdate = vec![Utc.with_ymd_and_hms(2026, 5, 15, 9, 0, 0).unwrap()];
        let out = expand_event(
            &m,
            &[],
            None,
            s,
            Utc.with_ymd_and_hms(2026, 6, 1, 0, 0, 0).unwrap(),
        );
        // Two RRULE instances + one RDATE extra.
        assert_eq!(out.len(), 3);
        assert!(
            out.iter()
                .any(|ev| ev.start == Utc.with_ymd_and_hms(2026, 5, 15, 9, 0, 0).unwrap()),
            "RDATE extra must appear"
        );
    }

    #[test]
    fn normalises_until_without_z_to_utc() {
        // Regression for the Nextcloud contact-birthdays feed: UNTIL
        // without a Z suffix, DTSTART in UTC. Before the fix-up the
        // rrule crate rejected this with "The value of `DTSTART` was
        // specified in UTC timezone, but `UNTIL` was specified in
        // timezone Local".
        assert_eq!(
            normalise_rrule("FREQ=YEARLY;UNTIL=20261231T235959", None),
            "FREQ=YEARLY;UNTIL=20261231T235959Z"
        );
        // Already UTC → untouched.
        assert_eq!(
            normalise_rrule("FREQ=YEARLY;UNTIL=20261231T235959Z", None),
            "FREQ=YEARLY;UNTIL=20261231T235959Z"
        );
        // Lowercase parameter name still matched.
        assert_eq!(
            normalise_rrule("freq=YEARLY;until=20261231T235959", None),
            "freq=YEARLY;UNTIL=20261231T235959Z"
        );
        // Date-only UNTIL is promoted to end-of-day UTC so the UNTIL
        // form matches the UTC DTSTART we always emit (Nextcloud's
        // contact-birthdays calendar emits this shape and would
        // otherwise be rejected by the rrule crate's TZ matching).
        assert_eq!(
            normalise_rrule("FREQ=YEARLY;UNTIL=20261231", None),
            "FREQ=YEARLY;UNTIL=20261231T235959Z"
        );
        // Unrelated parts preserved verbatim.
        assert_eq!(
            normalise_rrule("FREQ=WEEKLY;COUNT=10;BYDAY=MO,WE,FR", None),
            "FREQ=WEEKLY;COUNT=10;BYDAY=MO,WE,FR"
        );
    }

    #[test]
    fn yearly_birthday_rrule_with_until_without_z_expands() {
        // End-to-end regression: a YEARLY birthday with UNTIL missing
        // the Z suffix used to blank out. After normalisation we
        // expect one instance per year in the window.
        let start = Utc.with_ymd_and_hms(2024, 6, 15, 0, 0, 0).unwrap();
        let end = Utc.with_ymd_and_hms(2024, 6, 15, 23, 59, 59).unwrap();
        let m = master(
            "birthdays::nick",
            start,
            end,
            Some("FREQ=YEARLY;UNTIL=20301231T235959"),
        );
        let out = expand_event(
            &m,
            &[],
            None,
            Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap(),
            Utc.with_ymd_and_hms(2028, 1, 1, 0, 0, 0).unwrap(),
        );
        // 2024, 2025, 2026, 2027 → 4 birthdays inside the window.
        assert_eq!(out.len(), 4);
    }

    #[test]
    fn yearly_birthday_rrule_with_date_only_until_expands() {
        // Same regression as the date-time case, different shape:
        // Nextcloud's contact-birthdays sometimes emits an 8-char
        // YYYYMMDD UNTIL.  The rrule crate refused this against a
        // UTC DTSTART before we promoted UNTIL to end-of-day UTC.
        let start = Utc.with_ymd_and_hms(2024, 6, 15, 0, 0, 0).unwrap();
        let end = Utc.with_ymd_and_hms(2024, 6, 15, 23, 59, 59).unwrap();
        let m = master(
            "birthdays::nick",
            start,
            end,
            Some("FREQ=YEARLY;UNTIL=20301231"),
        );
        let out = expand_event(
            &m,
            &[],
            None,
            Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap(),
            Utc.with_ymd_and_hms(2028, 1, 1, 0, 0, 0).unwrap(),
        );
        assert_eq!(out.len(), 4);
    }

    #[test]
    fn malformed_rrule_falls_back_to_master() {
        let s = Utc.with_ymd_and_hms(2026, 5, 4, 9, 0, 0).unwrap();
        let e = Utc.with_ymd_and_hms(2026, 5, 4, 10, 0, 0).unwrap();
        // Intentionally bogus.
        let m = master("cal1::broken", s, e, Some("THIS_IS_NOT_A_RRULE"));
        let out = expand_event(
            &m,
            &[],
            None,
            s,
            Utc.with_ymd_and_hms(2026, 7, 1, 0, 0, 0).unwrap(),
        );
        // Single-event fallback — panel stays useful even with a bad
        // series.
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].id, "cal1::broken");
    }

    #[test]
    fn a_series_stays_at_its_local_time_when_the_clocks_change() {
        let at = |text: &str| text.parse::<DateTime<Utc>>().unwrap();
        // 09:00 in Berlin, where summer starts on 2024-03-31.
        let mut m = master(
            "cal::weekly",
            at("2024-03-18T08:00:00Z"),
            at("2024-03-18T09:00:00Z"),
            Some("FREQ=WEEKLY;UNTIL=20240422T070000Z"),
        );
        m.exdate = vec![at("2024-04-08T07:00:00Z")];
        let mut moved = m.clone();
        moved.id = "cal::weekly::1".into();
        moved.recurrence_id = Some(at("2024-04-15T07:00:00Z"));
        moved.start = at("2024-04-16T12:00:00Z");
        moved.end = at("2024-04-16T13:00:00Z");
        let zones = HashMap::from([("cal::weekly".to_string(), "Europe/Berlin".to_string())]);
        let starts = |zones: &HashMap<String, String>| -> Vec<_> {
            expand_events(
                vec![],
                std::slice::from_ref(&m),
                std::slice::from_ref(&moved),
                zones,
                at("2024-03-01T00:00:00Z"),
                at("2024-05-01T00:00:00Z"),
            )
            .iter()
            .map(|e| e.start.format("%m-%d %H").to_string())
            .collect()
        };
        assert_eq!(
            starts(&zones),
            ["03-18 08", "03-25 08", "04-01 07", "04-16 12", "04-22 07"]
        );
        // An unknown zone must not lose the series.
        let unknown = HashMap::from([("cal::weekly".to_string(), "Mars".to_string())]);
        assert_eq!(starts(&unknown)[0], "03-18 08");
    }

    fn at(time: &str) -> DateTime<Utc> {
        time.parse().unwrap()
    }

    fn starts(events: &[CalendarEvent]) -> Vec<String> {
        let mut starts: Vec<_> = events
            .iter()
            .map(|e| e.start.format("%m-%d %H:%M").to_string())
            .collect();
        starts.sort();
        starts
    }

    #[test]
    fn a_rule_without_end_does_not_hang() {
        let (from, to) = (at("2026-06-01T00:00:00Z"), at("2026-07-01T00:00:00Z"));
        for (start, rule) in [
            ("1990-01-01T00:00:00Z", "FREQ=SECONDLY"),
            ("2026-06-01T00:00:00Z", "FREQ=SECONDLY"),
            (
                "2026-01-01T00:00:00Z",
                "FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=30",
            ),
            ("2026-01-01T00:00:00Z", "FREQ=DAILY;INTERVAL=65535"),
        ] {
            let started = std::time::Instant::now();
            let event = master("x", at(start), at(start), Some(rule));
            assert!(expand_event(&event, &[], None, from, to).len() <= MAX_SHOWN);
            assert!(started.elapsed().as_secs() < 20, "{start} {rule}");
        }
    }

    #[test]
    fn shows_an_occurrence_that_already_began() {
        let trip = master(
            "trip",
            at("2026-06-05T12:00:00Z"),
            at("2026-06-08T12:00:00Z"),
            Some("FREQ=WEEKLY"),
        );
        let (from, to) = (at("2026-06-14T00:00:00Z"), at("2026-06-15T00:00:00Z"));
        assert_eq!(
            starts(&expand_event(&trip, &[], None, from, to)),
            ["06-12 12:00"]
        );
    }

    #[test]
    fn a_moved_occurrence_shows_where_it_is_now() {
        let mut weekly = master(
            "w",
            at("2026-06-01T10:00:00Z"),
            at("2026-06-01T11:00:00Z"),
            Some("FREQ=WEEKLY"),
        );
        // Moved from the 15th to the 3rd. Some servers list it as excluded.
        weekly.exdate = vec![at("2026-06-15T10:00:00Z")];
        let mut moved = master(
            "w",
            at("2026-06-03T10:00:00Z"),
            at("2026-06-03T11:00:00Z"),
            None,
        );
        moved.recurrence_id = Some(at("2026-06-15T10:00:00Z"));
        let show = |from, to| starts(&expand_event(&weekly, &[&moved], None, at(from), at(to)));
        assert_eq!(
            show("2026-06-01T00:00:00Z", "2026-06-08T00:00:00Z"),
            ["06-01 10:00", "06-03 10:00"]
        );
        assert!(show("2026-06-15T00:00:00Z", "2026-06-16T00:00:00Z").is_empty());
    }

    #[test]
    fn the_last_day_ends_in_the_zone_of_the_series() {
        // 18:00 in Los Angeles is the next day in UTC.
        let daily = master(
            "d",
            at("2026-06-02T01:00:00Z"),
            at("2026-06-02T02:00:00Z"),
            Some("FREQ=DAILY;UNTIL=20260603"),
        );
        for zone in ["America/Los_Angeles", "Pacific Standard Time"] {
            let (from, to) = (at("2026-06-01T00:00:00Z"), at("2026-07-01T00:00:00Z"));
            assert_eq!(expand_event(&daily, &[], Some(zone), from, to).len(), 3);
        }
    }

    #[test]
    fn listed_dates_include_the_first() {
        let (start, end) = (at("2026-06-02T10:00:00Z"), at("2026-06-02T11:00:00Z"));
        let mut event = master("d", start, end, None);
        let (from, to) = (at("2026-06-01T00:00:00Z"), at("2026-07-01T00:00:00Z"));
        event.rdate = vec![at("2026-06-05T10:00:00Z")];
        for _ in 0..2 {
            let shown = expand_event(&event, &[], None, from, to);
            assert_eq!(starts(&shown), ["06-02 10:00", "06-05 10:00"]);
            // Some programs list it as well.
            event.rdate.push(start);
        }
    }
}
