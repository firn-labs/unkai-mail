//! Outlook appointments as iCalendar objects.

use chrono::{DateTime, Duration, NaiveDateTime, NaiveTime, TimeZone, Utc};
use chrono_tz::Tz;
use unkai_caldav::ical::{Series, build_ics_series};
use unkai_core::models::{CalendarEvent, EventReminder};

use super::contact::{clean_text, nearest_day};
use super::item::{Item, Prop, Set, stable_uuid};
use super::recurrence::Recurrence;
use super::{subject, time_zone};
use crate::ArchiveError;

const SUBJECT: Prop = Prop::Tag(0x0037);
const SENSITIVITY: Prop = Prop::Tag(0x0036);
const CREATED: Prop = Prop::Tag(0x3007);
const BUSY_STATUS: Prop = appointment(0x8205);
const LOCATION: Prop = appointment(0x8208);
const START: Prop = appointment(0x820D);
const END: Prop = appointment(0x820E);
const ALL_DAY: Prop = appointment(0x8215);
const RECURRENCE: Prop = appointment(0x8216);
const IS_RECURRING: Prop = appointment(0x8223);
const ZONE_STRUCT: Prop = appointment(0x8233);
const ZONE_START: Prop = appointment(0x825E);
const ZONE_RECURRENCE: Prop = appointment(0x8260);
const REMINDER_MINUTES: Prop = Prop::Named(Set::Common, 0x8501);
const HAS_REMINDER: Prop = Prop::Named(Set::Common, 0x8503);
const GLOBAL_ID: Prop = Prop::Named(Set::Meeting, 0x0023);

const fn appointment(id: u32) -> Prop {
    Prop::Named(Set::Appointment, id)
}

/// Participants are left out, like in every import: a server would send
/// them invitations.
pub fn event_to_ics(item: &dyn Item, body: Option<String>) -> Result<String, ArchiveError> {
    let damaged = |what: &str| ArchiveError::Damaged(format!("an appointment has no {what}"));
    let start = item.time(START).ok_or_else(|| damaged("start"))?;
    let end = item.time(END).unwrap_or(start).max(start);
    let all_day = item.boolean(ALL_DAY) == Some(true);
    let definition = |prop| time_zone::from_definition(item.binary(prop)?, start);
    let zone = definition(ZONE_RECURRENCE)
        .or_else(|| definition(ZONE_START))
        .or_else(|| time_zone::from_struct(item.binary(ZONE_STRUCT)?, start));

    let event = CalendarEvent {
        id: uid(item, start),
        summary: item.string(SUBJECT).map(subject).unwrap_or_default(),
        description: clean_text(body),
        start,
        end,
        location: item.string(LOCATION),
        rrule: None,
        rdate: Vec::new(),
        exdate: Vec::new(),
        recurrence_id: None,
        url: None,
        // Free, or working elsewhere.
        transparency: matches!(item.integer(BUSY_STATUS), Some(0 | 4))
            .then(|| "TRANSPARENT".to_string()),
        attendees: Vec::new(),
        reminders: reminder(item).into_iter().collect(),
        latitude: None,
        longitude: None,
    };

    let recurrence = item
        .binary(RECURRENCE)
        .filter(|_| item.boolean(IS_RECURRING) != Some(false));
    let (events, zone) = match recurrence {
        Some(data) => {
            let recurrence =
                Recurrence::parse(data).ok_or_else(|| damaged("readable recurrence"))?;
            let zone = zone.or_else(|| time_zone::from_offset(recurrence.first.0, start));
            (series(event, &recurrence, all_day, zone), zone)
        }
        None if all_day => (vec![all_day_event(event, zone)], None),
        None => (vec![event], None),
    };
    Ok(build_ics_series(&Series {
        events: &events,
        zone,
        private: matches!(item.integer(SENSITIVITY), Some(1..=3)),
    }))
}

