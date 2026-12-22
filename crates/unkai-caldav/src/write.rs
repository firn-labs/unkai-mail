//! Two-way CalDAV: PUT (create / update) and DELETE for VEVENTs.
//!
//! Mirrors `unkai-carddav::write` with `text/calendar` bodies.
//!
//! # Concurrency model
//!
//! - **Create**: PUT with `If-None-Match: *` so the server refuses to
//!   overwrite an existing UID at our chosen href. Pairs with our
//!   `{calendar_url}/{uid}.ics` href so two clients picking the same
//!   UID get a clean 412 instead of silently clobbering each other.
//! - **Update**: PUT with `If-Match: <etag>` — the server returns 412
//!   if the resource changed since our last sync. We surface that as a
//!   structured error so the caller can re-fetch and merge.
//! - **Delete**: same `If-Match` story.
//!
//! # Choosing the resource path
//!
//! For a fresh create, we pick `{calendar_url}/{uid}.ics`. Nextcloud
//! accepts that and returns the new etag in the response headers — no
//! follow-up PROPFIND required.

use reqwest::StatusCode;

use unkai_core::UnkaiError;
use unkai_core::models::TrustedCert;

use unkai_dav::DavService;
use unkai_dav::client::{Precondition, build, delete_resource, delete_resource_no_itip, put};
pub use unkai_dav::write::WriteOutcome;
use unkai_dav::write::{read_etag, resource_url};

/// Create a new event in `calendar_url`. We pick the href as
/// `{calendar_url}/{uid}.ics` and PUT with `If-None-Match: *` so a
/// UID collision becomes a clean 412 instead of a silent overwrite.
/// The iCalendar body's `UID:` property must match `uid`.
pub async fn create_event(
    calendar_url: &str,
    username: &str,
    app_password: &str,
    uid: &str,
    ics: &str,
    trusted_certs: &[TrustedCert],
) -> Result<WriteOutcome, UnkaiError> {
    create_object(
        "event",
        calendar_url,
        username,
        app_password,
        uid,
        ics,
        trusted_certs,
    )
    .await
}

/// [`create_event`] for any calendar object. `what` names it in errors.
pub(crate) async fn create_object(
    what: &str,
    collection_url: &str,
    username: &str,
    app_password: &str,
    uid: &str,
    ics: &str,
    trusted_certs: &[TrustedCert],
) -> Result<WriteOutcome, UnkaiError> {
    let http = build(trusted_certs)?;
    let href = resource_url(DavService::CalDav, collection_url, uid);

    let resp = put(
        DavService::CalDav,
        &http,
        &href,
        username,
        app_password,
        ics,
        Precondition::Absent,
    )
    .await?;
    let status = resp.status();
    if status == StatusCode::PRECONDITION_FAILED {
        return Err(UnkaiError::AlreadyExists(format!("{what} with UID {uid}")));
    }
    if status == StatusCode::UNAUTHORIZED {
        return Err(UnkaiError::Auth(format!(
            "PUT new {what} returned HTTP {status}"
        )));
    }
    // 403 / 404 on the create-side PUT is the same permission
    // signal as on update — flag it so the caller can mark the
    // calendar read-only locally instead of letting the user
    // attempt the same write again (#236 follow-up).
    if status == StatusCode::FORBIDDEN || status == StatusCode::NOT_FOUND {
        return Err(UnkaiError::CalDavWriteForbidden(format!(
            "PUT new {what} {href} returned HTTP {status}"
        )));
    }
    if !status.is_success() {
        return Err(UnkaiError::Nextcloud(format!(
            "PUT new {what} returned HTTP {status}"
        )));
    }

    let etag = read_etag(&resp).unwrap_or_default();
    Ok(WriteOutcome { href, etag })
}

/// Update an existing event at `href`, gated on `if_match_etag`.
///
/// `href` should be the absolute href we cached when the event was
/// first synced. Returns the new etag the server assigned after our
/// PUT — the caller persists it so the next update keeps the
/// optimistic-concurrency chain unbroken.
pub async fn update_event(
    href: &str,
    username: &str,
    app_password: &str,
    if_match_etag: &str,
    ics: &str,
    trusted_certs: &[TrustedCert],
) -> Result<WriteOutcome, UnkaiError> {
    update_object(
        "event",
        href,
        username,
        app_password,
        if_match_etag,
        ics,
        trusted_certs,
    )
    .await
}

