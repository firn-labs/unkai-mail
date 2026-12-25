//! The time zone of an appointment.
//!
//! Outlook stores the Windows name of the zone, or only its rules in
//! older files.  Calendars need the IANA name, e.g. `Europe/Berlin`.

use chrono::{DateTime, Datelike, NaiveDateTime, Offset, TimeZone, Utc};
use chrono_tz::Tz;

use unkai_caldav::time_zone::{self, WINDOWS_ZONES};

use super::item::Bytes;

/// When the clocks change, and by how much.
#[derive(Debug, Clone, Copy)]
struct Rules {
    /// Minutes to add to local time to get UTC.
    standard: i32,
    daylight: i32,
    /// The month each one starts in, 0 if the clocks never change.
    standard_month: u16,
    daylight_month: u16,
}

/// Read a time zone definition (MS-OXOCAL 2.2.1.41).
pub fn from_definition(data: &[u8], at: DateTime<Utc>) -> Option<Tz> {
    let mut bytes = Bytes(data);
    bytes.take(6)?;
    let len = bytes.u16()? as usize;
    time_zone::find(&bytes.utf16(len)?).or_else(|| {
        // Then come rules of 66 bytes each, the newest last.
        bytes.u16()?;
        let mut rule = Bytes(bytes.0.rchunks_exact(66).next()?);
        rule.take(22)?;
        from_rules(rules(&mut rule, 0)?, at)
    })
}

/// Read rules without a name (MS-OXOCAL 2.2.1.39).
pub fn from_struct(data: &[u8], at: DateTime<Utc>) -> Option<Tz> {
    // Here a year comes before each date.
    from_rules(rules(&mut Bytes(data), 2)?, at)
}

/// A zone that is always this far from UTC, if it's whole hours.
pub fn from_offset(local: NaiveDateTime, utc: DateTime<Utc>) -> Option<Tz> {
    let minutes = (local - utc.naive_utc()).num_minutes();
    if minutes % 60 != 0 {
        return None;
    }
    // The sign is the other way round in these names.
    format!("Etc/GMT{:+}", -minutes / 60).parse().ok()
}

fn rules(bytes: &mut Bytes<'_>, before_date: usize) -> Option<Rules> {
    let (bias, standard, daylight) = (bytes.i32()?, bytes.i32()?, bytes.i32()?);
    let mut month = || {
        bytes.take(before_date + 2)?;
        let month = bytes.u16()?;
        bytes.take(12)?;
        Some(month)
    };
    Some(Rules {
        standard: bias.checked_add(standard)?,
        daylight: bias.checked_add(daylight)?,
        standard_month: month()?,
        daylight_month: month()?,
    })
}

/// Any zone with these rules will do, because the times come out the
/// same.
fn from_rules(rules: Rules, at: DateTime<Utc>) -> Option<Tz> {
    let seconds_ahead = |month: u16| {
        let (start, end) = (rules.daylight_month, rules.standard_month);
        let is_daylight = match (start, end) {
            (0, _) | (_, 0) => false,
            _ if start < end => start < month && month <= end,
            _ => month > start || month <= end,
        };
        let bias = if is_daylight {
            rules.daylight
        } else {
            rules.standard
        };
        bias.checked_mul(-60)
    };
    let first_days: Vec<_> = (1..=12)
        .filter_map(|month| {
            let day = Utc
                .with_ymd_and_hms(at.year(), month, 1, 0, 0, 0)
                .single()?;
            Some((day.naive_utc(), seconds_ahead(month as u16)))
        })
        .collect();
    WINDOWS_ZONES
        .iter()
        .filter_map(|(_, iana)| iana.parse::<Tz>().ok())
        .find(|zone| {
            first_days.iter().all(|(day, expected)| {
                let offset = zone.offset_from_utc_datetime(day).fix();
                Some(offset.local_minus_utc()) == *expected
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Changes in March and October, like in the EU.
    fn eu_rules(bias: i32, before_date: usize) -> Vec<u8> {
        let mut data = Vec::new();
        for n in [bias, 0, -60] {
            data.extend(i32::to_le_bytes(n));
        }
        for month in [10u16, 3] {
            data.extend(vec![0; before_date]);
            for n in [0, month, 0, 5, 2, 0, 0, 0] {
                data.extend(u16::to_le_bytes(n));
            }
        }
        data
    }

    fn hours_ahead(zone: Tz, day: &str) -> i32 {
        let day: NaiveDateTime = format!("{day}T00:00:00").parse().unwrap();
        zone.offset_from_utc_datetime(&day).fix().local_minus_utc() / 3600
    }

    #[test]
    fn rules_without_a_known_name_give_the_same_times() {
        let at: DateTime<Utc> = "2005-06-01T00:00:00Z".parse().unwrap();
        for (bias, winter) in [(-60, 1), (0, 0)] {
            let mut definition = vec![2, 1, 8, 0, 2, 0, 1, 0, b'?', 0, 1, 0];
            definition.extend([0; 22]);
            definition.extend(eu_rules(bias, 0));
            for zone in [
                from_struct(&eu_rules(bias, 2), at).unwrap(),
                from_definition(&definition, at).unwrap(),
            ] {
                assert_eq!(hours_ahead(zone, "2005-01-15"), winter, "{zone}");
                assert_eq!(hours_ahead(zone, "2005-07-15"), winter + 1, "{zone}");
            }
        }
        assert_eq!(from_struct(&eu_rules(-60, 2)[..20], at), None);
        assert_eq!(from_struct(&eu_rules(i32::MIN, 2), at), None);
    }

    #[test]
    fn a_fixed_offset_is_the_last_resort() {
        let utc: DateTime<Utc> = "2005-06-01T07:00:00Z".parse().unwrap();
        for hours in [2, 0, -5] {
            let local = utc.naive_utc() + chrono::Duration::hours(hours);
            let zone = from_offset(local, utc).unwrap();
            assert_eq!(utc.with_timezone(&zone).naive_local(), local);
        }
    }
}