/// The ID that invitations to this appointment have, so it is recognised
/// if it is in the calendar already.
fn uid(item: &dyn Item, start: DateTime<Utc>) -> String {
    let global = item.binary(GLOBAL_ID).filter(|id| id.len() > 40).map(|id| {
        // IDs from other programs are wrapped.
        let foreign = id[40..]
            .strip_prefix(b"vCal-Uid\x01\0\0\0")
            .map(|id| String::from_utf8_lossy(id).trim_matches('\0').to_string())
            .filter(|id| !id.is_empty() && !id.contains(char::is_control));
        foreign.unwrap_or_else(|| id.iter().map(|b| format!("{b:02X}")).collect())
    });
    global
        .or_else(|| stable_uuid(item).map(|id| format!("urn:uuid:{id}")))
        .unwrap_or_else(|| {
            let created = item.time(CREATED).unwrap_or(start);
            format!("outlook-{}-{}", created.timestamp(), start.timestamp())
        })
}

fn reminder(item: &dyn Item) -> Option<EventReminder> {
    /// What Outlook uses if the number makes no sense.
    const DEFAULT: i32 = 15;
    const YEAR: i32 = 366 * 24 * 60;
    if item.boolean(HAS_REMINDER) != Some(true) {
        return None;
    }
    let minutes = item.integer(REMINDER_MINUTES).unwrap_or(DEFAULT);
    Some(EventReminder {
        trigger_minutes_before: if (0..=YEAR).contains(&minutes) {
            minutes
        } else {
            DEFAULT
        },
        action: Some("DISPLAY".into()),
    })
}

/// All-day events are days, not moments.  Outlook stores when the day
/// starts and ends where the user was.
fn all_day_event(event: CalendarEvent, zone: Option<Tz>) -> CalendarEvent {
    let first = match zone {
        Some(zone) => nearest_day(event.start.with_timezone(&zone).naive_local().and_utc()),
        None => nearest_day(event.start),
    };
    // Rounded, because days can have 23 or 25 hours.
    let days = ((event.end - event.start).num_hours() + 12) / 24;
    let start = first.and_time(NaiveTime::MIN).and_utc();
    CalendarEvent {
        start,
        end: start + Duration::days(days.max(1)) - Duration::seconds(1),
        ..event
    }
}

fn series(
    event: CalendarEvent,
    recurrence: &Recurrence,
    all_day: bool,
    zone: Option<Tz>,
) -> Vec<CalendarEvent> {
    let zone = zone.filter(|_| !all_day).unwrap_or(Tz::UTC);
    let time = |local| to_utc(zone, local);
    // All-day events end with the last second of a day.
    let end_of = |local| time(local) - Duration::seconds(i64::from(all_day));
    let master = CalendarEvent {
        start: time(recurrence.first.0),
        end: end_of(recurrence.first.1),
        rrule: Some(recurrence.rrule(|last| {
            let format = if all_day { "%Y%m%d" } else { "%Y%m%dT%H%M%SZ" };
            time(last).format(format).to_string()
        })),
        exdate: recurrence.deleted.iter().copied().map(time).collect(),
        ..event
    };
    let changed: Vec<_> = recurrence
        .changed
        .iter()
        .map(|change| CalendarEvent {
            start: time(change.start),
            end: end_of(change.end),
            recurrence_id: Some(time(change.original)),
            summary: change.subject.as_ref().unwrap_or(&master.summary).clone(),
            location: change
                .location
                .as_ref()
                .or(master.location.as_ref())
                .cloned(),
            rrule: None,
            exdate: Vec::new(),
            ..master.clone()
        })
        .collect();
    std::iter::once(master).chain(changed).collect()
}

/// Times that don't exist because the clocks were put forward move by
/// an hour.
fn to_utc(zone: Tz, local: NaiveDateTime) -> DateTime<Utc> {
    let find = |local: NaiveDateTime| zone.from_local_datetime(&local).earliest();
    find(local)
        .or_else(|| find(local + Duration::hours(1)))
        .map_or_else(|| local.and_utc(), |time| time.to_utc())
}

