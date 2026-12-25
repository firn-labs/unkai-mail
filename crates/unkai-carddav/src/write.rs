//! Two-way CardDAV: PUT (create / update) and DELETE.
//!
//! # Concurrency model
//!
//! We use HTTP preconditions (`If-Match`, `If-None-Match: *`) as the
//! spec intends:
//!
//! - **Create**: `If-None-Match: *` makes the PUT atomic — the server
//!   refuses to overwrite an existing UID with that name. Pairs with
//!   our generated href so two clients picking the same UID can't
//!   silently clobber each other.
//! - **Update**: `If-Match: <etag>` makes the PUT optimistic — the
//!   server returns 412 if the resource changed since our last sync.
//!   We surface that as a structured error so the caller can re-fetch
//!   and merge.
//! - **Delete**: same `If-Match` story.
//!
//! # Identifying the new resource
//!
//! For a create, we choose the resource path ourselves:
//! `{addressbook_url}/{uid}.vcf`. Nextcloud accepts this and returns
//! the new etag in the response headers; we don't need a follow-up
//! PROPFIND.

use unkai_core::UnkaiError;
use unkai_core::models::TrustedCert;

pub use unkai_dav::write::WriteOutcome;
use unkai_dav::write::{CONTACT, Reply, create, delete, update};

/// Create a new contact in `addressbook_url`. We pick the href as
/// `{addressbook_url}/{uid}.vcf` and PUT with `If-None-Match: *`
/// so a UID collision becomes a clean 412 instead of a silent
/// overwrite. The vCard `UID:` property must match `uid`.
pub async fn create_contact(
    addressbook_url: &str,
    username: &str,
    app_password: &str,
    uid: &str,
    vcard: &str,
    trusted_certs: &[TrustedCert],
) -> Result<WriteOutcome, UnkaiError> {
    let (url, user, password) = (addressbook_url, username, app_password);
    create(CONTACT, url, user, password, uid, vcard, trusted_certs).await
}

/// Update an existing contact at `href`, gated on `if_match_etag`.
///
/// `href` should be the absolute href we cached when the contact was
/// first synced. Returns the new etag the server assigned after our
/// PUT — the caller persists it so the next update keeps the
/// optimistic-concurrency chain unbroken.
pub async fn update_contact(
    href: &str,
    username: &str,
    app_password: &str,
    if_match_etag: &str,
    vcard: &str,
    trusted_certs: &[TrustedCert],
) -> Result<WriteOutcome, UnkaiError> {
    let (user, password, etag) = (username, app_password, if_match_etag);
    update(CONTACT, href, user, password, etag, vcard, trusted_certs).await
}

/// Delete a contact at `href`, gated on `if_match_etag`.
pub async fn delete_contact(
    href: &str,
    username: &str,
    app_password: &str,
    if_match_etag: &str,
    trusted_certs: &[TrustedCert],
) -> Result<(), UnkaiError> {
    let (user, password, etag) = (username, app_password, if_match_etag);
    delete(
        CONTACT,
        href,
        user,
        password,
        Some(etag),
        Reply::Default,
        trusted_certs,
    )
    .await
}
