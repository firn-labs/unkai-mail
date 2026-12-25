use super::*;
use crate::{expand_events, parse_ics};
use std::collections::HashMap;

const ME: &str = "me@example.com";

/// 10:00 in Berlin every Monday, where summer starts on 2026-03-29.  The
/// 16th is deleted and the 23rd is in the afternoon.
const WEEKLY: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n\
    BEGIN:VTIMEZONE\r\nTZID:Europe/Berlin\r\nEND:VTIMEZONE\r\n\
    BEGIN:VEVENT\r\nUID:s1\r\nDTSTART;TZID=Europe/Berlin:20260309T100000\r\n\
    DTEND;TZID=Europe/Berlin:20260309T110000\r\nRRULE:FREQ=WEEKLY;BYDAY=MO;COUNT=6\r\n\
    EXDATE;TZID=Europe/Berlin:20260316T100000\r\nSUMMARY:Weekly\r\nX-COLOR:red\r\n\
    BEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT15M\r\nEND:VALARM\r\nEND:VEVENT\r\n\
    BEGIN:VEVENT\r\nUID:s1\r\nRECURRENCE-ID;TZID=Europe/Berlin:20260323T100000\r\n\
    DTSTART;TZID=Europe/Berlin:20260323T140000\r\nDTEND;TZID=Europe/Berlin:20260323T150000\r\n\
    SUMMARY:Afternoon\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

fn series(lines: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:s1\r\nSUMMARY:Series\r\n\
         {lines}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
    )
}

/// Two days from the 5th on.
fn all_day() -> String {
    series(
        "DTSTART;VALUE=DATE:20260105\r\nDTEND;VALUE=DATE:20260107\r\nRRULE:FREQ=WEEKLY;UNTIL=20260126",
    )
}

fn at(time: &str) -> DateTime<Utc> {
    time.parse().unwrap()
}

/// What the calendar shows, like the app does it.
fn shown(ics: &str) -> Vec<CalendarEvent> {
    let mut parts = parse_ics(ics).unwrap();
    for part in &mut parts {
        if let Some(original) = part.recurrence_id {
            part.id = format!("{}::{}", part.id, original.timestamp());
        }
    }
    let (overrides, rest): (Vec<_>, Vec<_>) =
        parts.into_iter().partition(|e| e.recurrence_id.is_some());
    let (masters, single): (Vec<_>, Vec<_>) = rest
        .into_iter()
        .partition(|e| e.rrule.is_some() || !e.rdate.is_empty());
    let zone = Series::of(&mut Object::parse(ics, "VEVENT")).and_then(|s| s.tzid);
    let zones: HashMap<_, _> = masters
        .iter()
        .filter_map(|m| Some((m.id.clone(), zone.clone()?)))
        .collect();
    let (from, to) = (at("2026-01-01T00:00:00Z"), at("2027-01-01T00:00:00Z"));
    let mut out = expand_events(single, &masters, &overrides, &zones, from, to);
    out.sort_by_key(|event| event.start);
    out
}

/// Start in UTC and title.
fn list(ics: &str) -> Vec<String> {
    let line = |e: &CalendarEvent| format!("{} {}", e.start.format("%m-%d %H:%M"), e.summary);
    shown(ics).iter().map(line).collect()
}

/// Open the event that starts at this time, change it, and save.
fn try_edit(
    ics: &str,
    start: &str,
    scope: SeriesScope,
    change: impl Fn(&mut CalendarEvent),
) -> Result<SeriesEdit, UnkaiError> {
    let before = shown(ics).into_iter().find(|e| e.start == at(start));
    let before = before.expect("an event at this time");
    let mut after = before.clone();
    change(&mut after);
    edit_series(ics, &before, &after, scope, ME, None)
}

fn edit(
    ics: &str,
    start: &str,
    scope: SeriesScope,
    change: impl Fn(&mut CalendarEvent),
) -> SeriesEdit {
    try_edit(ics, start, scope, change).unwrap()
}

