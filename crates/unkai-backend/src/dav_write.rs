//! Creating and changing groupware objects, for the app and the MCP
//! server.

use unkai_core::UnkaiError;
use unkai_core::models::NextcloudAccount;
use unkai_store::credentials;

/// Collection name for the single addressbook a local source gets.
pub const LOCAL_ADDRESSBOOK_NAME: &str = "local";

/// Its URL-shaped address.
pub fn local_addressbook_url(nc_id: &str) -> String {
    format!("local://{nc_id}/{LOCAL_ADDRESSBOOK_NAME}")
}

// ── DAV write wrappers with local-store branching (#413) ────────
//
// Every contact/event write used to be a bare CardDAV/CalDAV call.
// A `Local` source has no server, so these wrappers centralise the
// branch: local writes skip the round-trip and mint a synthetic
// href (unique per resource, `local://`-shaped so nothing mistakes
// it for a real URL) plus a fresh etag per revision — the shared
// cache upsert paths downstream don't change at all. Remote sources
// (Nextcloud and generic DAV alike) go through the original protocol
// calls; generic DAV works unmodified because collection paths are
// stored absolute and auth is plain HTTP Basic.

pub fn local_vcf_outcome(collection_url: &str, uid: &str) -> unkai_carddav::WriteOutcome {
    unkai_carddav::WriteOutcome {
        href: format!("{}/{uid}.vcf", collection_url.trim_end_matches('/')),
        etag: uuid::Uuid::new_v4().to_string(),
    }
}

pub fn local_ics_outcome(collection_url: &str, uid: &str) -> unkai_caldav::WriteOutcome {
    unkai_caldav::WriteOutcome {
        href: format!("{}/{uid}.ics", collection_url.trim_end_matches('/')),
        etag: uuid::Uuid::new_v4().to_string(),
    }
}

pub async fn dav_create_contact_for(
    account: &NextcloudAccount,
    addressbook_url: &str,
    uid: &str,
    vcard: &str,
) -> Result<unkai_carddav::WriteOutcome, UnkaiError> {
    if account.is_local() {
        return Ok(local_vcf_outcome(addressbook_url, uid));
    }
    let app_password = credentials::get_nextcloud_password(&account.id)?;
    unkai_carddav::create_contact(
        addressbook_url,
        &account.username,
        &app_password,
        uid,
        vcard,
        &account.trusted_certs,
    )
    .await
}

pub async fn dav_create_event_for(
    account: &NextcloudAccount,
    calendar_path: &str,
    uid: &str,
    ics: &str,
) -> Result<unkai_caldav::WriteOutcome, UnkaiError> {
    let app_password = crate::calendar::app_password_of(account)?;
    dav_create_event_with(account, &app_password, calendar_path, uid, ics).await
}

/// The same for a caller that has the password already.
pub async fn dav_create_event_with(
    account: &NextcloudAccount,
    app_password: &str,
    calendar_path: &str,
    uid: &str,
    ics: &str,
) -> Result<unkai_caldav::WriteOutcome, UnkaiError> {
    if account.is_local() {
        return Ok(local_ics_outcome(calendar_path, uid));
    }
    unkai_caldav::create_event(
        calendar_path,
        &account.username,
        app_password,
        uid,
        ics,
        &account.trusted_certs,
    )
    .await
}

pub async fn dav_update_event_for(
    account: &NextcloudAccount,
    href: &str,
    etag: &str,
    ics: &str,
) -> Result<unkai_caldav::WriteOutcome, UnkaiError> {
    if account.is_local() {
        return Ok(unkai_caldav::WriteOutcome {
            href: href.to_string(),
            etag: uuid::Uuid::new_v4().to_string(),
        });
    }
    let app_password = credentials::get_nextcloud_password(&account.id)?;
    unkai_caldav::update_event(
        href,
        &account.username,
        &app_password,
        etag,
        ics,
        &account.trusted_certs,
    )
    .await
}
