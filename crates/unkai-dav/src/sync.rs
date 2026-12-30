//! Incremental sync of one collection via RFC 6578 `sync-collection`.
//!
//! Round 1 asks "what changed since this token?". An empty token means
//! "give me everything". The answer has one `<response>` per resource:
//! 200 with an etag means added or changed, 404 means deleted, and the
//! new token is for next time.
//!
//! Round 2 fetches the bodies of the changed resources in one
//! `calendar-multiget` / `addressbook-multiget`. Some servers would put
//! them into the first answer, but not all do, and two rounds work
//! everywhere.
//!
//! A server can forget old tokens, then we start again with an empty one.
//! It can also send a long list in parts, then we ask until it is done.

use std::collections::HashSet;

use reqwest::{Client, StatusCode};

use unkai_core::UnkaiError;
use unkai_core::http::network_error;
use unkai_core::models::TrustedCert;
use unkai_core::url::server_of;

use crate::DavService;
use crate::client::{absolute_url, build, origin_of, report};
use crate::xml::{escape_text, read_multistatus, read_scalar_until, read_text_until};

/// A list that is still not done after so many parts goes on in the next
/// sync.
const MAX_PARTS: usize = 100;

/// One event, task or contact file as it is on the server.
#[derive(Debug, Clone)]
pub struct Resource {
    /// Absolute URL.
    pub href: String,
    pub etag: String,
    /// The raw iCalendar or vCard text.
    pub data: String,
}

/// What changed in a collection since the last sync. `T` is a
/// [`Resource`], or what a crate on top reads from it.
#[derive(Debug, Clone)]
pub struct SyncDelta<T> {
    pub upserts: Vec<T>,
    /// Absolute URLs, matching [`Resource::href`].
    pub deleted_hrefs: Vec<String>,
    /// Pass this back next time. `None` if the server sent none.
    pub new_sync_token: Option<String>,
    /// The server doesn't sync this collection, so there is no point in
    /// asking on every sync (#683).
    pub unsupported: bool,
    /// Everything in the collection, if the server listed all of it. Such
    /// a list doesn't name what was deleted, see [`Self::add_missing`].
    listed: Option<Vec<String>>,
}

impl<T> SyncDelta<T> {
    /// Turn the resources into something else. Those that give `None` are
    /// left out: one odd file must not fail the whole sync.
    pub fn filter_map<U>(self, read: impl FnMut(T) -> Option<U>) -> SyncDelta<U> {
        SyncDelta {
            upserts: self.upserts.into_iter().filter_map(read).collect(),
            deleted_hrefs: self.deleted_hrefs,
            new_sync_token: self.new_sync_token,
            unsupported: self.unsupported,
            listed: self.listed,
        }
    }

    /// Call this before applying the delta. If the server listed the
    /// whole collection, everything in the cache that it didn't name goes
    /// to `deleted_hrefs`. `cached` loads the hrefs in the cache.
    pub fn add_missing<E>(
        &mut self,
        cached: impl FnOnce() -> Result<Vec<String>, E>,
    ) -> Result<(), E> {
        if let Some(listed) = &self.listed {
            let listed: HashSet<&String> = listed.iter().collect();
            let missing = cached()?.into_iter().filter(|h| !listed.contains(h));
            self.deleted_hrefs.extend(missing);
        }
        Ok(())
    }
}

