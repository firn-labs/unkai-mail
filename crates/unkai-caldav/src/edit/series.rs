//! Changing a series: a single occurrence, all from one on, or all.
//!
//! An occurrence is named by its original start, also after it was moved.
//! Everything that refers to occurrences (`EXDATE`, `RDATE`,
//! `RECURRENCE-ID`, `UNTIL`) has to move along with the series, or deleted
//! occurrences come back and changed ones show up twice.

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, Utc};
use chrono_tz::Tz;
use serde::Deserialize;

use unkai_core::UnkaiError;
use unkai_core::content_line::{Property, split_head};
use unkai_core::models::CalendarEvent;

use super::{Entry, Object, Piece, address_in, edit_event, is_date, read};
use crate::expand;
use crate::ical::{format_utc_dt, is_all_day_window, parse_datetime_list};
use crate::time_zone;

/// Which part of a series a change applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SeriesScope {
    /// Only this occurrence.
    #[default]
    This,
    /// This one and all after it.
    Following,
    All,
}

/// What an edit makes of an object.
#[derive(Debug)]
pub struct SeriesEdit {
    /// The new text of the object.
    pub body: String,
    /// The series the edited occurrences are in now, if they left theirs.
    pub new_series: Option<NewSeries>,
}

#[derive(Debug)]
pub struct NewSeries {
    pub uid: String,
    pub ics: String,
}

/// Like [`edit_event`], for the part of the series `scope` says.
/// `after.recurrence_id` is the occurrence the user had open.
pub fn edit_series(
    ics: &str,
    before: &CalendarEvent,
    after: &CalendarEvent,
    scope: SeriesScope,
    organizer_email: &str,
    organizer_name: Option<&str>,
) -> Result<SeriesEdit, UnkaiError> {
    let whole = |body| SeriesEdit {
        body,
        new_series: None,
    };
    let mut object = Object::parse(ics, "VEVENT");
    let series = Series::of(&mut object).filter(Series::repeats);
    let (Some(series), false) = (series, scope == SeriesScope::This) else {
        // Also if we were only invited to single occurrences.
        return edit_event(ics, before, after, organizer_email, organizer_name).map(whole);
    };
    let me = (organizer_email, organizer_name);
    if let (SeriesScope::Following, Some(from)) = (scope, after.recurrence_id)
        && series.begins_before(&mut object, from)
    {
        let (old, mut new) = split(&object, &series, from)?;
        if !change_all(&mut new, before, after, me)? {
            return Ok(whole(ics.to_string()));
        }
        let uid = format!("urn:uuid:{}", uuid::Uuid::new_v4());
        for entry in new.entries() {
            entry.set("UID", Some(format!("UID:{uid}")));
            entry.set("SEQUENCE", Some("SEQUENCE:0".into()));
        }
        let mut old = old;
        old.event(None)?.stamp(organizer_email);
        return Ok(SeriesEdit {
            body: old.render(),
            new_series: Some(NewSeries {
                uid,
                ics: new.render(),
            }),
        });
    }
    let changed = change_all(&mut object, before, after, me)?;
    Ok(whole(if changed {
        object.render()
    } else {
        ics.to_string()
    }))
}

