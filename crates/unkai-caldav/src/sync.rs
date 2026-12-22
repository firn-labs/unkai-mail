//! Incremental sync of one CalDAV calendar. The protocol is in
//! `unkai_dav::sync`; this module turns the bodies into events.
//!
//! # What we return
//!
//! A `CalendarSyncDelta` with:
//!   - `upserts` — one `RawEvent` per changed calendar object. Each
//!     may contain zero or more VEVENTs (one object = one file, but a
//!     recurring series can bundle master + overrides).
//!   - `deleted_hrefs` — server paths the store should remove.
//!   - `new_sync_token` — opaque, pass back on the next call.
//!
//! Caller responsibility (the Tauri command):
//!   1. Persist `new_sync_token` alongside the calendar row.
//!   2. For each `RawEvent`, loop over `events` and upsert by
//!      `(calendar_id, event.id /* VEVENT UID */)`.
//!   3. Delete cached events whose href matches any entry in
//!      `deleted_hrefs`.

use serde::{Deserialize, Serialize};

use unkai_core::UnkaiError;
use unkai_core::models::CalendarEvent;
use unkai_core::models::TrustedCert;

use unkai_dav::DavService;
use unkai_dav::sync::{Resource, sync_collection};

use crate::ical::parse_ics;

/// One calendar object resource on the server, plus the zero-or-more
/// VEVENTs we parsed out of its iCalendar body.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawEvent {
    /// Absolute URL of the resource (matches `href` in the sync-collection
    /// response, suitable for later PUT/DELETE via `If-Match`).
    pub href: String,
    /// Server etag for the resource — the key concurrency primitive
    /// for a future write path.
    pub etag: String,
    /// The parsed VEVENT(s) in this object. Usually one, but
    /// recurring series can bundle the master + RECURRENCE-ID
    /// overrides into a single file.
    pub events: Vec<CalendarEvent>,
    /// Raw iCalendar text — kept so the store can re-parse later
    /// without re-syncing, same as `vcard_raw` in carddav.
    pub ics_raw: String,
}

/// Result of one sync round.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CalendarSyncDelta {
    pub upserts: Vec<RawEvent>,
    pub deleted_hrefs: Vec<String>,
    pub new_sync_token: Option<String>,
    /// See `unkai_dav::sync::CollectionChanges::unsupported`.
    #[serde(default)]
    pub unsupported: bool,
}

/// Sync a single calendar.
///
/// Pass `prev_sync_token = None` (or an empty string) for the initial
/// pull. The returned `new_sync_token` should be persisted so the
/// next call is incremental.
pub async fn sync_calendar(
    calendar_url: &str,
    username: &str,
    app_password: &str,
    prev_sync_token: Option<&str>,
    trusted_certs: &[TrustedCert],
) -> Result<CalendarSyncDelta, UnkaiError> {
    let changes = sync_collection(
        DavService::CalDav,
        calendar_url,
        username,
        app_password,
        prev_sync_token,
        trusted_certs,
    )
    .await?;
    Ok(CalendarSyncDelta {
        upserts: changes.changed.into_iter().filter_map(to_event).collect(),
        deleted_hrefs: changes.deleted_hrefs,
        new_sync_token: changes.new_sync_token,
        unsupported: changes.unsupported,
    })
}

/// `None` for objects that don't parse: one malformed VEVENT shouldn't
/// break everything else.
fn to_event(resource: Resource) -> Option<RawEvent> {
    match parse_ics(&resource.data) {
        Ok(events) => Some(RawEvent {
            href: resource.href,
            etag: resource.etag,
            events,
            ics_raw: resource.data,
        }),
        Err(e) => {
            tracing::warn!(
                "Skipping unparseable calendar object at {}: {e}",
                resource.href
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use unkai_dav::sync::parse_multiget;

    fn events(xml: &str) -> Vec<RawEvent> {
        parse_multiget(DavService::CalDav, xml, "https://cloud.example.com")
            .unwrap()
            .into_iter()
            .filter_map(to_event)
            .collect()
    }

    #[test]
    fn parses_multiget_with_inline_calendar_data() {
        let xml = r#"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:" xmlns:cal="urn:ietf:params:xml:ns:caldav">
  <d:response>
    <d:href>/dav/cal/e1.ics</d:href>
    <d:propstat>
      <d:prop>
        <d:getetag>"v1"</d:getetag>
        <cal:calendar-data><![CDATA[BEGIN:VCALENDAR
VERSION:2.0
BEGIN:VEVENT
UID:e1@example.com
SUMMARY:Hello
DTSTART:20260420T090000Z
DTEND:20260420T093000Z
END:VEVENT
END:VCALENDAR
]]></cal:calendar-data>
      </d:prop>
      <d:status>HTTP/1.1 200 OK</d:status>
    </d:propstat>
  </d:response>
</d:multistatus>"#;
        let out = events(xml);
        assert_eq!(out.len(), 1);
        let e = &out[0];
        assert_eq!(e.href, "https://cloud.example.com/dav/cal/e1.ics");
        assert_eq!(e.etag, "v1");
        assert_eq!(e.events.len(), 1);
        assert_eq!(e.events[0].id, "e1@example.com");
        assert_eq!(e.events[0].summary, "Hello");
    }

    /// Regression for #479 — the shape sabre/Nextcloud actually emits:
    /// no CDATA, compact XML, `&quot;` etags, and every CRLF of the
    /// iCalendar body encoded as a `&#13;` character reference plus a
    /// literal LF. quick-xml ≥0.37 delivers those references as
    /// separate `GeneralRef` events; dropping them (plus reader-level
    /// text trimming) used to strip every line break, so every fetched
    /// event failed to parse while the sync token still advanced.
    #[test]
    fn parses_multiget_with_char_ref_line_endings() {
        let xml = "<?xml version=\"1.0\"?>\n\
            <d:multistatus xmlns:d=\"DAV:\" xmlns:s=\"http://sabredav.org/ns\" xmlns:cal=\"urn:ietf:params:xml:ns:caldav\">\
            <d:response><d:href>/dav/cal/e9.ics</d:href>\
            <d:propstat><d:prop><d:getetag>&quot;v9&quot;</d:getetag>\
            <cal:calendar-data>BEGIN:VCALENDAR&#13;\nVERSION:2.0&#13;\nBEGIN:VEVENT&#13;\nUID:e9@example.com&#13;\nSUMMARY:Standup&#13;\nDTSTART:20260501T090000Z&#13;\nDTEND:20260501T091500Z&#13;\nEND:VEVENT&#13;\nEND:VCALENDAR&#13;\n</cal:calendar-data>\
            </d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>\
            </d:multistatus>";
        let out = events(xml);
        assert_eq!(
            out.len(),
            1,
            "the event must survive entity-ref line endings"
        );
        let e = &out[0];
        assert_eq!(
            e.etag, "v9",
            "etag quotes arrive as &quot; and must be stripped"
        );
        assert_eq!(e.events.len(), 1);
        assert_eq!(e.events[0].id, "e9@example.com");
        assert_eq!(e.events[0].summary, "Standup");
    }
}
