//! Changing an event inside the text the server has.
//!
//! Rebuilding the whole object from a [`CalendarEvent`] would lose
//! everything we don't model: the rest of a series, categories, alarms
//! with a fixed time, private fields of other programs.  So these
//! functions only touch what the user changed.  That also makes them the
//! way to repeat an edit on a newer version of the event.

use chrono::{DateTime, Utc};
use chrono_tz::Tz;

use unkai_core::UnkaiError;
use unkai_core::models::{CalendarEvent, EventAttendee, EventReminder};

use crate::ical::{
    attendee_line, escape_text, fold_line, format_geo, format_utc_dt, is_all_day_window,
    organizer_line, param_value, parse_ics, reminder_lines, split_params, split_property_head,
    unfold,
};

/// Do to `ics` what turns `before` into `after`.
///
/// Both come from the same form, so a field the form doesn't have is
/// equal in both and stays as it is.  `after.recurrence_id` says which
/// part of a series is meant, `None` is the series itself.
pub fn edit_event(
    ics: &str,
    before: &CalendarEvent,
    after: &CalendarEvent,
    organizer_email: &str,
    organizer_name: Option<&str>,
) -> Result<String, UnkaiError> {
    let mut object = Object::parse(ics);
    let event = object.event(after.recurrence_id)?;
    if !event.apply(before, after) {
        return Ok(ics.to_string());
    }
    if event.has("ATTENDEE") && !event.has("ORGANIZER") {
        event
            .properties
            .push(organizer_line(organizer_email, organizer_name));
    }
    event.stamp(organizer_email);
    Ok(object.render())
}

/// Take one occurrence out of a series.  `None` if nothing would be left
/// and the whole object has to be deleted.
pub fn remove_occurrence(
    ics: &str,
    occurrence: DateTime<Utc>,
) -> Result<Option<String>, UnkaiError> {
    let mut object = Object::parse(ics);
    object.event(Some(occurrence))?;
    object.pieces.retain(|piece| match piece {
        Piece::Event(event) => event.recurrence_id() != Some(occurrence),
        Piece::Line(_) => true,
    });
    let Ok(series) = object.event(None) else {
        // We were only invited to single occurrences.
        let any_left = object.pieces.iter().any(|p| matches!(p, Piece::Event(_)));
        return Ok(any_left.then(|| object.render()));
    };
    // Without this the series would show the original occurrence again.
    let start = series.line("DTSTART").unwrap_or_default().to_string();
    let excluded = time_line("EXDATE", occurrence, &start, is_date(&start));
    series.properties.push(excluded);
    series.stamp("");
    Ok(Some(object.render()))
}

/// A calendar object: events, and all the lines around them.
struct Object {
    pieces: Vec<Piece>,
}

enum Piece {
    Line(String),
    Event(Event),
}

/// One VEVENT, as unfolded lines.
#[derive(Default)]
struct Event {
    properties: Vec<String>,
    /// Alarms and the like, with their BEGIN and END.
    parts: Vec<Vec<String>>,
}

impl Object {
    fn parse(ics: &str) -> Self {
        let mut pieces = Vec::new();
        let mut current: Option<Event> = None;
        // How deep we are in the parts of the event.
        let mut depth = 0;
        for line in unfold(ics).lines() {
            let line = line.to_string();
            let Some(event) = current.as_mut() else {
                if line.trim().eq_ignore_ascii_case("BEGIN:VEVENT") {
                    current = Some(Event::default());
                } else if !line.trim().is_empty() {
                    pieces.push(Piece::Line(line));
                }
                continue;
            };
            let begins = name_of(&line).eq_ignore_ascii_case("BEGIN");
            let ends = name_of(&line).eq_ignore_ascii_case("END");
            if depth == 0 && ends {
                pieces.extend(current.take().map(Piece::Event));
                continue;
            }
            if begins {
                if depth == 0 {
                    event.parts.push(Vec::new());
                }
                depth += 1;
            }
            match event.parts.last_mut().filter(|_| depth > 0) {
                Some(part) => part.push(line),
                None if line.trim().is_empty() => {}
                None => event.properties.push(line),
            }
            if ends {
                depth -= 1;
            }
        }
        Self { pieces }
    }