/// Delete a part of a series.  `None` if nothing would be left and the
/// whole object has to be deleted.
pub fn remove_from_series(
    ics: &str,
    occurrence: DateTime<Utc>,
    scope: SeriesScope,
) -> Result<Option<String>, UnkaiError> {
    if scope == SeriesScope::All {
        return Ok(None);
    }
    let mut object = Object::parse(ics, "VEVENT");
    let changed = object.event(Some(occurrence)).is_ok();
    let Some(series) = Series::of(&mut object) else {
        // We were only invited to single occurrences.
        if !changed {
            return Err(gone());
        }
        object.keep_occurrences(|at| match scope {
            SeriesScope::This => at != occurrence,
            _ => at < occurrence,
        });
        let any_left = object.entries().next().is_some();
        return Ok(any_left.then(|| object.render()));
    };
    if !changed && !series.occurs(occurrence) {
        return Err(gone());
    }
    if scope == SeriesScope::Following {
        if !series.begins_before(&mut object, occurrence) {
            return Ok(None);
        }
        let (mut old, _) = split(&object, &series, occurrence)?;
        old.event(None)?.stamp("");
        return Ok(Some(old.render()));
    }

    object.keep_occurrences(|at| at != occurrence);
    // Without this the series would show the original occurrence again.
    if !series.is_excluded(occurrence) {
        let master = object.event(None)?;
        let start = master.line("DTSTART").unwrap_or_default().to_string();
        master
            .properties
            .push(same_form("EXDATE", occurrence, &start));
        master.stamp("");
    }
    let changed_left = object.entries().any(|entry| entry.has("RECURRENCE-ID"));
    let is_empty = Series::of(&mut object).is_some_and(|series| series.is_empty());
    Ok((changed_left || !is_empty).then(|| object.render()))
}

/// Who invited to the event, if anybody did.
pub fn organizer_address(ics: &str) -> Option<String> {
    let mut object = Object::parse(ics, "VEVENT");
    let line = object.entries().find_map(|entry| entry.line("ORGANIZER"));
    line.map(address_in)
}

/// Give a single occurrence an entry of its own, so that it can differ.
pub(super) fn add_occurrence(object: &mut Object, at: DateTime<Utc>) -> Result<(), UnkaiError> {
    let series = Series::of(object).ok_or_else(gone)?;
    if !series.occurs(at) || series.is_excluded(at) {
        return Err(gone());
    }
    let mut entry = object.event(None)?.clone();
    let start = entry.line("DTSTART").unwrap_or_default().to_string();
    for name in ["RRULE", "EXRULE", "RDATE", "EXDATE"] {
        entry.remove(name);
    }
    entry.begin_at(at, &series);
    entry
        .properties
        .push(same_form("RECURRENCE-ID", at, &start));
    let last = object
        .pieces
        .iter()
        .rposition(|piece| matches!(piece, Piece::Entry(_)));
    let end = last.map_or(0, |last| last + 1);
    object.pieces.insert(end, Piece::Entry(entry));
    Ok(())
}

fn gone() -> UnkaiError {
    UnkaiError::Other("This event no longer exists. Refresh the calendar.".into())
}

fn cannot_move() -> UnkaiError {
    UnkaiError::Other(
        "This series repeats by a rule that can't be moved to this time. \
         Change only this event instead."
            .into(),
    )
}

/// When a series happens.
struct Series {
    master: CalendarEvent,
    tzid: Option<String>,
}

impl Series {
    fn of(object: &mut Object) -> Option<Self> {
        let entry = object.event(None).ok()?;
        let start = Property::parse(entry.line("DTSTART")?)?;
        Some(Self {
            master: read(&entry.properties, &[])?,
            tzid: start.param("TZID").map(str::to_string),
        })
    }

    fn zone(&self) -> Option<Tz> {
        time_zone::find(self.tzid.as_deref()?)
    }

    fn repeats(&self) -> bool {
        self.master.rrule.is_some() || !self.master.rdate.is_empty()
    }

    /// All starts in order.  Nothing if the rule can't be read.
    fn starts(&self) -> impl Iterator<Item = DateTime<Utc>> {
        let starts = expand::starts(&self.master, self.tzid.as_deref()).ok();
        starts.into_iter().flatten()
    }

    /// The same without the dates listed one by one.
    fn rule_only(&self) -> Self {
        let mut master = self.master.clone();
        (master.rdate, master.exdate) = (Vec::new(), Vec::new());
        Self {
            master,
            tzid: self.tzid.clone(),
        }
    }

