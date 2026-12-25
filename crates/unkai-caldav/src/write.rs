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

use unkai_core::UnkaiError;
use unkai_core::models::TrustedCert;

pub use unkai_dav::write::WriteOutcome;
use unkai_dav::write::{EVENT, Reply, create, delete, update};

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
    let (user, password) = (username, app_password);
    create(EVENT, calendar_url, user, password, uid, ics, trusted_certs).await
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
    let (user, password, etag) = (username, app_password, if_match_etag);
    update(EVENT, href, user, password, etag, ics, trusted_certs).await
}

/// Delete an event at `href`, gated on `if_match_etag`.
pub async fn delete_event(
    href: &str,
    username: &str,
    app_password: &str,
    if_match_etag: &str,
    trusted_certs: &[TrustedCert],
) -> Result<(), UnkaiError> {
    let (user, password, etag) = (username, app_password, if_match_etag);
    delete(
        EVENT,
        href,
        user,
        password,
        Some(etag),
        Reply::Default,
        trusted_certs,
    )
    .await
}

/// Take back an event we created a moment ago, if a later step failed.
///
/// Doesn't look at the etag: with attendees the server writes into the
/// event while saving it, so we don't know the current one.
pub async fn delete_new_event(
    href: &str,
    username: &str,
    app_password: &str,
    trusted_certs: &[TrustedCert],
) -> Result<(), UnkaiError> {
    let (user, password) = (username, app_password);
    delete(
        EVENT,
        href,
        user,
        password,
        None,
        Reply::Default,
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
    let (user, password, etag) = (username, app_password, if_match_etag);
    delete(
        EVENT,
        href,
        user,
        password,
        Some(etag),
        Reply::Suppress,
        trusted_certs,
    )
    .await
}
