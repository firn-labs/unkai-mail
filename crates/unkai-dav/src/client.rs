//! HTTP for CalDAV and CardDAV: reqwest with sign-in, certificates and
//! the WebDAV methods `reqwest::Method` doesn't have.

use reqwest::{Client, Method, Response};
use std::sync::Arc;
use std::time::Duration;

use unkai_core::UnkaiError;
use unkai_core::models::TrustedCert;
use unkai_core::tls::build_client_config;
use unkai_core::url::ensure_https;

use crate::DavService;

/// Build the shared HTTP client.
///
/// `trusted_certs` is the per-account self-signed-cert trust list
/// (#253) — empty for the public-CA case, populated for self-hosted
/// servers whose TLS cert isn't in webpki-roots.  Plumbed through
/// the same `build_client_config` helper IMAP/SMTP use, so the
/// fingerprint-fallback verifier covers HTTPS too.
pub fn build(trusted_certs: &[TrustedCert]) -> Result<Client, UnkaiError> {
    build_with(trusted_certs, reqwest::redirect::Policy::default())
}

/// Same client as [`build`] but with automatic redirect following
/// turned off (#413).
///
/// reqwest's default policy rewrites a redirected PROPFIND into a
/// GET (per the usual 301/302/303 browser semantics), which breaks
/// the RFC 6764 `/.well-known/…` bootstrap — those endpoints
/// answer with a redirect to the real DAV context path and expect
/// the client to repeat the *same* method there. Discovery follows
/// the hops manually instead.
pub fn build_no_redirect(trusted_certs: &[TrustedCert]) -> Result<Client, UnkaiError> {
    build_with(trusted_certs, reqwest::redirect::Policy::none())
}

fn build_with(
    trusted_certs: &[TrustedCert],
    redirect: reqwest::redirect::Policy,
) -> Result<Client, UnkaiError> {
    let rustls_config = Arc::unwrap_or_clone(build_client_config(trusted_certs));
    Client::builder()
        .timeout(Duration::from_secs(60))
        .connect_timeout(Duration::from_secs(15))
        .user_agent(concat!("Unkai Mail DAV/", env!("CARGO_PKG_VERSION")))
        .use_preconfigured_tls(rustls_config)
        .redirect(redirect)
        .build()
        .map_err(|e| UnkaiError::Network(format!("failed to build DAV HTTP client: {e}")))
}

/// PROPFIND with a given depth and XML body.
///
/// Depth `0` queries the resource itself; `1` queries it and direct
/// children. Listing a home wants `1` (the home plus each collection).
pub async fn propfind(
    http: &Client,
    url: &str,
    username: &str,
    app_password: &str,
    depth: u32,
    body: &str,
) -> Result<Response, UnkaiError> {
    ensure_https(url)?;
    let method = Method::from_bytes(b"PROPFIND")
        .map_err(|e| UnkaiError::Other(format!("PROPFIND method: {e}")))?;
    http.request(method, url)
        .basic_auth(username, Some(app_password))
        .header("Depth", depth.to_string())
        .header("Content-Type", "application/xml; charset=utf-8")
        .body(body.to_string())
        .send()
        .await
        .map_err(|e| UnkaiError::Network(format!("PROPFIND {url}: {e}")))
}

/// REPORT against a collection. `Depth: 1` is what every
/// collection-scoped report (sync-collection, multiget, queries) wants — the collection plus its members.
pub async fn report(
    http: &Client,
    url: &str,
    username: &str,
    app_password: &str,
    body: &str,
) -> Result<Response, UnkaiError> {
    ensure_https(url)?;
    let method = Method::from_bytes(b"REPORT")
        .map_err(|e| UnkaiError::Other(format!("REPORT method: {e}")))?;
    http.request(method, url)
        .basic_auth(username, Some(app_password))
        .header("Depth", "1")
        .header("Content-Type", "application/xml; charset=utf-8")
        .body(body.to_string())
        .send()
        .await
        .map_err(|e| UnkaiError::Network(format!("REPORT {url}: {e}")))
}

/// What has to be true for a PUT to go through. The server answers 412
/// otherwise, so nobody's change is overwritten unseen.
#[derive(Debug, Clone, Copy)]
pub enum Precondition<'a> {
    /// The URL is still unused: create.
    Absent,
    /// The resource still has this etag: update.
    Unchanged(&'a str),
}