    /// Is there an occurrence at this time, or was one before it was
    /// deleted?
    fn occurs(&self, at: DateTime<Utc>) -> bool {
        if !self.repeats() {
            return false;
        }
        let listed = self.master.rdate.contains(&at);
        listed || self.rule_only().starts().find(|start| *start >= at) == Some(at)
    }

    fn is_excluded(&self, at: DateTime<Utc>) -> bool {
        self.master.exdate.contains(&at)
    }

    fn is_empty(&self) -> bool {
        let starts = expand::starts(&self.master, self.tzid.as_deref());
        self.repeats() && starts.is_ok_and(|mut starts| starts.next().is_none())
    }

    /// Would anything be left if the series ended before this time?
    fn begins_before(&self, object: &mut Object, at: DateTime<Utc>) -> bool {
        self.starts().next().is_some_and(|first| first < at)
            || object
                .entries()
                .filter_map(|entry| entry.recurrence_id())
                .any(|changed| changed < at)
    }
}

impl Object {
    /// Remove the changed occurrences that `keep` refuses.
    fn keep_occurrences(&mut self, keep: impl Fn(DateTime<Utc>) -> bool) {
        self.pieces.retain(|piece| match piece {
            Piece::Entry(entry) => entry.recurrence_id().is_none_or(&keep),
            Piece::Line(_) => true,
        });
    }
}

impl Entry {
    /// Change every time in the properties of this name.  Without a time
    /// left, the property goes.
    fn map_times(&mut self, name: &str, change: impl Fn(DateTime<Utc>) -> Option<DateTime<Utc>>) {
        let lines = std::mem::take(&mut self.properties);
        self.properties = lines
            .into_iter()
            .filter_map(|line| {
                if super::name_of(&line).eq_ignore_ascii_case(name) {
                    map_times(line, &change)
                } else {
                    Some(line)
                }
            })
            .collect();
    }

    /// Move the master's time to one of its occurrences.
    fn begin_at(&mut self, at: DateTime<Utc>, series: &Series) {
        let by = at - series.master.start;
        for name in ["DTSTART", "DTEND"] {
            self.map_times(name, |time| time.checked_add_signed(by));
        }
    }
}

fn map_times(
    line: String,
    change: impl Fn(DateTime<Utc>) -> Option<DateTime<Utc>>,
) -> Option<String> {
    let Some(property) = Property::parse(&line) else {
        return Some(line);
    };
    let times = match parse_datetime_list(&property, &property.value) {
        // Periods and damaged times stay as they are.
        Ok(times) if !times.is_empty() && !property.value.contains('/') => times,
        _ => return Some(line),
    };
    let changed: Vec<String> = times
        .into_iter()
        .filter_map(change)
        .map(|time| digits(time, &line))
        .collect();
    let (head, _) = split_head(&line)?;
    (!changed.is_empty()).then(|| format!("{head}:{}", changed.join(",")))
}

/// A property with a time that is written like the one in `like`.
///
/// Unlike `time_line` it keeps the form also if we don't know the zone:
/// other programs only recognise an occurrence in the form of the series.
fn same_form(name: &str, time: DateTime<Utc>, like: &str) -> String {
    let head = split_head(like).map_or("", |(head, _)| head);
    let params = head.find(';').map_or("", |at| &head[at..]);
    format!("{name}{params}:{}", digits(time, like))
}

fn digits(time: DateTime<Utc>, like: &str) -> String {
    let property = Property::parse(like);
    let first = property.as_ref().and_then(|p| p.value.split(',').next());
    let first = first.unwrap_or("Z").trim();
    if first.len() == 8 {
        return time.format("%Y%m%d").to_string();
    }
    if first.ends_with(['Z', 'z']) {
        return format_utc_dt(&time);
    }
    let zone = property.as_ref().and_then(|p| p.param("TZID"));
    let local = to_local(time, zone.and_then(time_zone::find));
    local.format("%Y%m%dT%H%M%S").to_string()
}

