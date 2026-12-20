//! The time zone of an appointment.
//!
//! Outlook stores the Windows name of the zone, or only its rules in
//! older files.  Calendars need the IANA name, e.g. `Europe/Berlin`.

use chrono::{DateTime, Datelike, NaiveDateTime, Offset, TimeZone, Utc};
use chrono_tz::Tz;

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
    from_windows_name(&bytes.utf16(len)?).or_else(|| {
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

fn from_windows_name(name: &str) -> Option<Tz> {
    let name = name.trim_end_matches('\0');
    ZONES
        .iter()
        .find(|(windows, _)| windows.eq_ignore_ascii_case(name))
        .and_then(|(_, iana)| iana.parse().ok())
        // Files from other programs can have the IANA name.
        .or_else(|| name.parse().ok())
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
    ZONES
        .iter()
        .filter_map(|(_, iana)| iana.parse::<Tz>().ok())
        .find(|zone| {
            first_days.iter().all(|(day, expected)| {
                let offset = zone.offset_from_utc_datetime(day).fix();
                Some(offset.local_minus_utc()) == *expected
            })
        })
}

/// Windows name and IANA name, from the Unicode CLDR.
const ZONES: &[(&str, &str)] = &[
    ("AUS Central Standard Time", "Australia/Darwin"),
    ("AUS Eastern Standard Time", "Australia/Sydney"),
    ("Afghanistan Standard Time", "Asia/Kabul"),
    ("Alaskan Standard Time", "America/Anchorage"),
    ("Alberta Standard Time", "America/Edmonton"),
    ("Aleutian Standard Time", "America/Adak"),
    ("Altai Standard Time", "Asia/Barnaul"),
    ("Arab Standard Time", "Asia/Riyadh"),
    ("Arabian Standard Time", "Asia/Dubai"),
    ("Arabic Standard Time", "Asia/Baghdad"),
    ("Argentina Standard Time", "America/Argentina/Buenos_Aires"),
    ("Astrakhan Standard Time", "Europe/Astrakhan"),
    ("Atlantic Standard Time", "America/Halifax"),
    ("Aus Central W. Standard Time", "Australia/Eucla"),
    ("Azerbaijan Standard Time", "Asia/Baku"),
    ("Azores Standard Time", "Atlantic/Azores"),
    ("Bahia Standard Time", "America/Bahia"),
    ("Bangladesh Standard Time", "Asia/Dhaka"),
    ("Belarus Standard Time", "Europe/Minsk"),
    ("Bougainville Standard Time", "Pacific/Bougainville"),
    ("British Columbia Standard Time", "America/Vancouver"),
    ("Canada Central Standard Time", "America/Regina"),
    ("Cape Verde Standard Time", "Atlantic/Cape_Verde"),
    ("Caucasus Standard Time", "Asia/Yerevan"),
    ("Cen. Australia Standard Time", "Australia/Adelaide"),
    ("Central America Standard Time", "America/Guatemala"),
    ("Central Asia Standard Time", "Asia/Almaty"),
    ("Central Brazilian Standard Time", "America/Cuiaba"),
    ("Central Europe Standard Time", "Europe/Budapest"),
    ("Central European Standard Time", "Europe/Warsaw"),
    ("Central Pacific Standard Time", "Pacific/Guadalcanal"),
    ("Central Standard Time", "America/Chicago"),
    ("Central Standard Time (Mexico)", "America/Mexico_City"),
    ("Chatham Islands Standard Time", "Pacific/Chatham"),
    ("China Standard Time", "Asia/Shanghai"),
    ("Cuba Standard Time", "America/Havana"),
    ("Dateline Standard Time", "Etc/GMT+12"),
    ("E. Africa Standard Time", "Africa/Nairobi"),
    ("E. Australia Standard Time", "Australia/Brisbane"),
    ("E. Europe Standard Time", "Europe/Chisinau"),
    ("E. South America Standard Time", "America/Sao_Paulo"),
    ("Easter Island Standard Time", "Pacific/Easter"),
    ("Eastern Standard Time", "America/New_York"),
    ("Eastern Standard Time (Mexico)", "America/Cancun"),
    ("Egypt Standard Time", "Africa/Cairo"),
    ("Ekaterinburg Standard Time", "Asia/Yekaterinburg"),
    ("FLE Standard Time", "Europe/Kyiv"),
    ("Fiji Standard Time", "Pacific/Fiji"),
    ("GMT Standard Time", "Europe/London"),
    ("GTB Standard Time", "Europe/Bucharest"),
    ("Georgian Standard Time", "Asia/Tbilisi"),
    ("Greenland Standard Time", "America/Nuuk"),
    ("Greenwich Standard Time", "Atlantic/Reykjavik"),
    ("Haiti Standard Time", "America/Port-au-Prince"),
    ("Hawaiian Standard Time", "Pacific/Honolulu"),
    ("India Standard Time", "Asia/Kolkata"),
    ("Iran Standard Time", "Asia/Tehran"),
    ("Israel Standard Time", "Asia/Jerusalem"),
    ("Jordan Standard Time", "Asia/Amman"),
    ("Kaliningrad Standard Time", "Europe/Kaliningrad"),
    ("Kamchatka Standard Time", "Asia/Kamchatka"),
    ("Korea Standard Time", "Asia/Seoul"),
    ("Libya Standard Time", "Africa/Tripoli"),
    ("Line Islands Standard Time", "Pacific/Kiritimati"),
    ("Lord Howe Standard Time", "Australia/Lord_Howe"),
    ("Magadan Standard Time", "Asia/Magadan"),
    ("Magallanes Standard Time", "America/Punta_Arenas"),
    ("Manitoba Standard Time", "America/Winnipeg"),
    ("Marquesas Standard Time", "Pacific/Marquesas"),
    ("Mauritius Standard Time", "Indian/Mauritius"),
    ("Mid-Atlantic Standard Time", "Etc/GMT+2"),
    ("Middle East Standard Time", "Asia/Beirut"),
    ("Montevideo Standard Time", "America/Montevideo"),
    ("Morocco Standard Time", "Africa/Casablanca"),
    ("Mountain Standard Time", "America/Denver"),
    ("Mountain Standard Time (Mexico)", "America/Chihuahua"),
    ("Myanmar Standard Time", "Asia/Yangon"),
    ("N. Central Asia Standard Time", "Asia/Novosibirsk"),
    ("Namibia Standard Time", "Africa/Windhoek"),
    ("Nepal Standard Time", "Asia/Kathmandu"),
    ("New Zealand Standard Time", "Pacific/Auckland"),
    ("Newfoundland Standard Time", "America/St_Johns"),
    ("Norfolk Standard Time", "Pacific/Norfolk"),
    ("North Asia East Standard Time", "Asia/Irkutsk"),
    ("North Asia Standard Time", "Asia/Krasnoyarsk"),
    ("North Korea Standard Time", "Asia/Pyongyang"),
    ("Omsk Standard Time", "Asia/Omsk"),
    ("Pacific SA Standard Time", "America/Santiago"),
    ("Pacific Standard Time", "America/Los_Angeles"),
    ("Pacific Standard Time (Mexico)", "America/Tijuana"),
    ("Pakistan Standard Time", "Asia/Karachi"),
    ("Paraguay Standard Time", "America/Asuncion"),
    ("Qyzylorda Standard Time", "Asia/Qyzylorda"),
    ("Romance Standard Time", "Europe/Paris"),
    ("Russia Time Zone 10", "Asia/Srednekolymsk"),
    ("Russia Time Zone 11", "Asia/Kamchatka"),
    ("Russia Time Zone 3", "Europe/Samara"),
    ("Russian Standard Time", "Europe/Moscow"),
    ("SA Eastern Standard Time", "America/Cayenne"),
    ("SA Pacific Standard Time", "America/Bogota"),
    ("SA Western Standard Time", "America/La_Paz"),
    ("SE Asia Standard Time", "Asia/Bangkok"),
    ("Saint Pierre Standard Time", "America/Miquelon"),
    ("Sakhalin Standard Time", "Asia/Sakhalin"),
    ("Samoa Standard Time", "Pacific/Apia"),
    ("Sao Tome Standard Time", "Africa/Sao_Tome"),
    ("Saratov Standard Time", "Europe/Saratov"),
    ("Singapore Standard Time", "Asia/Singapore"),
    ("South Africa Standard Time", "Africa/Johannesburg"),
    ("South Sudan Standard Time", "Africa/Juba"),
    ("Sri Lanka Standard Time", "Asia/Colombo"),
    ("Sudan Standard Time", "Africa/Khartoum"),
    ("Syria Standard Time", "Asia/Damascus"),
    ("Taipei Standard Time", "Asia/Taipei"),
    ("Tasmania Standard Time", "Australia/Hobart"),
    ("Tocantins Standard Time", "America/Araguaina"),
    ("Tokyo Standard Time", "Asia/Tokyo"),
    ("Tomsk Standard Time", "Asia/Tomsk"),
    ("Tonga Standard Time", "Pacific/Tongatapu"),
    ("Transbaikal Standard Time", "Asia/Chita"),
    ("Turkey Standard Time", "Europe/Istanbul"),
    ("Turks And Caicos Standard Time", "America/Grand_Turk"),
    ("US Eastern Standard Time", "America/Indiana/Indianapolis"),
    ("US Mountain Standard Time", "America/Phoenix"),
    ("UTC", "Etc/UTC"),
    ("UTC+12", "Etc/GMT-12"),
    ("UTC+13", "Etc/GMT-13"),
    ("UTC-02", "Etc/GMT+2"),
    ("UTC-08", "Etc/GMT+8"),
    ("UTC-09", "Etc/GMT+9"),
    ("UTC-11", "Etc/GMT+11"),
    ("Ulaanbaatar Standard Time", "Asia/Ulaanbaatar"),
    ("Venezuela Standard Time", "America/Caracas"),
    ("Vladivostok Standard Time", "Asia/Vladivostok"),
    ("Volgograd Standard Time", "Europe/Volgograd"),
    ("W. Australia Standard Time", "Australia/Perth"),
    ("W. Central Africa Standard Time", "Africa/Lagos"),
    ("W. Europe Standard Time", "Europe/Berlin"),
    ("W. Mongolia Standard Time", "Asia/Hovd"),
    ("West Asia Standard Time", "Asia/Tashkent"),
    ("West Bank Standard Time", "Asia/Hebron"),
    ("West Pacific Standard Time", "Pacific/Port_Moresby"),
    ("Yakutsk Standard Time", "Asia/Yakutsk"),
    ("Yukon Standard Time", "America/Whitehorse"),
];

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
    fn all_names_in_the_table_exist() {
        for (windows, iana) in ZONES {
            assert!(iana.parse::<Tz>().is_ok(), "{windows}: {iana}");
        }
        assert_eq!(
            from_windows_name("W. Europe Standard Time"),
            Some(Tz::Europe__Berlin)
        );
        assert_eq!(from_windows_name("Nowhere"), None);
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
