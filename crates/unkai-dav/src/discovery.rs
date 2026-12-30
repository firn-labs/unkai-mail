//! Finding the user's collections on any server (RFC 6764).
//!
//!   1. PROPFIND `current-user-principal` on `/.well-known/caldav` or
//!      `/.well-known/carddav`. Redirects are followed by hand, because
//!      the endpoint normally redirects to the real DAV path and an
//!      automatic redirect would turn the PROPFIND into a GET.
//!   2. PROPFIND the home set on the principal URL.
//!
//! If the well-known route fails we retry step 1 against the URL the
//! user typed (covers servers that answer at their root, and users who
//! pasted the DAV path), and as a last resort we accept the typed URL as
//! the home itself when it answers a PROPFIND.
//!
//! Nextcloud doesn't need this: its layout is fixed, see
//! `NextcloudAccount::nextcloud_dav_url`.

use quick_xml::Reader;
use quick_xml::events::Event;
use reqwest::Client;

use unkai_core::UnkaiError;
use unkai_core::http::network_error;
use unkai_core::models::TrustedCert;
use unkai_core::url::server_of;

use crate::DavService;
use crate::client::{absolute_url, build_no_redirect, normalize_server_url, origin_of, propfind};
use crate::xml::{local_name, local_name_end, read_scalar_until};

const PRINCIPAL_PROPFIND_BODY: &str = r#"<?xml version="1.0" encoding="utf-8" ?>
<d:propfind xmlns:d="DAV:">
  <d:prop>
    <d:current-user-principal/>
  </d:prop>
</d:propfind>"#;

fn home_set_body(service: DavService) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8" ?>
<d:propfind xmlns:d="DAV:" xmlns:x="{}">
  <d:prop>
    <x:{}/>
  </d:prop>
</d:propfind>"#,
        service.namespace(),
        service.home_set()
    )
}

/// Resolve the absolute URL of the collection that holds the user's
/// calendars or addressbooks. `server_url` is whatever the user typed:
/// an origin, a DAV path, or the home itself.
pub async fn resolve_home(
    service: DavService,
    server_url: &str,
    username: &str,
    app_password: &str,
    trusted_certs: &[TrustedCert],
) -> Result<String, UnkaiError> {
    let label = service.label();
    let server = normalize_server_url(server_url);
    let http = build_no_redirect(trusted_certs)?;
    let origin = origin_of(&server)?;

    let candidates = [format!("{origin}{}", service.well_known()), server.clone()];
    for candidate in &candidates {
        if let Some(home) =
            try_resolve_home(service, &http, candidate, username, app_password).await?
        {
            tracing::info!("{label} home found on {}", server_of(&home));
            return Ok(home);
        }
    }

    // Last resort: the typed URL may itself be the home collection.
    let resp = propfind(
        &http,
        &server,
        username,
        app_password,
        0,
        PRINCIPAL_PROPFIND_BODY,
    )
    .await?;
    if resp.status().is_success() {
        tracing::info!("{label}: the address of {origin} is the home itself");
        return Ok(server);
    }

    Err(UnkaiError::Nextcloud(format!(
        "could not locate a {label} home on '{origin}' (HTTP {})",
        resp.status()
    )))
}

/// One rung of the ladder: principal discovery starting at `start_url`,
/// then the home-set lookup on the principal. `Ok(None)` means "this
/// route didn't pan out, try the next one"; only auth failures and
/// transport errors abort the whole ladder.
async fn try_resolve_home(
    service: DavService,
    http: &Client,
    start_url: &str,
    username: &str,
    app_password: &str,
) -> Result<Option<String>, UnkaiError> {
    let (final_url, resp) = propfind_following_redirects(
        http,
        start_url,
        username,
        app_password,
        0,
        PRINCIPAL_PROPFIND_BODY,
    )
    .await?;
    let status = resp.status();
    if status == reqwest::StatusCode::UNAUTHORIZED {
        return Err(UnkaiError::Nextcloud(format!(
            "{} authentication failed (HTTP 401) — check the username and password",
            service.label()
        )));
    }
    if !status.is_success() && status.as_u16() != 207 {
        return Ok(None);
    }
    let xml = resp
        .text()
        .await
        .map_err(|e| network_error("reading principal PROPFIND body", e))?;
    let Some(principal_href) = extract_nested_href(&xml, "current-user-principal") else {
        return Ok(None);
    };
    let principal_url = absolute_url(&origin_of(&final_url)?, &principal_href);

    let (home_final, home_resp) = propfind_following_redirects(
        http,
        &principal_url,
        username,
        app_password,
        0,
        &home_set_body(service),
    )
    .await?;
    let status = home_resp.status();
    if !status.is_success() && status.as_u16() != 207 {
        return Ok(None);
    }
    let xml = home_resp
        .text()
        .await
        .map_err(|e| network_error("reading home-set PROPFIND body", e))?;
    Ok(extract_nested_href(&xml, service.home_set())
        .map(|href| absolute_url(&origin_of(&home_final).unwrap_or_default(), &href)))
}

/// PROPFIND that follows redirects by hand, repeating the same
/// method at each hop. Returns the final URL alongside the response
/// so hrefs can be resolved against the right origin.
async fn propfind_following_redirects(
    http: &Client,
    url: &str,
    username: &str,
    app_password: &str,
    depth: u32,
    body: &str,
) -> Result<(String, reqwest::Response), UnkaiError> {
    let mut current = url.to_string();
    for _ in 0..5 {
        let resp = propfind(http, &current, username, app_password, depth, body).await?;
        if resp.status().is_redirection() {
            let loc = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    UnkaiError::Nextcloud(format!("redirect from '{current}' without a Location"))
                })?;
            let base = reqwest::Url::parse(&current)
                .map_err(|e| UnkaiError::Other(format!("invalid URL '{current}': {e}")))?;
            current = base
                .join(loc)
                .map_err(|e| UnkaiError::Other(format!("invalid redirect target: {e}")))?
                .to_string();
            continue;
        }
        return Ok((current, resp));
    }
    Err(UnkaiError::Nextcloud(format!(
        "too many redirects on {}",
        server_of(url)
    )))
}

/// Pull the first `<href>` nested inside the first `<{prop}>` element
/// out of a multistatus body — enough for `current-user-principal`
/// and the home sets, which all wrap a single href.
fn extract_nested_href(xml: &str, prop: &str) -> Option<String> {
    let mut reader = Reader::from_str(xml);
    let mut inside = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(s)) => {
                let name = local_name(&s);
                if name == prop {
                    inside = true;
                } else if inside
                    && name == "href"
                    && let Ok(text) = read_scalar_until(&mut reader, "href")
                {
                    let trimmed = text.trim();
                    if !trimmed.is_empty() {
                        return Some(trimmed.to_string());
                    }
                }
            }
            Ok(Event::End(e)) if local_name_end(&e) == prop => inside = false,
            Ok(Event::Eof) => return None,
            Err(_) => return None,
            _ => {}
        }
    }
}
