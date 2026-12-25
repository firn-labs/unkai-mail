//! List the addressbooks owned by a Nextcloud user.
//!
//! Nextcloud puts every user's addressbooks under a stable home URL:
//!
//! ```text
//! /remote.php/dav/addressbooks/users/<user-id>/
//! ```
//!
//! A PROPFIND with Depth: 1 returns the home plus one `<response>` per
//! child collection. We filter to those whose `<resourcetype>` contains
//! a CardDAV `<addressbook/>` marker — Nextcloud also exposes a
//! "system" pseudo-collection at the same depth that we want to skip.

use serde::{Deserialize, Serialize};

use unkai_core::UnkaiError;
use unkai_core::models::TrustedCert;

use unkai_dav::DavService;
use unkai_dav::collection::list_collections;

/// One addressbook on the server.
///
/// `path` is the absolute URL we'll use for sync REPORTs (already
/// resolved against the server base). `name` is the slug at the end
/// of `path` — useful as a stable identifier in the local cache,
/// since `display_name` can change on the server side.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Addressbook {
    pub path: String,
    pub name: String,
    pub display_name: Option<String>,
    pub ctag: Option<String>,
    pub sync_token: Option<String>,
}

/// List the addressbooks under an explicit collection-home URL (#413).
///
/// The home comes from `NextcloudAccount::carddav_home_url`: the
/// server layout for Nextcloud, the RFC 6764-resolved home for
/// generic CardDAV servers. Hrefs in the response are
/// resolved against the home's origin, since a generic server's base
/// URL may itself carry a path (e.g. `https://host/dav.php`).
pub async fn list_addressbooks(
    home_url: &str,
    username: &str,
    app_password: &str,
    trusted_certs: &[TrustedCert],
) -> Result<Vec<Addressbook>, UnkaiError> {
    let service = DavService::CardDav;
    let found = list_collections(service, home_url, username, app_password, trusted_certs).await?;
    Ok(found
        .into_iter()
        .map(|book| Addressbook {
            path: book.url,
            name: book.name,
            display_name: book.display_name,
            ctag: book.ctag,
            sync_token: book.sync_token,
        })
        .collect())
}

/// Find the addressbook home of `username` on a generic CardDAV server.
pub async fn resolve_addressbook_home(
    server_url: &str,
    username: &str,
    app_password: &str,
    trusted_certs: &[TrustedCert],
) -> Result<String, UnkaiError> {
    unkai_dav::discovery::resolve_home(
        DavService::CardDav,
        server_url,
        username,
        app_password,
        trusted_certs,
    )
    .await
}
