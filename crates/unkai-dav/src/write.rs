//! Creating, changing and deleting resources.
//!
//! Every write has a condition the server checks, so nobody's change is
//! overwritten unseen: a new resource must not exist yet, and an old one
//! must still have the etag we know.

use reqwest::header::ETAG;
use reqwest::{Response, StatusCode};

use unkai_core::UnkaiError;
use unkai_core::models::TrustedCert;
use unkai_core::url::server_of;

use crate::DavService;
use crate::client::{Precondition, build, delete_resource, delete_resource_no_itip, put};

/// What is written: the service, and a name for errors.
#[derive(Debug, Clone, Copy)]
pub struct ResourceKind {
    service: DavService,
    name: &'static str,
}

pub const EVENT: ResourceKind = ResourceKind {
    service: DavService::CalDav,
    name: "event",
};
pub const TASK: ResourceKind = ResourceKind {
    service: DavService::CalDav,
    name: "task",
};
pub const CONTACT: ResourceKind = ResourceKind {
    service: DavService::CardDav,
    name: "contact",
};

/// Whether deleting a meeting tells the organiser (RFC 6638 §8.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reply {
    /// The server decides.
    Default,
    Suppress,
}

/// Result of a successful create / update: the canonical href and the
/// new etag, both ready to drop into the local cache row.
#[derive(Debug, Clone)]
pub struct WriteOutcome {
    pub href: String,
    pub etag: String,
}

/// Create a resource named after `uid`, which must be the UID in `body`.
/// `AlreadyExists` if the collection has one with that name.
pub async fn create(
    kind: ResourceKind,
    collection_url: &str,
    username: &str,
    app_password: &str,
    uid: &str,
    body: &str,
    trusted_certs: &[TrustedCert],
) -> Result<WriteOutcome, UnkaiError> {
    let http = build(trusted_certs)?;
    let href = resource_url(kind.service, collection_url, uid);
    let precondition = Precondition::Absent;
    let resp = put(
        kind.service,
        &http,
        &href,
        username,
        app_password,
        body,
        precondition,
    )
    .await?;
    if resp.status() == StatusCode::PRECONDITION_FAILED {
        let name = kind.name;
        return Err(UnkaiError::AlreadyExists(format!("{name} with UID {uid}")));
    }
    check(kind, "PUT", &href, resp.status())?;
    let etag = read_etag(&resp).unwrap_or_default();
    Ok(WriteOutcome { href, etag })
}

/// Replace the resource at `href`. `EtagMismatch` if it changed since we
/// got `etag`. The new etag belongs into the cache for the next update.
pub async fn update(
    kind: ResourceKind,
    href: &str,
    username: &str,
    app_password: &str,
    etag: &str,
    body: &str,
    trusted_certs: &[TrustedCert],
) -> Result<WriteOutcome, UnkaiError> {
    let http = build(trusted_certs)?;
    let precondition = Precondition::Unchanged(etag);
    let resp = put(
        kind.service,
        &http,
        href,
        username,
        app_password,
        body,
        precondition,
    )
    .await?;
    check(kind, "PUT", href, resp.status())?;
    Ok(WriteOutcome {
        href: href.to_string(),
        etag: read_etag(&resp).unwrap_or_default(),
    })
}

/// Delete the resource at `href`. One that is already gone is fine.
/// `EtagMismatch` if it changed since we got `etag`.  Without one it goes
/// in any case.
pub async fn delete(
    kind: ResourceKind,
    href: &str,
    username: &str,
    app_password: &str,
    etag: Option<&str>,
    reply: Reply,
    trusted_certs: &[TrustedCert],
) -> Result<(), UnkaiError> {
    let http = build(trusted_certs)?;
    let resp = match reply {
        Reply::Default => delete_resource(&http, href, username, app_password, etag).await?,
        Reply::Suppress => {
            delete_resource_no_itip(&http, href, username, app_password, etag).await?
        }
    };
    if resp.status() == StatusCode::NOT_FOUND {
        return Ok(());
    }
    check(kind, "DELETE", href, resp.status())
}

