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

use reqwest::StatusCode;

use unkai_core::UnkaiError;
use unkai_core::models::TrustedCert;

use unkai_dav::DavService;
use unkai_dav::client::{Precondition, build, delete_resource, put};
pub use unkai_dav::write::WriteOutcome;
use unkai_dav::write::{read_etag, resource_url};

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
    let http = build(trusted_certs)?;
    let href = resource_url(DavService::CardDav, addressbook_url, uid);

    let resp = put(
        DavService::CardDav,
        &http,
        &href,
        username,
        app_password,
        vcard,
        Precondition::Absent,
    )
    .await?;
    let status = resp.status();
    if status == StatusCode::PRECONDITION_FAILED {
        return Err(UnkaiError::AlreadyExists(format!("contact with UID {uid}")));
    }
    if status == StatusCode::UNAUTHORIZED {
        return Err(UnkaiError::Auth(format!(
            "PUT new contact returned HTTP {status}"
        )));
    }
    if !status.is_success() {
        return Err(UnkaiError::Nextcloud(format!(
            "PUT new contact returned HTTP {status}"
        )));
    }

    let etag = read_etag(&resp).unwrap_or_default();
    Ok(WriteOutcome { href, etag })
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
    let http = build(trusted_certs)?;
    let resp = put(
        DavService::CardDav,
        &http,
        href,
        username,
        app_password,
        vcard,
        Precondition::Unchanged(if_match_etag),
    )
    .await?;
    let status = resp.status();
    if status == StatusCode::PRECONDITION_FAILED {
        return Err(UnkaiError::Nextcloud(
            "contact was modified on the server since last sync — refresh and try again"
                .to_string(),
        ));
    }
    if !status.is_success() {
        return Err(UnkaiError::Nextcloud(format!(
            "PUT contact returned HTTP {status}"
        )));
    }
    let etag = read_etag(&resp).unwrap_or_default();
    Ok(WriteOutcome {
        href: href.to_string(),
        etag,
    })
}

/// Delete a contact at `href`, gated on `if_match_etag`.
pub async fn delete_contact(
    href: &str,
    username: &str,
    app_password: &str,
    if_match_etag: &str,
    trusted_certs: &[TrustedCert],
) -> Result<(), UnkaiError> {
    let http = build(trusted_certs)?;
    let resp = delete_resource(&http, href, username, app_password, Some(if_match_etag)).await?;
    let status = resp.status();
    if status == StatusCode::PRECONDITION_FAILED {
        return Err(UnkaiError::Nextcloud(
            "contact was modified on the server since last sync — refresh and try again"
                .to_string(),
        ));
    }
    // 404 is fine — already gone is the state we wanted.
    if !status.is_success() && status != StatusCode::NOT_FOUND {
        return Err(UnkaiError::Nextcloud(format!(
            "DELETE contact returned HTTP {status}"
        )));
    }
    Ok(())
}
