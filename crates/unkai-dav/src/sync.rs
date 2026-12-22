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
//! The readers never trim text: line breaks inside a body are data (#479).

use quick_xml::Reader;
use quick_xml::events::Event;
use reqwest::Client;

use unkai_core::UnkaiError;
use unkai_core::models::TrustedCert;

use crate::DavService;
use crate::client::{absolute_url, build, origin_of, report};
use crate::xml::{
    escape_text, local_name, local_name_end, read_scalar_until, read_text_until, skip_subtree,
};

/// One event, task or contact file as it is on the server.
#[derive(Debug, Clone)]
pub struct Resource {
    /// Absolute URL.
    pub href: String,
    pub etag: String,
    /// The raw iCalendar or vCard text.
    pub data: String,
}

/// What changed in a collection since the last sync.
#[derive(Debug, Clone, Default)]
pub struct CollectionChanges {
    pub changed: Vec<Resource>,
    /// Absolute URLs, matching [`Resource::href`].
    pub deleted_hrefs: Vec<String>,
    /// Pass this back next time. `None` if the server sent none.
    pub new_sync_token: Option<String>,
    /// The server doesn't sync this collection, so there is no point in
    /// asking on every sync (#683).
    pub unsupported: bool,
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
) -> Result<CollectionChanges, UnkaiError> {
    let label = service.label();
    // Hrefs in the answers are server-absolute paths. The base is the
    // collection's own origin: a server URL may carry a path.
    let origin = origin_of(collection_url)?;
    let http = build(trusted_certs)?;

    let body = sync_collection_body(prev_sync_token.unwrap_or(""));
    tracing::info!("{label} sync-collection on {collection_url} (token={prev_sync_token:?})");
    let resp = report(&http, collection_url, username, app_password, &body).await?;
    let status = resp.status();
    // 415: the server refuses to sync this collection, as it does for
    // some it generates itself. One odd collection must not break the
    // whole sync, so there is simply nothing new in it.
    if status.as_u16() == 415 {
        tracing::warn!(
            "sync-collection on {collection_url} returned 415 — skipping (likely a \
             pseudo-collection that doesn't support sync-collection)"
        );
        return Ok(CollectionChanges {
            unsupported: true,
            ..Default::default()
        });
    }
    if !status.is_success() {
        return Err(UnkaiError::Nextcloud(format!(
            "{label} sync-collection returned HTTP {status}"
        )));
    }
    let xml = resp
        .text()
        .await
        .map_err(|e| UnkaiError::Network(format!("reading sync-collection body: {e}")))?;
    let parsed = parse_sync_collection(&xml, &origin)
        .map_err(|e| UnkaiError::Protocol(format!("sync-collection parse: {e}")))?;

    let changed = if parsed.changed.is_empty() {
        Vec::new()
    } else {
        multiget(
            service,
            &http,
            collection_url,
            username,
            app_password,
            &origin,
            &parsed.changed,
        )
        .await?
    };

    Ok(CollectionChanges {
        changed,
        deleted_hrefs: parsed.deleted,
        new_sync_token: parsed.new_sync_token,
        unsupported: false,
    })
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

#[derive(Debug, Default)]
struct SyncCollectionResult {
    changed: Vec<String>,
    deleted: Vec<String>,
    new_sync_token: Option<String>,
}

fn parse_sync_collection(
    xml: &str,
    origin: &str,
) -> Result<SyncCollectionResult, quick_xml::Error> {
    let mut reader = Reader::from_str(xml);
    let mut out = SyncCollectionResult::default();

    loop {
        match reader.read_event()? {
            Event::Start(s) => match local_name(&s).as_str() {
                "response" => {
                    if let Some((href, status, etag)) = parse_sync_response(&mut reader)? {
                        // Anything but 200 and 404 is a soft error: skip.
                        if status.contains("200") && etag.is_some() {
                            out.changed.push(absolute_url(origin, &href));
                        } else if status.contains("404") {
                            out.deleted.push(absolute_url(origin, &href));
                        }
                    }
                }
                "sync-token" => {
                    let token = read_scalar_until(&mut reader, "sync-token")?;
                    if !token.is_empty() {
                        out.new_sync_token = Some(token);
                    }
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(out)
}

/// Walk one `<response>` of a sync-collection answer. Returns
/// `(href, status, etag)`.
fn parse_sync_response(
    reader: &mut Reader<&[u8]>,
) -> Result<Option<(String, String, Option<String>)>, quick_xml::Error> {
    let mut href: Option<String> = None;
    let mut status: Option<String> = None;
    let mut etag: Option<String> = None;

    loop {
        match reader.read_event()? {
            Event::Start(s) => match local_name(&s).as_str() {
                // Transparent wrappers: descend.
                "propstat" | "prop" => {}
                "href" => href = Some(read_scalar_until(reader, "href")?),
                "status" => status = Some(read_scalar_until(reader, "status")?),
                "getetag" => etag = Some(read_scalar_until(reader, "getetag")?),
                other => skip_subtree(reader, other)?,
            },
            Event::End(end) if local_name_end(&end) == "response" => break,
            Event::Eof => break,
            _ => {}
        }
    }

    Ok(href.map(|href| (href, status.unwrap_or_default(), etag)))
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
        .map_err(|e| UnkaiError::Network(format!("reading multiget body: {e}")))?;
    parse_multiget(service, &xml, origin)
        .map_err(|e| UnkaiError::Protocol(format!("multiget parse: {e}")))
}

/// Read the answer to a multiget. Resources without a body or etag are
/// left out: they vanished between the two rounds.
pub fn parse_multiget(
    service: DavService,
    xml: &str,
    origin: &str,
) -> Result<Vec<Resource>, quick_xml::Error> {
    let mut reader = Reader::from_str(xml);
    let mut out = Vec::new();
    loop {
        match reader.read_event()? {
            Event::Start(s) if local_name(&s) == "response" => {
                out.extend(parse_multiget_response(service, &mut reader, origin)?);
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(out)
}

fn parse_multiget_response(
    service: DavService,
    reader: &mut Reader<&[u8]>,
    origin: &str,
) -> Result<Option<Resource>, quick_xml::Error> {
    let data_element = service.data_element();
    let mut href: Option<String> = None;
    let mut etag: Option<String> = None;
    let mut data: Option<String> = None;

    loop {
        match reader.read_event()? {
            Event::Start(s) => match local_name(&s).as_str() {
                "propstat" | "prop" | "status" => {}
                "href" => href = Some(read_scalar_until(reader, "href")?),
                "getetag" => etag = Some(read_scalar_until(reader, "getetag")?),
                name if name == data_element => {
                    data = Some(read_text_until(reader, data_element)?);
                }
                other => skip_subtree(reader, other)?,
            },
            Event::End(end) if local_name_end(&end) == "response" => break,
            Event::Eof => break,
            _ => {}
        }
    }

    let (Some(href), Some(etag), Some(data)) = (href, etag, data) else {
        return Ok(None);
    };
    Ok(Some(Resource {
        href: absolute_url(origin, &href),
        etag: etag.trim_matches('"').to_string(),
        data,
    }))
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