/// The error for a refused write, by what the caller can do about it.
fn check(
    kind: ResourceKind,
    method: &str,
    href: &str,
    status: StatusCode,
) -> Result<(), UnkaiError> {
    if status.is_success() {
        return Ok(());
    }
    let what = format!(
        "{method} {} on {} returned HTTP {status}",
        kind.name,
        server_of(href)
    );
    Err(match status {
        StatusCode::PRECONDITION_FAILED => UnkaiError::EtagMismatch(what),
        StatusCode::UNAUTHORIZED => UnkaiError::Auth(what),
        // No write access (#236). Nextcloud also says 404 for that, to
        // not tell that the resource exists.
        StatusCode::FORBIDDEN | StatusCode::NOT_FOUND if kind.service == DavService::CalDav => {
            UnkaiError::CalDavWriteForbidden(what)
        }
        _ => UnkaiError::Nextcloud(what),
    })
}

/// URL for a new resource: `{collection}/{uid}.ics` or `.vcf`. Servers
/// let the client choose, so no request is needed to learn it.
pub fn resource_url(service: DavService, collection_url: &str, uid: &str) -> String {
    format!(
        "{}/{}.{}",
        collection_url.trim_end_matches('/'),
        uid_to_filename(uid),
        service.file_extension()
    )
}

/// UIDs are mostly UUID-shaped already. This covers the odd ones with
/// spaces or slashes, which would get a 400 back.
fn uid_to_filename(uid: &str) -> String {
    uid.chars()
        .map(|c| match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '_' | '.' => c,
            _ => '_',
        })
        .collect()
}

/// The etag of an answer without its quotes, as the cache stores it.
pub fn read_etag(resp: &Response) -> Option<String> {
    resp.headers()
        .get(ETAG)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim_matches('"').to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_name_only_the_server() {
        let href = "https://x/dav/calendars/jane/c/1.ics";
        for status in [403, 412, 500] {
            let status = StatusCode::from_u16(status).unwrap();
            let error = check(EVENT, "PUT", href, status).unwrap_err().to_string();
            assert!(error.contains("https://x returned"), "{error}");
        }
    }

    #[test]
    fn resource_url_joins_safely() {
        for collection in ["https://x/dav/c/", "https://x/dav/c"] {
            assert_eq!(
                resource_url(DavService::CalDav, collection, "abc-123"),
                "https://x/dav/c/abc-123.ics"
            );
            assert_eq!(
                resource_url(DavService::CardDav, collection, "abc-123"),
                "https://x/dav/c/abc-123.vcf"
            );
        }
    }

    #[test]
    fn a_refused_write_says_what_to_do() {
        let error = |kind, status| check(kind, "PUT", "https://x/1", status).unwrap_err();
        for kind in [EVENT, TASK, CONTACT] {
            assert!(check(kind, "PUT", "https://x/1", StatusCode::NO_CONTENT).is_ok());
            let conflict = error(kind, StatusCode::PRECONDITION_FAILED);
            assert!(matches!(conflict, UnkaiError::EtagMismatch(_)));
            let login = error(kind, StatusCode::UNAUTHORIZED);
            assert!(matches!(login, UnkaiError::Auth(_)));
        }
        for status in [StatusCode::FORBIDDEN, StatusCode::NOT_FOUND] {
            let event = error(EVENT, status);
            assert!(matches!(event, UnkaiError::CalDavWriteForbidden(_)));
            let contact = error(CONTACT, status);
            assert!(matches!(contact, UnkaiError::Nextcloud(_)));
        }
    }

    #[test]
    fn uid_to_filename_strips_path_chars() {
        assert_eq!(uid_to_filename("a/b c"), "a_b_c");
        assert_eq!(uid_to_filename("urn:uuid:1234"), "urn_uuid_1234");
    }
}