/// [`update_event`] for any calendar object.
pub(crate) async fn update_object(
    what: &str,
    href: &str,
    username: &str,
    app_password: &str,
    if_match_etag: &str,
    ics: &str,
    trusted_certs: &[TrustedCert],
) -> Result<WriteOutcome, UnkaiError> {
    let http = build(trusted_certs)?;
    let resp = put(
        DavService::CalDav,
        &http,
        href,
        username,
        app_password,
        ics,
        Precondition::Unchanged(if_match_etag),
    )
    .await?;
    let status = resp.status();
    if status == StatusCode::PRECONDITION_FAILED {
        // Programmatically-detectable variant — callers (the
        // calendar-write Tauri commands, the RSVP path) catch
        // `EtagMismatch`, run a single-calendar sync to pull
        // the latest etag, and retry transparently.  The user
        // never sees a "refresh and try again" toast.
        return Err(UnkaiError::EtagMismatch(format!(
            "If-Match failed for {href} (server etag != cached)"
        )));
    }
    // 403 Forbidden / 404 Not Found on a PUT to an existing
    // event href is the server saying "no write access"
    // (#236 follow-up).  Sabre/DAV — NC's CalDAV stack —
    // returns 404 instead of 403 for forbidden resources as
    // a permission-masking pattern; we treat both the same so
    // the caller can flip the calendar's `read_only` flag and
    // stop the EventEditor offering writes on it.
    if status == StatusCode::FORBIDDEN || status == StatusCode::NOT_FOUND {
        return Err(UnkaiError::CalDavWriteForbidden(format!(
            "PUT {href} returned HTTP {status}"
        )));
    }
    if !status.is_success() {
        return Err(UnkaiError::Nextcloud(format!(
            "PUT {what} returned HTTP {status}"
        )));
    }
    let etag = read_etag(&resp).unwrap_or_default();
    Ok(WriteOutcome {
        href: href.to_string(),
        etag,
    })
}

/// Delete an event at `href`, gated on `if_match_etag`.
pub async fn delete_event(
    href: &str,
    username: &str,
    app_password: &str,
    if_match_etag: &str,
    trusted_certs: &[TrustedCert],
) -> Result<(), UnkaiError> {
    delete_object(
        "event",
        href,
        username,
        app_password,
        if_match_etag,
        false,
        trusted_certs,
    )
    .await
}

/// `delete_event` variant that suppresses Sabre/DAV's
/// auto-iTIP via `Schedule-Reply: F`.  Used by the
/// "Remove from my calendar" flow for a meeting the
/// organiser already cancelled — without this header Sabre
/// would emit a spurious `METHOD:REPLY;PARTSTAT=DECLINED`
/// iMIP at the organiser when the attendee removes their
/// local copy.
pub async fn delete_event_silent(
    href: &str,
    username: &str,
    app_password: &str,
    if_match_etag: &str,
    trusted_certs: &[TrustedCert],
) -> Result<(), UnkaiError> {
    delete_object(
        "event",
        href,
        username,
        app_password,
        if_match_etag,
        true,
        trusted_certs,
    )
    .await
}

/// Delete any calendar object. `suppress_itip` keeps the server from
/// telling the organiser.
pub(crate) async fn delete_object(
    what: &str,
    href: &str,
    username: &str,
    app_password: &str,
    if_match_etag: &str,
    suppress_itip: bool,
    trusted_certs: &[TrustedCert],
) -> Result<(), UnkaiError> {
    let http = build(trusted_certs)?;
    let resp = if suppress_itip {
        delete_resource_no_itip(&http, href, username, app_password, Some(if_match_etag)).await?
    } else {
        delete_resource(&http, href, username, app_password, Some(if_match_etag)).await?
    };
    let status = resp.status();
    if status == StatusCode::PRECONDITION_FAILED {
        // Programmatically-detectable variant — same shape as
        // `update_event` so the Tauri layer can transparently
        // sync + retry instead of surfacing a "refresh and try
        // again" toast to the user.  See
        // `delete_event_with_etag_retry` in `src-tauri`.
        return Err(UnkaiError::EtagMismatch(format!(
            "If-Match failed for DELETE {href} (server etag != cached)"
        )));
    }
    // 404 is fine — already gone is the state we wanted.
    if status == StatusCode::NOT_FOUND {
        return Ok(());
    }
    // 403 Forbidden on DELETE → calendar is read-only on the
    // server side (#236 follow-up).  Same permission-masking
    // signal the PUT path uses; the caller flips the local
    // `read_only` flag so the editor stops offering writes.
    if status == StatusCode::FORBIDDEN {
        return Err(UnkaiError::CalDavWriteForbidden(format!(
            "DELETE {href} returned HTTP {status}"
        )));
    }
    if !status.is_success() {
        return Err(UnkaiError::Nextcloud(format!(
            "DELETE {what} returned HTTP {status}"
        )));
    }
    Ok(())
}
