//! The recurrence pattern of an Outlook appointment (MS-OXOCAL 2.2.1.44).
//!
//! All times in it are local to the appointment's time zone.

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime};

use super::item::Bytes;
use crate::codepage;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recurrence {
    /// The rule without its end, e.g. `FREQ=DAILY;INTERVAL=2`.
    rule: String,
    end: End,
    /// Start and end of the first occurrence.
    pub first: (NaiveDateTime, NaiveDateTime),
    /// When deleted occurrences would have started.
    pub deleted: Vec<NaiveDateTime>,
    pub changed: Vec<Change>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Never,
    After(u32),
    /// Start of the last occurrence.
    On(NaiveDateTime),
}

/// An occurrence that differs from the rest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// When it would have started.
    pub original: NaiveDateTime,
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub subject: Option<String>,
    pub location: Option<String>,
}

impl Recurrence {
    /// The complete `RRULE`.  `until` writes the start of the last
    /// occurrence in the form the calendar needs.
    pub fn rrule(&self, until: impl FnOnce(NaiveDateTime) -> String) -> String {
        match self.end {
            End::Never => self.rule.clone(),
            End::After(count) => format!("{};COUNT={count}", self.rule),
            End::On(last) => format!("{};UNTIL={}", self.rule, until(last)),
        }
    }

    /// `None` if it is damaged or uses a calendar other than ours.
    pub fn parse(data: &[u8]) -> Option<Self> {
        let mut b = Bytes(data);
        b.take(4)?;
        let is_yearly = b.u16()? == 0x200D;
        let pattern = b.u16()?;
        b.take(2 + 4)?;
        let period = b.u32()?;
        b.take(4)?;
        // Monthly and yearly patterns get their frequency further down.
        let mut day_of_month = None;
        let days = match pattern {
            0 => String::new(),
            1 => weekdays(b.u32()?)?,
            2 | 4 => {
                let day = b.u32()?;
                day_of_month = Some(day);
                // In a shorter month Outlook takes the last day.
                match day {
                    1..=28 => format!("BYMONTHDAY={day}"),
                    29..=31 => {
                        let days: Vec<_> = (28..=day).map(|d| d.to_string()).collect();
                        format!("BYMONTHDAY={};BYSETPOS=-1", days.join(","))
                    }
                    _ => return None,
                }
            }
            3 => {
                let days = weekdays(b.u32()?)?;
                let position = match b.u32()? {
                    n @ 1..=4 => n as i32,
                    5 => -1,
                    _ => return None,
                };
                format!("BYDAY={days};BYSETPOS={position}")
            }
            _ => return None,
        };
        let end_type = b.u32()?;
        let count = b.u32()?;
        let first_weekday = b.u32()?;
        let deleted = dates(&mut b)?;
        // Where the changed occurrences are now.  Details come later.
        dates(&mut b)?;
        let start_date = date_time(b.u32()?)?.date();
        let end_date = b.u32()?;

        // The second part, which only appointments have.
        b.take(4)?;
        let writer = b.u32()?;
        let start_time = Duration::minutes(b.u32()?.into());
        let end_time = Duration::minutes(b.u32()?.into());
        let at = |date: NaiveDate, time| date.and_time(NaiveTime::MIN).checked_add_signed(time);

        let interval = period.max(1);
        let month = start_date.month();
        let rule = match (pattern, day_of_month) {
            (0, _) => format!("FREQ=DAILY;INTERVAL={}", (period / 1440).max(1)),
            (1, _) => {
                let first = WEEKDAYS.get(first_weekday as usize).unwrap_or(&"MO");
                format!("FREQ=WEEKLY;INTERVAL={interval};BYDAY={days};WKST={first}")
            }
            _ if !is_yearly => format!("FREQ=MONTHLY;INTERVAL={interval};{days}"),
            (_, day) => {
                // Only February needs the rule for shorter months.
                let days = match day {
                    Some(day) if month != 2 => format!("BYMONTHDAY={day}"),
                    _ => days,
                };
                let years = (period / 12).max(1);
                format!("FREQ=YEARLY;INTERVAL={years};BYMONTH={month};{days}")
            }
        };
        let end = match end_type {
            0x2022 if count > 0 => End::After(count),
            0x2021 => End::On(at(date_time(end_date)?.date(), start_time)?),
            _ => End::Never,
        };
        let changed = changes(&mut b, writer)?;
        Some(Self {
            rule,
            end,
            first: (at(start_date, start_time)?, at(start_date, end_time)?),
            deleted: deleted
                .iter()
                .map(NaiveDateTime::date)
                // Changed occurrences are in this list as well.
                .filter(|day| !changed.iter().any(|c| c.original.date() == *day))
                .filter_map(|day| at(day, start_time))
                .collect(),
            changed,
        })
    }
}

const WEEKDAYS: [&str; 7] = ["SU", "MO", "TU", "WE", "TH", "FR", "SA"];

fn weekdays(bits: u32) -> Option<String> {
    let days: Vec<_> = (0..7)
        .filter(|day| bits & (1 << day) != 0)
        .map(|day| WEEKDAYS[day])
        .collect();
    (!days.is_empty()).then(|| days.join(","))
}

/// Minutes since 1601.
fn date_time(minutes: u32) -> Option<NaiveDateTime> {
    NaiveDate::from_ymd_opt(1601, 1, 1)?
        .and_time(NaiveTime::MIN)
        .checked_add_signed(Duration::minutes(minutes.into()))
}

fn dates(b: &mut Bytes<'_>) -> Option<Vec<NaiveDateTime>> {
    let count = b.u32()? as usize;
    let mut data = Bytes(b.take(count.checked_mul(4)?)?);
    Some(
        std::iter::from_fn(|| data.u32())
            .filter_map(date_time)
            .collect(),
    )
}