    /// The part of the series with this `RECURRENCE-ID`.
    fn event(&mut self, occurrence: Option<DateTime<Utc>>) -> Result<&mut Event, UnkaiError> {
        self.pieces
            .iter_mut()
            .filter_map(|piece| match piece {
                Piece::Event(event) => Some(event),
                Piece::Line(_) => None,
            })
            .find(|event| event.has("UID") && event.recurrence_id() == occurrence)
            .ok_or_else(|| {
                UnkaiError::Other("This event no longer exists. Refresh the calendar.".into())
            })
    }

    fn render(&self) -> String {
        let mut lines = Vec::new();
        for piece in &self.pieces {
            match piece {
                Piece::Line(line) => lines.push(line.clone()),
                Piece::Event(event) => {
                    lines.push("BEGIN:VEVENT".into());
                    lines.extend(event.properties.iter().cloned());
                    lines.extend(event.parts.iter().flatten().cloned());
                    lines.push("END:VEVENT".into());
                }
            }
        }
        let folded: Vec<String> = lines.iter().map(|line| fold_line(line)).collect();
        folded.join("\r\n") + "\r\n"
    }
}

impl Event {
    fn line(&self, name: &str) -> Option<&str> {
        self.properties
            .iter()
            .find(|line| name_of(line).eq_ignore_ascii_case(name))
            .map(String::as_str)
    }

    fn has(&self, name: &str) -> bool {
        self.line(name).is_some()
    }

    fn remove(&mut self, name: &str) {
        self.properties
            .retain(|line| !name_of(line).eq_ignore_ascii_case(name));
    }

    /// Replace a property, or remove it with `None`.
    fn set(&mut self, name: &str, line: Option<String>) {
        let at = self
            .properties
            .iter()
            .position(|line| name_of(line).eq_ignore_ascii_case(name))
            .unwrap_or(self.properties.len());
        self.remove(name);
        if let Some(line) = line {
            self.properties.insert(at, line);
        }
    }

    fn set_text(&mut self, name: &str, text: Option<&str>) {
        let text = text.filter(|text| !text.is_empty());
        self.set(name, text.map(|t| format!("{name}:{}", escape_text(t))));
    }

    fn recurrence_id(&self) -> Option<DateTime<Utc>> {
        read(&self.properties, &[])?.recurrence_id
    }

    /// Say that this is a new version.
    fn stamp(&mut self, my_address: &str) {
        let now = format_utc_dt(&Utc::now());
        self.set("DTSTAMP", Some(format!("DTSTAMP:{now}")));
        self.set("LAST-MODIFIED", Some(format!("LAST-MODIFIED:{now}")));
        // Counts the versions for the attendees, who ignore an update
        // with a number they have already seen.  Only the organizer may
        // change it.
        let mine = self
            .line("ORGANIZER")
            .is_none_or(|line| address_in(line).eq_ignore_ascii_case(my_address.trim()));
        if mine {
            let old = self.line("SEQUENCE").and_then(split_property_head);
            let old: u32 = old.and_then(|(_, n)| n.trim().parse().ok()).unwrap_or(0);
            let new = old.saturating_add(1);
            self.set("SEQUENCE", Some(format!("SEQUENCE:{new}")));
        }
    }