/// Fetch everything that changed in `collection_url` since
/// `prev_sync_token`. `None` or an empty token is the initial pull.
pub async fn sync_collection(
    service: DavService,
    collection_url: &str,
    username: &str,
    app_password: &str,
    prev_sync_token: Option<&str>,
    trusted_certs: &[TrustedCert],
) -> Result<SyncDelta<Resource>, UnkaiError> {
    let label = service.label();
    // Hrefs in the answers are server-absolute paths. The base is the
    // collection's own origin: a server URL may carry a path.
    let origin = origin_of(collection_url)?;
    let http = build(trusted_certs)?;

    let mut token = prev_sync_token.unwrap_or_default().to_string();
    let mut everything = token.is_empty();
    let mut changes = Changes::default();
    let server = server_of(collection_url);
    tracing::info!("{label} sync-collection on {server} (token={prev_sync_token:?})");
    for _ in 0..MAX_PARTS {
        let body = sync_collection_body(&token);
        let resp = report(&http, collection_url, username, app_password, &body).await?;
        let status = resp.status();
        // The server refuses to sync this collection, as it does for some
        // it generates itself. One odd collection must not break the
        // whole sync, so there is simply nothing new in it.
        if status == StatusCode::UNSUPPORTED_MEDIA_TYPE {
            tracing::warn!(
                "sync-collection on {server} returned 415 — skipping (likely a \
                 pseudo-collection that doesn't support sync-collection)"
            );
            return Ok(SyncDelta {
                upserts: Vec::new(),
                deleted_hrefs: Vec::new(),
                new_sync_token: None,
                unsupported: true,
                listed: None,
            });
        }
        let xml = resp
            .text()
            .await
            .map_err(|e| network_error("reading sync-collection body", e))?;
        if !status.is_success() {
            if !token.is_empty() && token_expired(status, &xml) {
                tracing::info!("{label}: the server forgot our sync token, starting again");
                token.clear();
                everything = true;
                changes = Changes::default();
                continue;
            }
            return Err(UnkaiError::Nextcloud(format!(
                "{label} sync-collection returned HTTP {status}"
            )));
        }
        let part = parse_sync_collection(&xml, &origin)?;
        let more = part.truncated;
        let next = part.new_sync_token.clone();
        changes.add(part);
        match next {
            Some(next) if more && next != token => token = next,
            _ => break,
        }
    }

    let upserts = if changes.changed.is_empty() {
        Vec::new()
    } else {
        multiget(
            service,
            &http,
            collection_url,
            username,
            app_password,
            &origin,
            &changes.changed,
        )
        .await?
    };

    Ok(SyncDelta {
        upserts,
        deleted_hrefs: changes.deleted,
        new_sync_token: changes.new_sync_token,
        unsupported: false,
        listed: (everything && !changes.truncated).then_some(changes.listed),
    })
}

/// RFC 6578 §3.2 has the server name the broken condition.
fn token_expired(status: StatusCode, body: &str) -> bool {
    status == StatusCode::GONE
        || (status.is_client_error()
            && ["valid-sync-token", "InvalidSyncToken"]
                .iter()
                .any(|name| body.contains(name)))
}

fn sync_collection_body(prev_token: &str) -> String {
    let token = escape_text(prev_token);
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<d:sync-collection xmlns:d="DAV:">
  <d:sync-token>{token}</d:sync-token>
  <d:sync-level>1</d:sync-level>
  <d:prop>
    <d:getetag/>
  </d:prop>
</d:sync-collection>"#
    )
}

/// One or more parts of a `sync-collection` answer.
#[derive(Debug, Default)]
struct Changes {
    changed: Vec<String>,
    deleted: Vec<String>,
    /// Everything named and not deleted, also what we can't read.
    listed: Vec<String>,
    new_sync_token: Option<String>,
    /// There is more, to be asked for with the new token.
    truncated: bool,
}

impl Changes {
    /// Add the next part. What it says is newer.
    fn add(&mut self, part: Self) {
        let named: HashSet<&String> = part.listed.iter().chain(&part.deleted).collect();
        for list in [&mut self.changed, &mut self.deleted, &mut self.listed] {
            list.retain(|href| !named.contains(href));
        }
        self.changed.extend(part.changed);
        self.deleted.extend(part.deleted);
        self.listed.extend(part.listed);
        self.new_sync_token = part.new_sync_token.or(self.new_sync_token.take());
        self.truncated = part.truncated;
    }
}