fn move_by(event: &mut CalendarEvent, by: Duration) {
    event.start += by;
    event.end += by;
}

fn remove(ics: &str, occurrence: &str, scope: SeriesScope) -> Option<String> {
    remove_from_series(ics, at(occurrence), scope).unwrap()
}

#[test]
fn the_series_as_it_is() {
    assert_eq!(
        list(WEEKLY),
        [
            "03-09 09:00 Weekly",
            "03-23 13:00 Afternoon",
            "03-30 08:00 Weekly",
            "04-06 08:00 Weekly",
            "04-13 08:00 Weekly"
        ]
    );
}

#[test]
fn only_this_one_gets_its_own_entry() {
    let new = edit(WEEKLY, "2026-04-06T08:00:00Z", SeriesScope::This, |event| {
        event.summary = "Special".into();
        move_by(event, Duration::hours(2));
    });
    assert!(new.new_series.is_none());
    let body = new.body;
    for line in [
        "RECURRENCE-ID;TZID=Europe/Berlin:20260406T100000\r\n",
        "DTSTART;TZID=Europe/Berlin:20260406T120000\r\n",
        "DTEND;TZID=Europe/Berlin:20260406T130000\r\n",
    ] {
        assert!(body.contains(line), "{line} in {body}");
    }
    assert_eq!(body.matches("X-COLOR:red").count(), 2);
    assert_eq!(body.matches("BEGIN:VALARM").count(), 2);
    assert_eq!(body.matches("RRULE").count(), 1);
    let events = list(&body);
    assert_eq!(events.len(), 5);
    assert_eq!(events[3], "04-06 10:00 Special");

    // The same occurrence again.
    let again = edit(&body, "2026-04-06T10:00:00Z", SeriesScope::This, |event| {
        event.summary = "Again".into();
    });
    assert_eq!(list(&again.body)[3], "04-06 10:00 Again");
    assert_eq!(again.body.matches("BEGIN:VEVENT").count(), 3);
}

#[test]
fn only_this_day() {
    let new = edit(
        &all_day(),
        "2026-01-12T00:00:00Z",
        SeriesScope::This,
        |event| {
            move_by(event, Duration::days(1));
        },
    );
    for line in [
        "RECURRENCE-ID;VALUE=DATE:20260112\r\n",
        "DTSTART;VALUE=DATE:20260113\r\n",
        "DTEND;VALUE=DATE:20260115\r\n",
    ] {
        assert!(new.body.contains(line), "{line} in {}", new.body);
    }
    assert_eq!(list(&new.body).len(), 4);
}

#[test]
fn what_does_not_happen_cannot_be_changed() {
    let event = shown(WEEKLY).remove(0);
    // Deleted, never there, and after the end.
    for time in [
        "2026-03-16T09:00:00Z",
        "2026-04-07T08:00:00Z",
        "2026-04-20T08:00:00Z",
    ] {
        let mut after = event.clone();
        after.summary = "New".into();
        after.recurrence_id = Some(at(time));
        assert!(edit_event(WEEKLY, &event, &after, ME, None).is_err());
    }
    assert!(remove_from_series(WEEKLY, at("2026-04-07T08:00:00Z"), SeriesScope::This).is_err());
    // Nothing changed.
    for scope in [SeriesScope::This, SeriesScope::Following, SeriesScope::All] {
        let new = edit(WEEKLY, "2026-04-06T08:00:00Z", scope, |_| {});
        assert_eq!(new.body, WEEKLY);
        assert!(new.new_series.is_none());
    }
}