    /// Returns whether anything changed.
    fn apply(&mut self, before: &CalendarEvent, after: &CalendarEvent) -> bool {
        let mut changed = false;
        if before.summary != after.summary {
            self.set_text("SUMMARY", Some(&after.summary));
            changed = true;
        }
        if before.description != after.description {
            self.set_text("DESCRIPTION", after.description.as_deref());
            // The same text as HTML, which other programs prefer.
            self.remove("X-ALT-DESC");
            changed = true;
        }
        if before.location != after.location {
            self.set_text("LOCATION", after.location.as_deref());
            self.remove("X-APPLE-STRUCTURED-LOCATION");
            changed = true;
        }
        let place = |event: &CalendarEvent| event.latitude.zip(event.longitude);
        if place(before) != place(after) {
            let geo = place(after)
                .map(|(lat, lon)| format!("GEO:{};{}", format_geo(lat), format_geo(lon)));
            self.set("GEO", geo);
            self.remove("X-APPLE-STRUCTURED-LOCATION");
            changed = true;
        }
        if before.url != after.url {
            let url = after.url.as_ref().map(|url| format!("URL:{url}"));
            self.set("URL", url);
            changed = true;
        }
        if before.transparency != after.transparency {
            let transparency = after.transparency.as_ref().map(|t| format!("TRANSP:{t}"));
            self.set("TRANSP", transparency);
            changed = true;
        }
        if (before.start, before.end) != (after.start, after.end) {
            self.set_time(after);
            changed = true;
        }
        changed |= self.apply_attendees(&before.attendees, &after.attendees);
        changed | self.apply_reminders(&before.reminders, &after.reminders)
    }

    fn set_time(&mut self, after: &CalendarEvent) {
        let old = self.line("DTSTART").unwrap_or_default().to_string();
        let all_day = is_all_day_window(after.start, after.end);
        // An all-day event ends before the next day, we count its last
        // second.
        let end = if all_day {
            after.end + chrono::Duration::seconds(1)
        } else {
            after.end
        };
        self.set(
            "DTSTART",
            Some(time_line("DTSTART", after.start, &old, all_day)),
        );
        self.remove("DURATION");
        self.set("DTEND", Some(time_line("DTEND", end, &old, all_day)));
    }

    fn apply_attendees(&mut self, before: &[EventAttendee], after: &[EventAttendee]) -> bool {
        let same = |a: &EventAttendee, b: &EventAttendee| {
            a.email.trim().eq_ignore_ascii_case(b.email.trim())
        };
        let mut changed = false;
        for old in before {
            if !after.iter().any(|new| same(old, new)) {
                self.properties.retain(|line| !is_attendee(line, old));
                changed = true;
            }
        }
        for new in after {
            let old = before.iter().find(|old| same(old, new));
            let there = self.properties.iter().position(|l| is_attendee(l, new));
            match (old, there) {
                (None, None) => {
                    self.properties.push(attendee_line(new, false));
                    changed = true;
                }
                (Some(old), Some(at)) => {
                    let mut set = |name, old: &Option<String>, new: &Option<String>| {
                        if old != new {
                            let line = &mut self.properties[at];
                            *line = with_param(line, name, new.as_deref());
                            changed = true;
                        }
                    };
                    set("CN", &old.common_name, &new.common_name);
                    set("ROLE", &old.role, &new.role);
                    set("PARTSTAT", &old.status, &new.status);
                }
                // Someone else added them too, or removed them.
                (None, Some(_)) | (Some(_), None) => {}
            }
        }
        changed
    }

    fn apply_reminders(&mut self, before: &[EventReminder], after: &[EventReminder]) -> bool {
        let same = |a: &EventReminder, b: &EventReminder| {
            let action = |r: &EventReminder| r.action.clone().unwrap_or_else(|| "DISPLAY".into());
            a.trigger_minutes_before == b.trigger_minutes_before
                && action(a).eq_ignore_ascii_case(&action(b))
        };
        let missing_in =
            |list: &[EventReminder], r: &EventReminder| !list.iter().any(|other| same(other, r));
        let mut changed = false;
        let properties = std::mem::take(&mut self.properties);
        for old in before.iter().filter(|r| missing_in(after, r)) {
            // Alarms we can't read are not in `before` either, and stay.
            self.parts
                .retain(|part| !reminder_in(&properties, part).is_some_and(|r| same(&r, old)));
            changed = true;
        }
        let summary = read(&properties, &[]).map(|e| e.summary);
        for new in after.iter().filter(|r| missing_in(before, r)) {
            let there: Vec<_> = self
                .parts
                .iter()
                .filter_map(|part| reminder_in(&properties, part))
                .collect();
            if missing_in(&there, new) {
                self.parts
                    .push(reminder_lines(new, summary.as_deref().unwrap_or_default()));
            }
            changed = true;
        }
        self.properties = properties;
        changed
    }
}