#[cfg(test)]
mod tests {
    use super::super::item::tests::{FakeItem, Value};
    use super::*;
    use unkai_caldav::parse_ics;

    fn convert(values: &[(Prop, Value)]) -> CalendarEvent {
        let ics = event_to_ics(&FakeItem::new(values), None).unwrap();
        parse_ics(&ics).unwrap().remove(0)
    }

    #[test]
    fn keeps_the_title_and_what_others_may_see() {
        let item = FakeItem::new(&[
            (SUBJECT, Value::Text("\u{1}\u{1}Dentist")),
            (START, Value::Time("2024-07-01T08:00:00Z")),
            (SENSITIVITY, Value::Number(2)),
            (BUSY_STATUS, Value::Number(0)),
        ]);
        let ics = event_to_ics(&item, None).unwrap();
        for line in [
            "SUMMARY:Dentist\r\n",
            "CLASS:PRIVATE\r\n",
            "TRANSP:TRANSPARENT\r\n",
        ] {
            assert!(ics.contains(line), "{line} is missing in {ics}");
        }
    }

    fn zone_definition(name: &str) -> Value {
        let name: Vec<u16> = name.encode_utf16().collect();
        let mut data = vec![2, 1];
        data.extend(u16::to_le_bytes(name.len() as u16 * 2 + 6));
        data.extend([2, 0]);
        data.extend(u16::to_le_bytes(name.len() as u16));
        data.extend(name.iter().flat_map(|c| c.to_le_bytes()));
        data.extend([0, 0]);
        Value::Data(data)
    }

    #[test]
    fn all_day_events_keep_their_days_in_every_time_zone() {
        // Midnight in Berlin, New York, and Auckland (13 hours ahead).
        for (start, end, zone) in [
            ("2024-12-23T23:00:00Z", "2024-12-25T23:00:00Z", None),
            ("2024-12-24T05:00:00Z", "2024-12-26T05:00:00Z", None),
            (
                "2024-12-23T11:00:00Z",
                "2024-12-25T11:00:00Z",
                Some("New Zealand Standard Time"),
            ),
        ] {
            let mut values = vec![
                (START, Value::Time(start)),
                (END, Value::Time(end)),
                (ALL_DAY, Value::Flag(true)),
            ];
            values.extend(zone.map(|name| (ZONE_START, zone_definition(name))));
            let event = convert(&values);
            assert_eq!(event.start.to_string(), "2024-12-24 00:00:00 UTC");
            assert_eq!(event.end.to_string(), "2024-12-25 23:59:59 UTC");
        }
    }

    #[test]
    fn uses_the_id_of_the_invitation() {
        let with = |id: &[u8]| {
            convert(&[
                (START, Value::Time("2024-01-01T10:00:00Z")),
                (GLOBAL_ID, Value::Data(id.to_vec())),
            ])
            .id
        };
        let head = [7; 40];
        let foreign = [&head[..], b"vCal-Uid\x01\0\0\0abc@example.com\0"].concat();
        assert_eq!(with(&foreign), "abc@example.com");
        let own = [&head[..], &[0xAB]].concat();
        assert_eq!(with(&own), format!("{}AB", "07".repeat(40)));
        // Not an ID, but the appointment itself is fine.
        assert_eq!(with(&[1, 2]), "outlook-1704103200-1704103200");
    }

    #[test]
    fn damaged_appointments_are_an_error() {
        let start = (START, Value::Time("2024-01-01T10:00:00Z"));
        let rule = (RECURRENCE, Value::Data(vec![4, 0x30]));
        for values in [vec![], vec![start, rule]] {
            assert!(event_to_ics(&FakeItem::new(&values), None).is_err());
        }
    }
}
