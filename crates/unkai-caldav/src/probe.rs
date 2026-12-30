//! Finding out whether a calendar really accepts writes (#236).

use reqwest::StatusCode;

use unkai_core::UnkaiError;
use unkai_core::models::TrustedCert;
use unkai_core::url::server_of;
use unkai_dav::DavService;
use unkai_dav::client::{Precondition, build, delete_resource, put};
use unkai_dav::write::read_etag;

/// Definitive read-only probe — PUT a tiny placeholder VEVENT,
/// observe what the server says, and DELETE it on the way out.
///
/// Why an active probe instead of OPTIONS / privilege-set:
///   Both header- and prop-based signals lie on at least one
///   real Sabre/DAV configuration we've seen — `Allow:` returns
///   the resource-type's full method list regardless of ACL,
///   and `<current-user-privilege-set>` either isn't advertised
///   or comes back claiming write privileges that the actual
///   PUT then refuses with 404.  The only signal that matches
///   what the user will hit at save-time is an actual PUT.
///
/// Probe shape:
///   - UID `unkai-readonly-probe-{uuid}` so the resource is
///     uniquely owned by us and recognisable in any orphaned
///     state.
///   - DTSTART / DTEND fixed at `19700101T000000Z` so the event
///     never surfaces in real date-range queries even if the
///     cleanup DELETE silently fails.
///   - SUMMARY says "Unkai read-only probe (auto-deleted)" so
///     a human staring at server logs / orphaned data sees
///     immediately what it is.
///   - No ATTENDEE / ORGANIZER → Sabre/DAV's auto-iTIP never
///     fires, so we never leak a probe-event invitation.
///
/// Returns:
///   - `Ok(true)` — PUT succeeded → calendar is writable.
///     The cleanup DELETE is fired right after; failures there
///     are logged but do not affect the verdict.
///   - `Ok(false)` — PUT returned 403 Forbidden or 404 Not
///     Found.  Sabre/DAV (NC's CalDAV stack) returns 404
///     instead of 403 for ACL-denied resources as a
///     permission-masking pattern, so we treat both as the
///     same signal.
///   - `Err(_)` — probe itself failed (network, auth, HTTP 5xx,
///     unexpected status).  Caller should leave the existing
///     `read_only` flag alone rather than misclassify on a
///     transient blip.
pub async fn probe_calendar_writable(
    calendar_url: &str,
    username: &str,
    app_password: &str,
    trusted_certs: &[TrustedCert],
) -> Result<bool, UnkaiError> {
    let http = build(trusted_certs)?;
    let probe_uid = format!("unkai-readonly-probe-{}", uuid::Uuid::new_v4());
    let probe_href = format!("{}/{}.ics", calendar_url.trim_end_matches('/'), probe_uid);
    let ics = format!(
        "BEGIN:VCALENDAR\r\n\
         VERSION:2.0\r\n\
         PRODID:-//Unkai Mail//read-only probe//EN\r\n\
         BEGIN:VEVENT\r\n\
         UID:{probe_uid}\r\n\
         DTSTAMP:19700101T000000Z\r\n\
         DTSTART:19700101T000000Z\r\n\
         DTEND:19700101T010000Z\r\n\
         SUMMARY:Unkai read-only probe (auto-deleted)\r\n\
         END:VEVENT\r\n\
         END:VCALENDAR\r\n"
    );

    let resp = put(
        DavService::CalDav,
        &http,
        &probe_href,
        username,
        app_password,
        &ics,
        Precondition::Absent,
    )
    .await?;
    let status = resp.status();
    let server = server_of(&probe_href);
    tracing::debug!("CalDAV read-only probe PUT on {server} → HTTP {status}");

    if status == StatusCode::FORBIDDEN || status == StatusCode::NOT_FOUND {
        return Ok(false);
    }
    if !status.is_success() {
        return Err(UnkaiError::Nextcloud(format!(
            "read-only probe PUT on {server} returned HTTP {status}"
        )));
    }

    // The PUT succeeded.  Capture the etag (some servers gate
    // DELETE on If-Match even when we just created the resource)
    // and clean up.  Any failure here is logged but not
    // propagated — the verdict is "writable" regardless of how
    // tidy the cleanup turned out.
    let etag = read_etag(&resp);
    match delete_resource(&http, &probe_href, username, app_password, etag.as_deref()).await {
        Ok(resp) => {
            let dstatus = resp.status();
            if !dstatus.is_success() && dstatus != StatusCode::NOT_FOUND {
                tracing::warn!(
                    "CalDAV read-only probe: cleanup DELETE on {server} returned HTTP {dstatus} \
                     (probe event may need manual removal)"
                );
            }
        }
        Err(e) => {
            tracing::warn!(
                "CalDAV read-only probe: cleanup DELETE on {server} failed: {e} \
                 (probe event may need manual removal)"
            );
        }
    }

    Ok(true)
}