/// Read an event with our normal parser.
fn read(properties: &[String], part: &[String]) -> Option<CalendarEvent> {
    let lines = [properties, part].concat().join("\r\n");
    let ics =
        format!("BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\n{lines}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n");
    parse_ics(&ics).ok()?.into_iter().next()
}

fn reminder_in(properties: &[String], part: &[String]) -> Option<EventReminder> {
    read(properties, part)?.reminders.into_iter().next()
}

fn name_of(line: &str) -> &str {
    line.split([';', ':']).next().unwrap_or_default().trim()
}

/// The address in an `ATTENDEE` or `ORGANIZER` line.
fn address_in(line: &str) -> String {
    let value = split_property_head(line).map_or(String::new(), |(_, value)| value);
    let value = value.trim();
    match value.get(..7) {
        Some(scheme) if scheme.eq_ignore_ascii_case("mailto:") => value[7..].trim().to_string(),
        _ => value.to_string(),
    }
}

fn is_attendee(line: &str, attendee: &EventAttendee) -> bool {
    name_of(line).eq_ignore_ascii_case("ATTENDEE")
        && address_in(line).eq_ignore_ascii_case(attendee.email.trim())
}

/// Set a parameter of a property, or remove it with `None`.
fn with_param(line: &str, name: &str, value: Option<&str>) -> String {
    let Some((head, tail)) = split_property_head(line) else {
        return line.to_string();
    };
    let mut params = split_params(&head);
    let is_it = |param: &str| {
        param
            .split_once('=')
            .is_some_and(|(n, _)| n.trim().eq_ignore_ascii_case(name))
    };
    params.retain(|param| !is_it(param));
    if let Some(value) = value.filter(|v| !v.is_empty()) {
        params.push(format!("{name}={}", param_value(value)));
    }
    format!("{}:{tail}", params.join(";"))
}

/// Does this property hold a date without a time?
fn is_date(line: &str) -> bool {
    split_property_head(line).is_some_and(|(_, value)| value.trim().len() == 8)
}

