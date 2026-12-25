//! Unkai CalDAV — calendar sync via the CalDAV protocol.
//!
//! Provides calendar event retrieval and sync with CalDAV servers,
//! including Nextcloud Calendar. Mirrors the architecture of
//! `unkai-carddav` (see its top-level comment): hand-rolled DAV
//! requests with `reqwest` + `quick-xml`, RFC 6578 `sync-collection`
//! for incremental sync, and a pure-parser `ical` module that turns
//! `text/calendar` bodies into flat `CalendarEvent`s.
//!
//! # Scope
//!
//! - Discovery + sync-collection + calendar-multiget (read-only).
//! - One `CalendarEvent` row per VEVENT in the cache — masters and
//!   `RECURRENCE-ID` overrides land as separate rows sharing a UID.
//!   The [`expand`] module then turns a master + overrides + a
//!   date window into concrete occurrences for the UI.
//! - UTC, all-day, and named-TZID events (see [`time_zone`]) all
//!   resolve accurately. Only unknown TZIDs fall back to UTC (logged at
//!   `warn`).
//! - Write path covers VEVENT create / update / delete via PUT /
//!   DELETE with `If-Match` etags (RFC 5545 + RFC 4918 §10.5). The
//!   editor builds a `CalendarEvent`, [`ical::build_ics`] renders it,
//!   and [`write::create_event`] / [`write::update_event`] PUTs it.

pub mod calendars;
pub mod discovery;
mod edit;
pub mod expand;
pub mod freebusy;
pub mod ical;
mod probe;
pub mod sync;
pub mod tasks;
pub mod time_zone;
pub mod write;

pub use calendars::{create_calendar, delete_calendar, update_calendar};
pub use discovery::{Calendar, list_calendars, resolve_calendar_home};
pub use edit::{
    NewSeries, SeriesEdit, SeriesScope, edit_event, edit_series, edit_task, organizer_address,
    remove_from_series,
};
pub use expand::{expand_event, expand_events};
pub use freebusy::{BusyKind, BusyPeriod, nc_principal_home, query_free_busy};
pub use ical::{build_ics, parse_ics};
pub use probe::probe_calendar_writable;
pub use sync::{CalendarSyncDelta, RawEvent, sync_calendar};
pub use tasks::{
    RawTask, TaskSyncDelta, VtodoOptions, build_vtodo_ics, build_vtodo_ics_with, create_task,
    delete_task, list_task_lists, parse_vtodo_ics, sync_tasks, update_task,
};
pub use write::{
    WriteOutcome, create_event, delete_event, delete_event_silent, delete_new_event, update_event,
};