fn parse_sync_collection(xml: &str, origin: &str) -> Result<Changes, UnkaiError> {
    let answer = read_multistatus(xml, |etag: &mut String, name, reader| {
        if name != "getetag" {
            return Ok(false);
        }
        *etag = read_scalar_until(reader, name)?;
        Ok(true)
    })?;
    let mut out = Changes {
        new_sync_token: answer.sync_token,
        ..Default::default()
    };
    for response in answer.responses {
        let href = absolute_url(origin, &response.href);
        match response.status {
            // Named for the collection itself (RFC 6578 §3.6).
            Some(507) => out.truncated = true,
            Some(404) => out.deleted.push(href),
            status => {
                if status == Some(200) && !response.props.is_empty() {
                    out.changed.push(href.clone());
                }
                out.listed.push(href);
            }
        }
    }
    Ok(out)
}

async fn multiget(
    service: DavService,
    http: &Client,
    collection_url: &str,
    username: &str,
    app_password: &str,
    origin: &str,
    hrefs: &[String],
) -> Result<Vec<Resource>, UnkaiError> {
    let (root, data, ns) = (
        service.multiget(),
        service.data_element(),
        service.namespace(),
    );
    let mut hrefs_xml = String::new();
    for href in hrefs {
        // The server wants the same form it sent, a path without origin.
        let path = href.strip_prefix(origin).unwrap_or(href);
        hrefs_xml.push_str(&format!("  <d:href>{}</d:href>\n", escape_text(path)));
    }
    let body = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<x:{root} xmlns:d="DAV:" xmlns:x="{ns}">
  <d:prop>
    <d:getetag/>
    <x:{data}/>
  </d:prop>
{hrefs_xml}</x:{root}>"#
    );

    let resp = report(http, collection_url, username, app_password, &body).await?;
    let status = resp.status();
    if !status.is_success() {
        return Err(UnkaiError::Nextcloud(format!(
            "{root} returned HTTP {status}"
        )));
    }
    let xml = resp
        .text()
        .await
        .map_err(|e| network_error("reading multiget body", e))?;
    parse_multiget(service, &xml, origin)
}