fn to_local(time: DateTime<Utc>, zone: Option<Tz>) -> NaiveDateTime {
    zone.map_or(time.naive_utc(), |zone| {
        time.with_timezone(&zone).naive_local()
    })
}

/// Divide a series into what is before `from` and the rest.
fn split(
    object: &Object,
    series: &Series,
    from: DateTime<Utc>,
) -> Result<(Object, Object), UnkaiError> {
    // What the rule produces, without the dates listed one by one.
    let (mut before, mut at_from, mut later) = (0_u32, false, false);
    for start in series.rule_only().starts() {
        if start > from {
            later = true;
            break;
        }
        before += u32::from(start < from);
        at_from |= start == from;
    }
    if !at_from && !series.master.rdate.contains(&from) {
        return Err(gone());
    }
    if later && !at_from {
        // The rule can't go on from a date that isn't its own.
        return Err(UnkaiError::Other(
            "The series can't be divided at an extra date. Change only this event instead.".into(),
        ));
    }
    let rule = series.master.rrule.as_deref().unwrap_or_default();

    let mut old = object.clone();
    old.keep_occurrences(|at| at < from);
    let master = old.event(None)?;
    if at_from {
        let start = master.line("DTSTART").unwrap_or_default().to_string();
        master.set(
            "RRULE",
            Some(format!("RRULE:{}", ended(rule, from, &start))),
        );
    }
    for name in ["RDATE", "EXDATE"] {
        master.map_times(name, |time| Some(time).filter(|time| *time < from));
    }

    let mut new = object.clone();
    new.keep_occurrences(|at| at >= from);
    let master = new.event(None)?;
    let rest = at_from.then(|| format!("RRULE:{}", without_first(rule, before)));
    master.set("RRULE", rest);
    // The first one is the new DTSTART.
    master.map_times("RDATE", |time| Some(time).filter(|time| *time > from));
    master.map_times("EXDATE", |time| Some(time).filter(|time| *time >= from));
    master.begin_at(from, series);
    Ok((old, new))
}

fn rule_parts(rule: &str) -> impl Iterator<Item = (String, &str)> {
    rule.split(';')
        .filter_map(|part| part.split_once('='))
        .map(|(name, value)| (name.trim().to_ascii_uppercase(), value.trim()))
}

fn join_rule<V: std::fmt::Display>(parts: impl Iterator<Item = (String, V)>) -> String {
    let parts: Vec<_> = parts.map(|(name, v)| format!("{name}={v}")).collect();
    parts.join(";")
}

/// The rule up to the last occurrence before `end`.
fn ended(rule: &str, end: DateTime<Utc>, start: &str) -> String {
    let until = if is_date(start) {
        (end - Duration::days(1)).format("%Y%m%d").to_string()
    } else {
        let last = end - Duration::seconds(1);
        let floating = !start.trim_end().ends_with(['Z', 'z'])
            && Property::parse(start).is_some_and(|start| start.param("TZID").is_none());
        // With a time zone it has to be in UTC.
        if floating {
            digits(last, start)
        } else {
            format_utc_dt(&last)
        }
    };
    let kept = rule_parts(rule).filter(|(name, _)| !matches!(name.as_str(), "COUNT" | "UNTIL"));
    format!("{};UNTIL={until}", join_rule(kept))
}

/// The rule for what comes after the first `n` occurrences.
fn without_first(rule: &str, n: u32) -> String {
    join_rule(rule_parts(rule).map(|(name, value)| {
        let count = value.parse::<u32>().ok().filter(|_| name == "COUNT");
        let value = count.map_or(value.to_string(), |all| {
            all.saturating_sub(n).max(1).to_string()
        });
        (name, value)
    }))
}