/// A property with a time, in the zone of `like`, which is the line of
/// another one.  An event should stay in its zone: a series otherwise
/// moves by an hour when the clocks change.
fn time_line(name: &str, time: DateTime<Utc>, like: &str, all_day: bool) -> String {
    if all_day {
        return format!("{name};VALUE=DATE:{}", time.format("%Y%m%d"));
    }
    let zone = split_property_head(like).and_then(|(head, _)| {
        let params = split_params(&head);
        let id = params
            .iter()
            .filter_map(|param| param.split_once('='))
            .find(|(name, _)| name.trim().eq_ignore_ascii_case("TZID"))?
            .1
            .to_string();
        let zone: Tz = id.trim_matches('"').parse().ok()?;
        Some((id, zone))
    });
    match zone {
        Some((id, zone)) => {
            let local = time.with_timezone(&zone).format("%Y%m%dT%H%M%S");
            format!("{name};TZID={id}:{local}")
        }
        None => format!("{name}:{}", format_utc_dt(&time)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: &str = "me@example.com";

    const SERIES: &str = "BEGIN:VCALENDAR\r\n\
        VERSION:2.0\r\n\
        PRODID:other\r\n\
        BEGIN:VTIMEZONE\r\n\
        TZID:Europe/Berlin\r\n\
        END:VTIMEZONE\r\n\
        BEGIN:VEVENT\r\n\
        UID:s1\r\n\
        DTSTART;TZID=Europe/Berlin:20260105T100000\r\n\
        DTEND;TZID=Europe/Berlin:20260105T110000\r\n\
        RRULE:FREQ=WEEKLY\r\n\
        SUMMARY:Weekly\r\n\
        CATEGORIES:Work\r\n\
        SEQUENCE:4\r\n\
        BEGIN:VALARM\r\n\
        ACTION:DISPLAY\r\n\
        TRIGGER:-PT15M\r\n\
        END:VALARM\r\n\
        BEGIN:VALARM\r\n\
        ACTION:AUDIO\r\n\
        TRIGGER;VALUE=DATE-TIME:20260101T000000Z\r\n\
        END:VALARM\r\n\
        END:VEVENT\r\n\
        BEGIN:VEVENT\r\n\
        UID:s1\r\n\
        RECURRENCE-ID;TZID=Europe/Berlin:20260112T100000\r\n\
        DTSTART;TZID=Europe/Berlin:20260112T140000\r\n\
        DTEND;TZID=Europe/Berlin:20260112T150000\r\n\
        SUMMARY:Later today\r\n\
        END:VEVENT\r\n\
        END:VCALENDAR\r\n";

    const MEETING: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:m1\r\n\
        DTSTART:20260105T100000Z\r\nDURATION:PT1H\r\nSUMMARY:Plan\r\n\
        LOCATION:Room 1\r\nORGANIZER:mailto:boss@example.com\r\n\
        ATTENDEE;CN=\"Morgan, Alex\";X-NOTE=1;PARTSTAT=ACCEPTED:mailto:alex@example.com\r\n\
        ATTENDEE;PARTSTAT=NEEDS-ACTION:MAILTO:sam@example.com\r\n\
        END:VEVENT\r\nEND:VCALENDAR\r\n";

    /// Load the event into a form, change it there, and save.
    fn edit(ics: &str, nth: usize, change: impl Fn(&mut CalendarEvent)) -> String {
        let before = parse_ics(ics).unwrap().remove(nth);
        let mut after = before.clone();
        change(&mut after);
        edit_event(ics, &before, &after, ME, Some("Me")).unwrap()
    }

    fn attendee(email: &str) -> EventAttendee {
        EventAttendee {
            email: email.into(),
            common_name: None,
            status: None,
            role: None,
            force_send_reply: false,
        }
    }

    #[test]
    fn an_edited_occurrence_leaves_the_series_alone() {
        let new = edit(SERIES, 1, |event| event.summary = "Even; later".into());
        assert!(new.contains("SUMMARY:Even\\; later\r\n"));
        assert!(!new.contains("Later today"));
        // Up to the second event nothing changed.
        let series = SERIES.find("RECURRENCE-ID").unwrap() - 30;
        assert_eq!(new[..series], SERIES[..series]);
        assert_eq!(parse_ics(&new).unwrap().len(), 2);
    }

    #[test]
    fn what_we_do_not_know_survives() {
        let new = edit(SERIES, 0, |event| {
            event.summary = "Monthly".into();
            event.reminders = vec![EventReminder {
                trigger_minutes_before: 60,
                action: Some("DISPLAY".into()),
            }];
        });
        for kept in ["CATEGORIES:Work", "RRULE:FREQ=WEEKLY", "ACTION:AUDIO"] {
            assert!(new.contains(kept), "{kept}");
        }
        assert!(new.contains("SEQUENCE:5"));
        assert!(new.contains("TRIGGER:-PT1H") && !new.contains("-PT15M"));
        assert_eq!(new.matches("BEGIN:VALARM").count(), 2);
        assert_eq!(new.matches("BEGIN:VEVENT").count(), 2);
    }

    #[test]
    fn a_new_time_stays_in_the_zone() {
        let new = edit(SERIES, 1, |event| {
            event.start += chrono::Duration::hours(1);
            event.end += chrono::Duration::hours(1);
        });
        assert!(new.contains("DTSTART;TZID=Europe/Berlin:20260112T150000\r\n"));
        assert!(new.contains("DTEND;TZID=Europe/Berlin:20260112T160000\r\n"));

        let new = edit(MEETING, 0, |event| {
            event.start = "2026-01-05T00:00:00Z".parse().unwrap();
            event.end = "2026-01-06T23:59:59Z".parse().unwrap();
        });
        assert!(new.contains("DTSTART;VALUE=DATE:20260105\r\n"));
        assert!(new.contains("DTEND;VALUE=DATE:20260107\r\n"));
        assert!(!new.contains("DURATION"));
    }

    #[test]
    fn attendees_are_changed_one_by_one() {
        let new = edit(MEETING, 0, |event| {
            event.attendees.remove(1);
            event.attendees[0].role = Some("CHAIR".into());
            event.attendees.push(EventAttendee {
                common_name: Some("Kim; X:\r\nY".into()),
                ..attendee("kim@example.com")
            });
        });
        let new = unfold(&new);
        assert!(new.contains(
            "ATTENDEE;CN=\"Morgan, Alex\";X-NOTE=1;PARTSTAT=ACCEPTED;ROLE=CHAIR:mailto:alex@"
        ));
        assert!(!new.contains("sam@"));
        assert!(new.contains("ATTENDEE;CN=\"Kim; X:  Y\";"), "{new}");
        // Someone else's meeting keeps its organizer and version.
        assert!(new.contains("ORGANIZER:mailto:boss@example.com"));
        assert!(!new.contains("SEQUENCE"));
        assert_eq!(parse_ics(&new).unwrap()[0].attendees.len(), 2);
    }

    #[test]
    fn the_first_attendee_brings_the_organizer() {
        let new = edit(SERIES, 0, |event| {
            event.attendees.push(attendee("kim@example.com"));
        });
        assert!(new.contains("ORGANIZER;CN=Me:mailto:me@example.com"));
    }

    #[test]
    fn an_edit_can_be_repeated_on_a_newer_version() {
        let before = parse_ics(MEETING).unwrap().remove(0);
        let mut after = before.clone();
        after.summary = "New plan".into();
        after.attendees.push(attendee("kim@example.com"));
        let theirs = MEETING
            .replace("Room 1", "Room 2")
            .replace("PARTSTAT=NEEDS-ACTION", "PARTSTAT=DECLINED");
        let new = edit_event(&theirs, &before, &after, ME, None).unwrap();
        let new = parse_ics(&new).unwrap().remove(0);
        assert_eq!(new.summary, "New plan");
        assert_eq!(new.location.as_deref(), Some("Room 2"));
        assert_eq!(new.attendees[1].status.as_deref(), Some("DECLINED"));
        assert_eq!(new.attendees.len(), 3);
    }

    #[test]
    fn nothing_changed_means_the_same_text() {
        assert_eq!(edit(SERIES, 0, |_| {}), SERIES);
        let other = parse_ics(MEETING).unwrap().remove(0);
        let missing = CalendarEvent {
            recurrence_id: Some(other.start),
            ..other.clone()
        };
        assert!(edit_event(MEETING, &other, &missing, ME, None).is_err());
    }

    #[test]
    fn a_removed_occurrence_does_not_come_back() {
        let moved = parse_ics(SERIES).unwrap()[1].recurrence_id.unwrap();
        let new = remove_occurrence(SERIES, moved).unwrap().unwrap();
        assert!(new.contains("EXDATE;TZID=Europe/Berlin:20260112T100000\r\n"));
        let events = parse_ics(&new).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].exdate, [moved]);

        // An invitation to a single occurrence.
        let start = SERIES.find("BEGIN:VEVENT").unwrap();
        let second = SERIES.rfind("BEGIN:VEVENT").unwrap();
        let single = format!("{}{}", &SERIES[..start], &SERIES[second..]);
        assert!(remove_occurrence(&single, moved).unwrap().is_none());
    }
}