#[test]
fn the_whole_series_moves_with_its_exceptions() {
    // The user picks the time after the clocks changed.
    let new = edit(WEEKLY, "2026-04-06T08:00:00Z", SeriesScope::All, |event| {
        event.summary = "Later".into();
        event.start += Duration::hours(1);
        event.end += Duration::hours(2);
    });
    assert!(new.new_series.is_none());
    assert!(
        new.body
            .contains("DTSTART;TZID=Europe/Berlin:20260309T110000\r\n")
    );
    assert!(
        new.body
            .contains("DTEND;TZID=Europe/Berlin:20260309T130000\r\n")
    );
    // The 16th stays deleted, and the 23rd where the user put it.
    assert_eq!(
        list(&new.body),
        [
            "03-09 10:00 Later",
            "03-23 13:00 Afternoon",
            "03-30 09:00 Later",
            "04-06 09:00 Later",
            "04-13 09:00 Later"
        ]
    );
}

#[test]
fn the_whole_series_moves_to_another_day() {
    let new = edit(WEEKLY, "2026-04-06T08:00:00Z", SeriesScope::All, |event| {
        move_by(event, Duration::days(-1));
    });
    assert!(new.body.contains("BYDAY=SU"));
    assert_eq!(
        list(&new.body),
        [
            // The clocks change on the 29th.
            "03-08 09:00 Weekly",
            "03-23 13:00 Afternoon",
            "03-29 08:00 Weekly",
            "04-05 08:00 Weekly",
            "04-12 08:00 Weekly"
        ]
    );
    let new = edit(
        &all_day(),
        "2026-01-12T00:00:00Z",
        SeriesScope::All,
        |event| {
            move_by(event, Duration::days(1));
        },
    );
    assert!(new.body.contains("UNTIL=20260127"));
    assert!(new.body.contains("DTEND;VALUE=DATE:20260108\r\n"));
    assert_eq!(list(&new.body).len(), 4);
}

#[test]
fn a_change_through_a_changed_occurrence_reaches_both() {
    let new = edit(WEEKLY, "2026-03-23T13:00:00Z", SeriesScope::All, |event| {
        event.location = Some("Room 1".into());
        move_by(event, Duration::hours(1));
    });
    assert_eq!(new.body.matches("LOCATION:Room 1").count(), 2);
    let events = list(&new.body);
    assert_eq!(events[0], "03-09 10:00 Weekly");
    assert_eq!(events[1], "03-23 14:00 Afternoon");
    assert_eq!(events.len(), 5);
}

#[test]
fn an_end_in_utc_moves_too() {
    let ics = series(
        "DTSTART;TZID=Europe/Berlin:20260316T100000\r\nDURATION:PT1H\r\n\
         RRULE:FREQ=WEEKLY;UNTIL=20260406T080000Z",
    );
    let new = edit(&ics, "2026-03-23T09:00:00Z", SeriesScope::All, |event| {
        move_by(event, Duration::hours(5));
    });
    assert!(new.body.contains("UNTIL=20260406T130000Z"), "{}", new.body);
    assert!(new.body.contains("DURATION:PT1H"));
    assert_eq!(list(&new.body).len(), 4);
}

#[test]
fn a_rule_that_cannot_move_is_refused() {
    let monthly = |rule: &str| {
        series(&format!(
            "DTSTART:20260113T100000Z\r\nDTEND:20260113T110000Z\r\nRRULE:FREQ=MONTHLY;{rule}"
        ))
    };
    let move_days = |ics: &str, days| {
        try_edit(ics, "2026-01-13T10:00:00Z", SeriesScope::All, |event| {
            move_by(event, Duration::days(days));
        })
    };
    // The second Tuesday.
    assert!(move_days(&monthly("BYDAY=2TU"), 1).is_err());
    assert!(move_days(&monthly("BYDAY=TU;BYSETPOS=2"), 1).is_err());
    // Into the next month.
    assert!(move_days(&monthly("BYMONTHDAY=13"), 20).is_err());
    let new = move_days(&monthly("BYMONTHDAY=13;COUNT=3"), 2).unwrap();
    assert_eq!(
        list(&new.body),
        [
            "01-15 10:00 Series",
            "02-15 10:00 Series",
            "03-15 10:00 Series"
        ]
    );
    // Only the time is no problem.
    let new = try_edit(
        &monthly("BYDAY=2TU;COUNT=2"),
        "2026-01-13T10:00:00Z",
        SeriesScope::All,
        |event| move_by(event, Duration::hours(1)),
    );
    assert_eq!(
        list(&new.unwrap().body),
        ["01-13 11:00 Series", "02-10 11:00 Series"]
    );

    let to_all_day = |event: &mut CalendarEvent| {
        event.start = at("2026-04-06T00:00:00Z");
        event.end = at("2026-04-06T23:59:59Z");
    };
    let start = "2026-04-06T08:00:00Z";
    assert!(try_edit(WEEKLY, start, SeriesScope::All, to_all_day).is_err());
    let new = edit(WEEKLY, start, SeriesScope::This, to_all_day);
    assert!(new.body.contains("DTSTART;VALUE=DATE:20260406\r\n"));
    assert!(
        new.body
            .contains("RECURRENCE-ID;TZID=Europe/Berlin:20260406T100000\r\n")
    );
}