/// Do to the whole series what the user did to one occurrence.  Returns
/// whether anything changed.
fn change_all(
    object: &mut Object,
    before: &CalendarEvent,
    after: &CalendarEvent,
    (email, name): (&str, Option<&str>),
) -> Result<bool, UnkaiError> {
    let mut opened = after.recurrence_id;
    let moved = (before.start, before.end) != (after.start, after.end);
    if moved {
        opened = move_all(object, before, after)?;
    }
    // The series has its own times, which are done.
    let same_time = CalendarEvent {
        start: before.start,
        end: before.end,
        ..after.clone()
    };
    let master = object.event(None)?;
    if !master.apply(before, &same_time) && !moved {
        return Ok(false);
    }
    master.finish(email, name);
    for entry in object.entries().filter(|entry| entry.has("RECURRENCE-ID")) {
        // The user saw this one, so it gets the change as well.
        let is_opened = opened.is_some() && entry.recurrence_id() == opened;
        if (is_opened && entry.apply(before, after)) || moved {
            entry.finish(email, name);
        }
    }
    Ok(true)
}

/// Moves times by the same amount on the clock, so that a change of the
/// clocks in between doesn't matter.
struct Shift {
    zone: Option<Tz>,
    by: Duration,
}

impl Shift {
    fn apply(&self, time: DateTime<Utc>) -> DateTime<Utc> {
        let local = to_local(time, self.zone) + self.by;
        self.zone
            .map_or(local.and_utc(), |zone| time_zone::to_utc(local, zone))
    }

    fn day(&self, time: DateTime<Utc>) -> NaiveDate {
        to_local(time, self.zone).date()
    }
}

/// Returns where the opened occurrence is now.
fn move_all(
    object: &mut Object,
    before: &CalendarEvent,
    after: &CalendarEvent,
) -> Result<Option<DateTime<Utc>>, UnkaiError> {
    let is_all_day = |event: &CalendarEvent| is_all_day_window(event.start, event.end);
    if is_all_day(before) != is_all_day(after) {
        return Err(UnkaiError::Other(
            "A series can't change between all-day and timed. Change only this event instead."
                .into(),
        ));
    }
    let old = Series::of(object).ok_or_else(gone)?;
    let zone = old.zone();
    let shift = Shift {
        zone,
        by: to_local(after.start, zone) - to_local(before.start, zone),
    };
    let start = shift.apply(old.master.start);
    let longer = (after.end - after.start) - (before.end - before.start);
    let mut length = old.master.end - old.master.start + longer;
    if length < Duration::zero() {
        length = after.end - after.start;
    }
    // An all-day event ends before the next day, we count its last second.
    let rest = Duration::seconds(i64::from(is_all_day(&old.master)));

    let master = object.event(None)?;
    if let Some(rule) = &old.master.rrule {
        let days = (before.start, after.start);
        let rule = shifted_rule(rule, &shift, old.master.start, days).ok_or_else(cannot_move)?;
        master.set("RRULE", Some(format!("RRULE:{rule}")));
    }
    let start_line = master.line("DTSTART").unwrap_or_default().to_string();
    if master.has("DTEND") || longer != Duration::zero() {
        let like = master.line("DTEND").unwrap_or(&start_line).to_string();
        master.remove("DURATION");
        master.set(
            "DTEND",
            Some(same_form("DTEND", start + length + rest, &like)),
        );
    }
    master.set("DTSTART", Some(same_form("DTSTART", start, &start_line)));
    for name in ["RDATE", "EXDATE"] {
        master.map_times(name, |time| Some(shift.apply(time)));
    }
    for entry in object.entries() {
        let Some(original) = entry.recurrence_id() else {
            continue;
        };
        // One that was moved on its own stays where the user put it.
        if read(&entry.properties, &[]).is_some_and(|event| event.start == original) {
            for name in ["DTSTART", "DTEND"] {
                entry.map_times(name, |time| Some(shift.apply(time)));
            }
        }
        entry.map_times("RECURRENCE-ID", |time| Some(shift.apply(time)));
    }

    // Better refuse than write a rule that means other days.
    let new = Series::of(object).ok_or_else(gone)?;
    let fits = |time| !old.occurs(time) || new.occurs(shift.apply(time));
    let opened = after.recurrence_id;
    if !fits(old.master.start) || !opened.is_none_or(fits) {
        return Err(cannot_move());
    }
    Ok(opened.map(|time| shift.apply(time)))
}

