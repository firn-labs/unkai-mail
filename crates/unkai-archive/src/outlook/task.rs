//! Outlook tasks as iCalendar objects (MS-OXOTASK).

use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
use unkai_caldav::{VtodoOptions, build_vtodo_ics_with};
use unkai_core::models::Task;

use super::contact::{clean_text, nearest_day};
use super::item::{CREATED, Item, KEYWORDS, MODIFIED, Prop, Set, is_private, stable_uuid};
use super::subject;

const SUBJECT: Prop = Prop::Tag(0x0037);
const IMPORTANCE: Prop = Prop::Tag(0x0017);
const STATUS: Prop = task(0x8101);
const PERCENT_COMPLETE: Prop = task(0x8102);
const START: Prop = task(0x8104);
const DUE: Prop = task(0x8105);
const COMPLETED: Prop = task(0x810F);
const IS_COMPLETE: Prop = task(0x811C);

const fn task(id: u32) -> Prop {
    Prop::Named(Set::Task, id)
}

/// Of a recurring task this is the one that is due next: the rule is
/// left out, because Unkai has no recurring tasks.  Reminders are left
/// out too, most of them are long past.
pub fn task_to_ics(item: &dyn Item, body: Option<String>) -> String {
    let is_complete = item.boolean(IS_COMPLETE) == Some(true) || item.integer(STATUS) == Some(2);
    // All dates are days.
    let day = |prop| item.time(prop).map(nearest_day);
    let at = |day: NaiveDate, hour| {
        let time = NaiveTime::from_hms_opt(hour, 0, 0).unwrap_or_default();
        day.and_time(time).and_utc()
    };
    let due = day(DUE);
    let percent = item.float(PERCENT_COMPLETE).unwrap_or(0.0).clamp(0.0, 1.0);
    let percent = if is_complete {
        100
    } else {
        (percent * 100.0).round() as u8
    };
    let modified = item.time(MODIFIED);
    let status = match item.integer(STATUS) {
        _ if is_complete => "COMPLETED",
        Some(1) => "IN-PROCESS",
        // Not started, waiting for someone, or put off.
        _ => "NEEDS-ACTION",
    };
    let task = Task {
        uid: uid(item),
        task_list_id: String::new(),
        href: String::new(),
        etag: String::new(),
        summary: clean_text(item.string(SUBJECT).map(subject)).unwrap_or_default(),
        description: clean_text(body),
        status: status.into(),
        priority: match item.integer(IMPORTANCE) {
            Some(2) => 1,
            Some(0) => 9,
            _ => 0,
        },
        due: due.map(|day| at(day, 0)),
        due_is_day: due.is_some(),
        // This has to be a moment.  At noon the day is the same nearly
        // everywhere.
        completed: day(COMPLETED)
            .map(|day| at(day, 12))
            .or(modified)
            .filter(|_| is_complete),
        created: item.time(CREATED),
        last_modified: modified,
        url: None,
        categories: item.strings(KEYWORDS),
        ics_raw: String::new(),
    };
    build_vtodo_ics_with(
        &task,
        &VtodoOptions {
            // A task can't be due before it starts.
            start: day(START).filter(|start| due.is_none_or(|due| *start <= due)),
            percent_complete: (percent > 0).then_some(percent),
            private: is_private(item),
            ..Default::default()
        },
    )
}

fn uid(item: &dyn Item) -> String {
    if let Some(id) = stable_uuid(item) {
        return format!("urn:uuid:{id}");
    }
    let micros = |time: Option<DateTime<Utc>>| time.map_or(0, |t| t.timestamp_micros());
    let title: String = item
        .string(SUBJECT)
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(40)
        .collect();
    format!(
        "outlook-task-{}-{}-{title}",
        micros(item.time(CREATED)),
        micros(item.time(DUE))
    )
}

#[cfg(test)]
mod tests {
    use super::super::item::tests::{FakeItem, Value};
    use super::*;
    use unkai_caldav::parse_vtodo_ics;

    fn convert(values: &[(Prop, Value)]) -> (String, Task) {
        let ics = task_to_ics(&FakeItem::new(values), Some("Line 1\r\nLine 2".into()));
        let task = parse_vtodo_ics(&ics, "", "", "").unwrap().remove(0);
        (ics, task)
    }

    #[test]
    fn keeps_days_and_progress() {
        let (ics, task) = convert(&[
            (SUBJECT, Value::Text("Tax return")),
            (START, Value::Time("2024-05-01T00:00:00Z")),
            // Midnight in Berlin, as some programs write it.
            (DUE, Value::Time("2024-05-30T22:00:00Z")),
            (STATUS, Value::Number(1)),
            (PERCENT_COMPLETE, Value::Float(0.25)),
            (IMPORTANCE, Value::Number(2)),
            (KEYWORDS, Value::Text("Money")),
            (Prop::Tag(0x0036), Value::Number(2)),
            (Prop::Tag(0x300B), Value::Data(vec![7; 16])),
        ]);
        for line in [
            "DTSTART;VALUE=DATE:20240501\r\n",
            "DUE;VALUE=DATE:20240531\r\n",
            "PERCENT-COMPLETE:25\r\n",
            "CLASS:PRIVATE\r\n",
        ] {
            assert!(ics.contains(line), "{line} is missing in {ics}");
        }
        assert_eq!(task.uid, "urn:uuid:07070707-0707-0707-0707-070707070707");
        assert_eq!(task.summary, "Tax return");
        assert_eq!(task.description.as_deref(), Some("Line 1\nLine 2"));
        assert_eq!((task.status.as_str(), task.priority), ("IN-PROCESS", 1));
        assert_eq!(task.due.unwrap().to_string(), "2024-05-31 00:00:00 UTC");
        assert!(task.due_is_day);
        assert_eq!(task.categories, ["Money"]);
        assert!(task.completed.is_none());
    }

    #[test]
    fn completed_tasks_stay_completed() {
        let (ics, task) = convert(&[
            (IS_COMPLETE, Value::Flag(true)),
            (COMPLETED, Value::Time("2024-03-02T00:00:00Z")),
            (START, Value::Time("2024-04-01T00:00:00Z")),
            (DUE, Value::Time("2024-03-01T00:00:00Z")),
        ]);
        assert!(task.is_completed());
        assert_eq!(
            task.completed.unwrap().to_string(),
            "2024-03-02 12:00:00 UTC"
        );
        assert!(ics.contains("PERCENT-COMPLETE:100"));
        assert!(!ics.contains("DTSTART"), "it would be after the due date");
    }

    #[test]
    fn a_task_with_nothing_but_a_title_is_fine() {
        let (ics, task) = convert(&[(SUBJECT, Value::Text("Call Ada"))]);
        assert_eq!(task.uid, "outlook-task-0-0-CallAda");
        assert_eq!((task.status.as_str(), task.priority), ("NEEDS-ACTION", 0));
        assert!(task.due.is_none() && !ics.contains("PERCENT"));
    }
}