#[test]
fn from_here_on_a_new_series() {
    let new = edit(
        WEEKLY,
        "2026-03-30T08:00:00Z",
        SeriesScope::Following,
        |event| {
            event.summary = "New".into();
            move_by(event, Duration::hours(1));
        },
    );
    assert_eq!(
        list(&new.body),
        ["03-09 09:00 Weekly", "03-23 13:00 Afternoon"]
    );
    assert!(
        new.body
            .contains("EXDATE;TZID=Europe/Berlin:20260316T100000")
    );
    assert!(new.body.contains("UNTIL=20260330T075959Z") && !new.body.contains("COUNT"));

    let NewSeries { uid, ics } = new.new_series.unwrap();
    assert!(ics.contains("BEGIN:VTIMEZONE") && ics.contains("X-COLOR:red"));
    assert!(ics.contains(&format!("UID:{uid}\r\n")) && !ics.contains("UID:s1"));
    assert!(!ics.contains("EXDATE") && !ics.contains("RECURRENCE-ID"));
    assert_eq!(
        list(&ics),
        ["03-30 09:00 New", "04-06 09:00 New", "04-13 09:00 New"]
    );
}

#[test]
fn exceptions_go_with_their_part() {
    let new = edit(
        WEEKLY,
        "2026-03-23T13:00:00Z",
        SeriesScope::Following,
        |event| {
            event.summary = "New".into();
        },
    );
    assert_eq!(list(&new.body), ["03-09 09:00 Weekly"]);
    assert_eq!(
        list(&new.new_series.unwrap().ics),
        [
            "03-23 13:00 New",
            "03-30 08:00 New",
            "04-06 08:00 New",
            "04-13 08:00 New"
        ]
    );
    let new = edit(
        &all_day(),
        "2026-01-19T00:00:00Z",
        SeriesScope::Following,
        |event| {
            event.summary = "New".into();
        },
    );
    assert!(new.body.contains("UNTIL=20260118"));
    assert_eq!(list(&new.body).len(), 2);
    let ics = new.new_series.unwrap().ics;
    assert!(ics.contains("DTEND;VALUE=DATE:20260121\r\n"));
    assert_eq!(list(&ics), ["01-19 00:00 New", "01-26 00:00 New"]);
}

#[test]
fn from_the_first_on_is_the_whole_series() {
    let new = edit(
        WEEKLY,
        "2026-03-09T09:00:00Z",
        SeriesScope::Following,
        |event| {
            event.summary = "New".into();
        },
    );
    assert!(new.new_series.is_none());
    assert_eq!(list(&new.body)[0], "03-09 09:00 New");
    assert!(remove(WEEKLY, "2026-03-09T09:00:00Z", SeriesScope::Following).is_none());
}