/// The rule after moving the series.  `None` if it can't say that.
/// `edited` is the start of the edited occurrence, before and after.
fn shifted_rule(
    rule: &str,
    shift: &Shift,
    start: DateTime<Utc>,
    edited: (DateTime<Utc>, DateTime<Utc>),
) -> Option<String> {
    let find = |wanted: &str| rule_parts(rule).find(|(name, _)| name == wanted);
    let freq = find("FREQ").map_or(String::new(), |(_, value)| value.to_ascii_uppercase());
    let every = find("INTERVAL").map_or("1", |(_, value)| value);
    let (old, new) = (shift.day(start), shift.day(shift.apply(start)));
    let days = (new - old).num_days();
    let new_time = shift.by != Duration::days(days);
    let same_month = |a: NaiveDate, b: NaiveDate| (a.year(), a.month()) == (b.year(), b.month());
    // Months differ in length, so the exceptions would end up on other days.
    if freq == "MONTHLY"
        && !(same_month(old, new) && same_month(shift.day(edited.0), shift.day(edited.1)))
    {
        return None;
    }

    let mut parts = Vec::new();
    for (name, value) in rule_parts(rule) {
        let value = match name.as_str() {
            "UNTIL" => shifted_until(value, shift, days)?,
            "BYHOUR" | "BYMINUTE" | "BYSECOND" if new_time => return None,
            _ if days == 0 => value.to_string(),
            "BYDAY" => {
                let several = value.contains(',');
                let fits = freq == "DAILY" || (freq == "WEEKLY" && !(several && every != "1"));
                let days = value.split(',').map(|day| later_weekday(day, days));
                days.collect::<Option<Vec<_>>>().filter(|_| fits)?.join(",")
            }
            "BYMONTHDAY" if value.parse() == Ok(old.day()) => new.day().to_string(),
            "BYMONTH" if freq == "YEARLY" && value.parse() == Ok(old.month()) => {
                new.month().to_string()
            }
            "BYMONTH" if freq == "MONTHLY" => value.to_string(),
            by if by.starts_with("BY") => return None,
            _ => value.to_string(),
        };
        parts.push((name, value));
    }
    // A rule we can't read stays as it is.
    if parts.is_empty() {
        return Some(rule.to_string());
    }
    Some(join_rule(parts.into_iter()))
}

fn shifted_until(value: &str, shift: &Shift, days: i64) -> Option<String> {
    if value.len() == 8 {
        let day = NaiveDate::parse_from_str(value, "%Y%m%d").ok()?;
        let day = day.checked_add_signed(Duration::days(days))?;
        return Some(day.format("%Y%m%d").to_string());
    }
    let utc = value.strip_suffix(['Z', 'z']);
    let time = NaiveDateTime::parse_from_str(utc.unwrap_or(value), "%Y%m%dT%H%M%S").ok()?;
    if utc.is_some() {
        return Some(format_utc_dt(&shift.apply(time.and_utc())));
    }
    let time = time.checked_add_signed(shift.by)?;
    Some(time.format("%Y%m%dT%H%M%S").to_string())
}

/// `None` for days like `2TU`, the second Tuesday.
fn later_weekday(day: &str, by: i64) -> Option<&'static str> {
    const DAYS: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];
    let at = DAYS
        .iter()
        .position(|d| d.eq_ignore_ascii_case(day.trim()))?;
    let at = (i64::try_from(at).ok()? + by).rem_euclid(7);
    DAYS.get(usize::try_from(at).ok()?).copied()
}

#[cfg(test)]
mod tests;