const SUBJECT: u16 = 0x0001;
const LOCATION: u16 = 0x0010;

fn changes(b: &mut Bytes<'_>, writer: u32) -> Option<Vec<Change>> {
    let mut changes = Vec::new();
    for _ in 0..b.u16()? {
        let start = date_time(b.u32()?)?;
        let end = date_time(b.u32()?)?;
        let original = date_time(b.u32()?)?;
        let flags = b.u16()?;
        let numbers = |mask: u16| 4 * (flags & mask).count_ones() as usize;
        let subject = match flags & SUBJECT {
            0 => None,
            _ => Some(ansi_text(b)?),
        };
        // Meeting type, reminder time, reminder on or off.
        b.take(numbers(0x000E))?;
        let location = match flags & LOCATION {
            0 => None,
            _ => Some(ansi_text(b)?),
        };
        // Busy status, attachments, all-day, colour.
        b.take(numbers(0x01E0))?;
        let change = Change {
            original,
            start,
            end,
            subject,
            location,
        };
        changes.push((flags, change));
    }
    // The same texts follow as Unicode.  If that part is missing, the
    // ones from above have to do.
    let _ = unicode_texts(b, writer, &mut changes);
    Some(changes.into_iter().map(|(_, change)| change).collect())
}

fn ansi_text(b: &mut Bytes<'_>) -> Option<String> {
    b.take(2)?;
    let len = b.u16()? as usize;
    Some(codepage::decode(b.take(len)?, codepage::DEFAULT))
}

fn unicode_texts(b: &mut Bytes<'_>, writer: u32, changes: &mut [(u16, Change)]) -> Option<()> {
    let skip_block = |b: &mut Bytes<'_>| {
        let len = b.u32()? as usize;
        b.take(len).map(drop)
    };
    skip_block(b)?;
    for (flags, change) in changes {
        if writer >= 0x3009 {
            skip_block(b)?;
        }
        skip_block(b)?;
        if *flags & (SUBJECT | LOCATION) == 0 {
            continue;
        }
        b.take(12)?;
        if *flags & SUBJECT != 0 {
            let len = b.u16()? as usize;
            change.subject = Some(b.utf16(len)?);
        }
        if *flags & LOCATION != 0 {
            let len = b.u16()? as usize;
            change.location = Some(b.utf16(len)?);
        }
        skip_block(b)?;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEVER: (u32, u32) = (0x2023, 10);

    /// A pattern that starts on Monday 2024-01-01 at 09:00 and, if it
    /// has an end date, ends ten days later.
    fn pattern(
        frequency: u16,
        kind: u16,
        period: u32,
        specific: &[u32],
        end: (u32, u32),
    ) -> Vec<u8> {
        let mut data = Vec::new();
        for n in [0x3004, 0x3004, frequency, kind, 0] {
            data.extend(u16::to_le_bytes(n));
        }
        let day = |year| NaiveDate::from_ymd_opt(year, 1, 1).unwrap();
        let start = (day(2024) - day(1601)).num_minutes() as u32;
        let numbers = [0, period, 0]
            .into_iter()
            .chain(specific.iter().copied())
            .chain([end.0, end.1, 1, 0, 0, start, start + 1440 * 10])
            .chain([0x3006, 0x3009, 540, 600]);
        for n in numbers {
            data.extend(u32::to_le_bytes(n));
        }
        data.extend([0, 0]);
        data
    }

    fn rrule(data: &[u8]) -> Option<String> {
        Some(Recurrence::parse(data)?.rrule(|last| last.format("%m%dT%H").to_string()))
    }

    #[test]
    fn writes_rules() {
        for (data, rule) in [
            (
                pattern(0x200A, 0, 4320, &[], (0x2022, 4)),
                "FREQ=DAILY;INTERVAL=3;COUNT=4",
            ),
            (
                pattern(0x200A, 1, 1, &[62], (0x2021, 9)),
                "FREQ=WEEKLY;INTERVAL=1;BYDAY=MO,TU,WE,TH,FR;WKST=MO;UNTIL=0111T09",
            ),
            (
                pattern(0x200C, 2, 2, &[15], NEVER),
                "FREQ=MONTHLY;INTERVAL=2;BYMONTHDAY=15",
            ),
            (
                pattern(0x200C, 2, 1, &[30], NEVER),
                "FREQ=MONTHLY;INTERVAL=1;BYMONTHDAY=28,29,30;BYSETPOS=-1",
            ),
            (
                pattern(0x200C, 3, 1, &[4, 2], NEVER),
                "FREQ=MONTHLY;INTERVAL=1;BYDAY=TU;BYSETPOS=2",
            ),
            (
                pattern(0x200D, 2, 12, &[31], NEVER),
                "FREQ=YEARLY;INTERVAL=1;BYMONTH=1;BYMONTHDAY=31",
            ),
            (
                pattern(0x200D, 3, 24, &[32, 5], NEVER),
                "FREQ=YEARLY;INTERVAL=2;BYMONTH=1;BYDAY=FR;BYSETPOS=-1",
            ),
        ] {
            assert_eq!(rrule(&data).as_deref(), Some(rule));
        }
    }

    #[test]
    fn refuses_what_it_cannot_express() {
        // A pattern in the Hijri calendar, and nonsense.
        assert_eq!(rrule(&pattern(0x200C, 10, 1, &[3], NEVER)), None);
        assert_eq!(rrule(&pattern(0x200C, 3, 1, &[0, 9], NEVER)), None);
        let good = pattern(0x200B, 1, 1, &[2], NEVER);
        assert!(rrule(&good).is_some());
        for len in 0..good.len() {
            assert_eq!(rrule(&good[..len]), None, "cut at {len}");
        }
    }
}