#[test]
fn extra_dates_belong_to_the_series() {
    let ics = series(
        "DTSTART:20260105T100000Z\r\nDTEND:20260105T110000Z\r\n\
         RRULE:FREQ=WEEKLY;COUNT=2\r\nRDATE:20260108T100000Z,20260201T100000Z,20260203T100000Z",
    );
    let rename = |event: &mut CalendarEvent| event.summary = "New".into();
    // The rule goes on after this one.
    let start = "2026-01-08T10:00:00Z";
    assert!(try_edit(&ics, start, SeriesScope::Following, rename).is_err());
    // Here it doesn't.
    let start = "2026-02-01T10:00:00Z";
    let new = edit(&ics, start, SeriesScope::Following, rename);
    assert_eq!(list(&new.body).len(), 3);
    assert!(new.body.contains("COUNT=2"));
    let ics = new.new_series.unwrap().ics;
    assert_eq!(list(&ics), ["02-01 10:00 New", "02-03 10:00 New"]);
}

#[test]
fn deleting_parts_of_a_series() {
    let new = remove(WEEKLY, "2026-04-06T08:00:00Z", SeriesScope::This).unwrap();
    assert!(new.contains("EXDATE;TZID=Europe/Berlin:20260406T100000\r\n"));
    assert_eq!(list(&new).len(), 4);
    // Someone else was faster.
    let again = remove(&new, "2026-04-06T08:00:00Z", SeriesScope::This).unwrap();
    assert_eq!(again, new);

    // A changed one doesn't come back as it was.
    let new = remove(WEEKLY, "2026-03-23T09:00:00Z", SeriesScope::This).unwrap();
    assert!(!new.contains("Afternoon"));
    assert_eq!(list(&new).len(), 4);

    let new = remove(WEEKLY, "2026-04-06T08:00:00Z", SeriesScope::Following).unwrap();
    assert_eq!(list(&new).len(), 3);
    assert!(remove(WEEKLY, "2026-04-06T08:00:00Z", SeriesScope::All).is_none());

    let day = remove(&all_day(), "2026-01-12T00:00:00Z", SeriesScope::This).unwrap();
    assert!(day.contains("EXDATE;VALUE=DATE:20260112\r\n"));
    assert_eq!(list(&day).len(), 3);
}

#[test]
fn nothing_left_means_delete() {
    let ics = series("DTSTART:20260105T100000Z\r\nDURATION:PT1H\r\nRRULE:FREQ=DAILY;COUNT=2");
    let one = remove(&ics, "2026-01-05T10:00:00Z", SeriesScope::This).unwrap();
    assert_eq!(list(&one), ["01-06 10:00 Series"]);
    assert!(remove(&one, "2026-01-06T10:00:00Z", SeriesScope::This).is_none());
    assert!(remove(&one, "2026-01-06T10:00:00Z", SeriesScope::Following).is_none());

    // An invitation to a single occurrence.
    let start = WEEKLY.find("BEGIN:VEVENT").unwrap();
    let second = WEEKLY.rfind("BEGIN:VEVENT").unwrap();
    let single = format!("{}{}", &WEEKLY[..start], &WEEKLY[second..]);
    for scope in [SeriesScope::This, SeriesScope::Following, SeriesScope::All] {
        assert!(remove(&single, "2026-03-23T09:00:00Z", scope).is_none());
    }
}

#[test]
fn an_unknown_zone_keeps_its_form() {
    let ics = series(
        "DTSTART;TZID=Mars:20260105T100000\r\nDTEND;TZID=Mars:20260105T110000\r\nRRULE:FREQ=DAILY",
    );
    let new = remove(&ics, "2026-01-07T10:00:00Z", SeriesScope::This).unwrap();
    assert!(new.contains("EXDATE;TZID=Mars:20260107T100000\r\n"));
}

#[test]
fn finds_who_invited() {
    let ics = series("DTSTART:20260105T100000Z\r\nORGANIZER;CN=Boss:mailto:boss@example.com");
    assert_eq!(organizer_address(&ics).as_deref(), Some("boss@example.com"));
    assert_eq!(organizer_address(WEEKLY), None);
}