/// Read the answer to a multiget. Resources without a body or etag are
/// left out: they vanished between the two rounds.
pub fn parse_multiget(
    service: DavService,
    xml: &str,
    origin: &str,
) -> Result<Vec<Resource>, UnkaiError> {
    #[derive(Default)]
    struct Props {
        etag: Option<String>,
        data: Option<String>,
    }
    let answer = read_multistatus(xml, |props: &mut Props, name, reader| {
        match name {
            "getetag" => props.etag = Some(read_scalar_until(reader, name)?),
            _ if name == service.data_element() => {
                props.data = Some(read_text_until(reader, name)?);
            }
            _ => return Ok(false),
        }
        Ok(true)
    })?;
    Ok(answer
        .responses
        .into_iter()
        .filter_map(|response| {
            Some(Resource {
                href: absolute_url(origin, &response.href),
                etag: response.props.etag?.trim_matches('"').to_string(),
                data: response.props.data?,
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sync_collection_with_change_and_delete() {
        let xml = r#"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:">
  <d:response>
    <d:href>/dav/cal/e1.ics</d:href>
    <d:propstat>
      <d:prop><d:getetag>"abc"</d:getetag></d:prop>
      <d:status>HTTP/1.1 200 OK</d:status>
    </d:propstat>
  </d:response>
  <d:response>
    <d:href>/dav/cal/e2.ics</d:href>
    <d:status>HTTP/1.1 404 Not Found</d:status>
  </d:response>
  <d:sync-token>http://nc/ns/sync/55</d:sync-token>
</d:multistatus>"#;
        let r = parse_sync_collection(xml, "https://cloud.example.com").unwrap();
        assert_eq!(r.changed, vec!["https://cloud.example.com/dav/cal/e1.ics"]);
        assert_eq!(r.deleted, vec!["https://cloud.example.com/dav/cal/e2.ics"]);
        assert_eq!(r.new_sync_token.as_deref(), Some("http://nc/ns/sync/55"));
    }

    /// The compact shape sabre/Nextcloud sends, with `&quot;` etags (#479).
    #[test]
    fn parses_sync_collection_with_char_refs() {
        let xml = "<?xml version=\"1.0\"?>\n\
            <d:multistatus xmlns:d=\"DAV:\">\
            <d:response><d:href>/dav/ab/c1.vcf</d:href>\
            <d:propstat><d:prop><d:getetag>&quot;abc&quot;</d:getetag></d:prop>\
            <d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>\
            <d:sync-token>http://sabre.io/ns/sync/42</d:sync-token>\
            </d:multistatus>";
        let r = parse_sync_collection(xml, "https://cloud.example.com").unwrap();
        assert_eq!(r.changed.len(), 1);
        assert_eq!(
            r.new_sync_token.as_deref(),
            Some("http://sabre.io/ns/sync/42")
        );
    }

    #[test]
    fn a_later_part_wins() {
        let part = |changed: &str, deleted: &str, truncated| Changes {
            changed: vec![changed.into()],
            deleted: vec![deleted.into()],
            listed: vec![changed.into()],
            new_sync_token: None,
            truncated,
        };
        let mut all = Changes::default();
        all.add(part("a", "b", true));
        all.add(part("b", "a", false));
        assert_eq!(
            (all.changed, all.listed),
            (vec!["b".into()], vec!["b".into()])
        );
        assert_eq!(all.deleted, ["a"]);
        assert!(!all.truncated);
    }

    #[test]
    fn a_forgotten_token_is_told_from_other_errors() {
        let sabre = r#"<d:error xmlns:d="DAV:"><d:valid-sync-token/></d:error>"#;
        assert!(token_expired(StatusCode::FORBIDDEN, sabre));
        assert!(token_expired(StatusCode::GONE, ""));
        assert!(!token_expired(StatusCode::FORBIDDEN, ""));
        assert!(!token_expired(StatusCode::BAD_GATEWAY, sabre));
    }

    #[test]
    fn only_a_whole_list_shows_what_is_missing() {
        let delta = |listed| SyncDelta::<Resource> {
            upserts: Vec::new(),
            deleted_hrefs: Vec::new(),
            new_sync_token: None,
            unsupported: false,
            listed,
        };
        let cached = || Ok::<_, ()>(vec!["a".to_string(), "b".to_string()]);
        let mut whole = delta(Some(vec!["b".to_string()]));
        whole.add_missing(cached).unwrap();
        assert_eq!(whole.deleted_hrefs, ["a"]);
        let mut part = delta(None);
        part.add_missing(cached).unwrap();
        assert!(part.deleted_hrefs.is_empty());
    }

    #[test]
    fn the_sync_token_is_escaped() {
        assert!(
            sync_collection_body("https://x/?a=1&b=<2>")
                .contains("<d:sync-token>https://x/?a=1&amp;b=&lt;2&gt;</d:sync-token>")
        );
    }

    #[test]
    fn each_service_reads_only_its_own_bodies() {
        let xml = r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
<d:response><d:href>/dav/e.ics</d:href><d:propstat><d:prop><d:getetag>"v1"</d:getetag>
<c:calendar-data>BODY</c:calendar-data></d:prop></d:propstat></d:response></d:multistatus>"#;
        let events = parse_multiget(DavService::CalDav, xml, "https://x").unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].href, "https://x/dav/e.ics");
        assert_eq!(events[0].etag, "v1");
        assert_eq!(events[0].data, "BODY");
        assert!(
            parse_multiget(DavService::CardDav, xml, "https://x")
                .unwrap()
                .is_empty()
        );
    }
}