/// PUT an iCalendar or vCard body.
pub async fn put(
    service: DavService,
    http: &Client,
    url: &str,
    username: &str,
    app_password: &str,
    body: &str,
    precondition: Precondition<'_>,
) -> Result<Response, UnkaiError> {
    ensure_https(url)?;
    let req = http
        .put(url)
        .basic_auth(username, Some(app_password))
        .header("Content-Type", service.content_type())
        .body(body.to_string());
    let req = match precondition {
        Precondition::Absent => req.header("If-None-Match", "*"),
        Precondition::Unchanged(etag) => req.header("If-Match", quoted(etag)),
    };
    req.send()
        .await
        .map_err(|e| UnkaiError::Network(format!("PUT {url}: {e}")))
}

/// Etags travel quoted, the cache stores them without.
fn quoted(etag: &str) -> String {
    if etag.starts_with('"') {
        etag.to_string()
    } else {
        format!("\"{etag}\"")
    }
}

/// DELETE a resource at `url`. `if_match` is recommended (and
/// Nextcloud requires it) so we don't blow away what someone else
/// just edited.
pub async fn delete_resource(
    http: &Client,
    url: &str,
    username: &str,
    app_password: &str,
    if_match: Option<&str>,
) -> Result<Response, UnkaiError> {
    delete_resource_inner(http, url, username, app_password, if_match, false).await
}

/// DELETE variant that suppresses Sabre/DAV's auto-iTIP
/// dispatch via the `Schedule-Reply: F` header (RFC 6638 §8.1).
/// Used by the "Remove from my calendar" flow on a cancelled
/// meeting: the organiser already sent CANCEL, the user is
/// just cleaning up their local copy, and Sabre's default
/// attendee-side DELETE behaviour would emit a
/// `METHOD:REPLY;PARTSTAT=DECLINED` to the organiser — noise
/// (and confusing — the organiser cancelled, why is the
/// attendee declining?).  Suppressing it keeps the operation
/// silent.
pub async fn delete_resource_no_itip(
    http: &Client,
    url: &str,
    username: &str,
    app_password: &str,
    if_match: Option<&str>,
) -> Result<Response, UnkaiError> {
    delete_resource_inner(http, url, username, app_password, if_match, true).await
}

async fn delete_resource_inner(
    http: &Client,
    url: &str,
    username: &str,
    app_password: &str,
    if_match: Option<&str>,
    suppress_itip: bool,
) -> Result<Response, UnkaiError> {
    ensure_https(url)?;
    let mut req = http.delete(url).basic_auth(username, Some(app_password));
    if let Some(etag) = if_match {
        req = req.header("If-Match", quoted(etag));
    }
    if suppress_itip {
        req = req.header("Schedule-Reply", "F");
    }
    req.send()
        .await
        .map_err(|e| UnkaiError::Network(format!("DELETE {url}: {e}")))
}

/// Strip a trailing `/` from a server URL.
pub fn normalize_server_url(url: &str) -> String {
    url.trim_end_matches('/').to_string()
}

/// Resolve a possibly-relative `href` from a multistatus response
/// against the server's base URL. DAV servers usually return
/// absolute paths (no scheme/host), occasionally full URLs.
pub fn absolute_url(server_url: &str, href: &str) -> String {
    if href.starts_with("http://") || href.starts_with("https://") {
        href.to_string()
    } else if href.starts_with('/') {
        format!("{}{}", normalize_server_url(server_url), href)
    } else {
        format!("{}/{}", normalize_server_url(server_url), href)
    }
}

/// `scheme://host[:port]` of a URL — the base hrefs get resolved
/// against, since DAV hrefs are server-absolute paths.
pub fn origin_of(url: &str) -> Result<String, UnkaiError> {
    let u = reqwest::Url::parse(url)
        .map_err(|e| UnkaiError::Other(format!("invalid URL '{url}': {e}")))?;
    let mut origin = format!(
        "{}://{}",
        u.scheme(),
        u.host_str()
            .ok_or_else(|| UnkaiError::Other(format!("URL '{url}' has no host")))?
    );
    if let Some(port) = u.port() {
        origin.push_str(&format!(":{port}"));
    }
    Ok(origin)
}
