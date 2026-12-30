//! Listing the calendars, task lists or address books in a home.
//!
//! A PROPFIND with `Depth: 1` returns the home itself and everything in
//! it. Only the real collections of the service are kept.

use unkai_core::UnkaiError;
use unkai_core::http::network_error;
use unkai_core::models::TrustedCert;
use unkai_core::url::server_of;

use crate::DavService;
use crate::client::{absolute_url, build, origin_of, propfind};
use crate::xml::{contains_any, read_multistatus, read_names, read_scalar_until};

/// One calendar, task list or address book on the server.
#[derive(Debug, Clone)]
pub struct Collection {
    /// Absolute URL.
    pub url: String,
    /// Last segment of the URL. It stays the same when the user picks
    /// another display name.
    pub name: String,
    pub display_name: Option<String>,
    pub color: Option<String>,
    pub ctag: Option<String>,
    pub sync_token: Option<String>,
    /// Whether the user can add and change objects. True if the server
    /// doesn't say (#236).
    pub can_write: bool,
    components: Vec<String>,
}

impl Collection {
    /// Whether it takes `component`, such as `VEVENT` or `VTODO`. A
    /// collection that names nothing takes everything (RFC 4791 §5.2.3).
    pub fn accepts(&self, component: &str) -> bool {
        self.components.is_empty()
            || self
                .components
                .iter()
                .any(|c| c.eq_ignore_ascii_case(component))
    }
}

/// List the collections in `home_url`. Hrefs are resolved against its
/// origin, as the URL of a generic server may carry a path (#413).
pub async fn list_collections(
    service: DavService,
    home_url: &str,
    username: &str,
    app_password: &str,
    trusted_certs: &[TrustedCert],
) -> Result<Vec<Collection>, UnkaiError> {
    let label = service.label();
    tracing::info!("{label} PROPFIND home on {}", server_of(home_url));
    let http = build(trusted_certs)?;
    let body = propfind_body(service);
    let resp = propfind(&http, home_url, username, app_password, 1, &body).await?;
    let status = resp.status();
    if !status.is_success() {
        return Err(UnkaiError::Nextcloud(format!(
            "{label} PROPFIND returned HTTP {status}"
        )));
    }
    let xml = resp
        .text()
        .await
        .map_err(|e| network_error("reading PROPFIND body", e))?;
    let found = parse_collections(service, &xml, &origin_of(home_url)?)?;
    tracing::info!("{label}: discovered {} collection(s)", found.len());
    Ok(found)
}

fn propfind_body(service: DavService) -> String {
    let only_calendars = match service {
        DavService::CalDav => {
            "<c:supported-calendar-component-set xmlns:c=\"urn:ietf:params:xml:ns:caldav\"/>\
             <i:calendar-color xmlns:i=\"http://apple.com/ns/ical/\"/>"
        }
        DavService::CardDav => "",
    };
    format!(
        r#"<?xml version="1.0" encoding="utf-8" ?>
<d:propfind xmlns:d="DAV:" xmlns:cs="http://calendarserver.org/ns/">
  <d:prop>
    <d:resourcetype/>
    <d:displayname/>
    <d:sync-token/>
    <d:current-user-privilege-set/>
    <cs:getctag/>
    {only_calendars}
  </d:prop>
</d:propfind>"#
    )
}

#[derive(Default)]
struct Props {
    is_collection: bool,
    display_name: Option<String>,
    color: Option<String>,
    ctag: Option<String>,
    sync_token: Option<String>,
    can_write: Option<bool>,
    components: Vec<String>,
}

/// Read the answer to the PROPFIND.
pub fn parse_collections(
    service: DavService,
    xml: &str,
    origin: &str,
) -> Result<Vec<Collection>, UnkaiError> {
    let answer = read_multistatus(xml, |props: &mut Props, name, reader| {
        match name {
            "resourcetype" => {
                props.is_collection = contains_any(reader, name, &[service.resource_type()])?;
            }
            // `write-properties` is not enough: it only allows a new name
            // or colour, and servers grant it on calendars they fill
            // themselves.
            "current-user-privilege-set" => {
                props.can_write = Some(contains_any(
                    reader,
                    name,
                    &["write", "write-content", "all"],
                )?);
            }
            "supported-calendar-component-set" => props.components = read_names(reader, name)?,
            "displayname" => props.display_name = Some(read_scalar_until(reader, name)?),
            "calendar-color" => props.color = Some(read_scalar_until(reader, name)?),
            "getctag" => props.ctag = Some(read_scalar_until(reader, name)?),
            "sync-token" => props.sync_token = Some(read_scalar_until(reader, name)?),
            _ => return Ok(false),
        }
        Ok(true)
    })?;

    let filled = |value: Option<String>| value.filter(|s| !s.is_empty());
    Ok(answer
        .responses
        .into_iter()
        .filter(|r| r.props.is_collection)
        .map(|r| {
            let path = r.href.trim_end_matches('/');
            Collection {
                name: path.rsplit('/').next().unwrap_or(path).to_string(),
                url: absolute_url(origin, &r.href),
                display_name: filled(r.props.display_name),
                color: filled(r.props.color),
                ctag: filled(r.props.ctag),
                sync_token: filled(r.props.sync_token),
                can_write: r.props.can_write.unwrap_or(true),
                components: r.props.components,
            }
        })
        .filter(|c| !service.is_pseudo_collection(&c.name))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(service: DavService, xml: &str) -> Vec<Collection> {
        parse_collections(service, xml, "https://cloud.example.com").unwrap()
    }

    const HOME: &str = r#"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:" xmlns:cs="http://calendarserver.org/ns/" xmlns:cal="urn:ietf:params:xml:ns:caldav" xmlns:card="urn:ietf:params:xml:ns:carddav" xmlns:apple="http://apple.com/ns/ical/">
  <d:response>
    <d:href>/dav/alice/</d:href>
    <d:propstat>
      <d:prop>
        <d:resourcetype><d:collection/></d:resourcetype>
        <d:displayname>alice</d:displayname>
      </d:prop>
      <d:status>HTTP/1.1 200 OK</d:status>
    </d:propstat>
  </d:response>
  <d:response>
    <d:href>/dav/alice/personal/</d:href>
    <d:propstat>
      <d:prop>
        <d:resourcetype>
          <d:collection/>
          <cal:calendar/>
        </d:resourcetype>
        <d:displayname>Personal</d:displayname>
        <apple:calendar-color>#1d63ed</apple:calendar-color>
        <cs:getctag>etag-007</cs:getctag>
        <d:sync-token>http://nc/ns/sync/17</d:sync-token>
      </d:prop>
      <d:status>HTTP/1.1 200 OK</d:status>
    </d:propstat>
  </d:response>
  <d:response>
    <d:href>/dav/alice/contacts/</d:href>
    <d:propstat>
      <d:prop>
        <d:resourcetype><d:collection/><card:addressbook/></d:resourcetype>
        <d:displayname/>
      </d:prop>
      <d:status>HTTP/1.1 200 OK</d:status>
    </d:propstat>
  </d:response>
</d:multistatus>"#;

    #[test]
    fn each_service_finds_its_own_collections() {
        let calendars = found(DavService::CalDav, HOME);
        assert_eq!(calendars.len(), 1);
        let c = &calendars[0];
        assert_eq!(c.url, "https://cloud.example.com/dav/alice/personal/");
        assert_eq!(c.name, "personal");
        assert_eq!(c.display_name.as_deref(), Some("Personal"));
        assert_eq!(c.color.as_deref(), Some("#1d63ed"));
        assert_eq!(c.ctag.as_deref(), Some("etag-007"));
        assert_eq!(c.sync_token.as_deref(), Some("http://nc/ns/sync/17"));

        let books = found(DavService::CardDav, HOME);
        assert_eq!(books.len(), 1);
        assert_eq!(books[0].name, "contacts");
        assert_eq!(books[0].display_name, None);
    }

    fn collection(name: &str, props: &str) -> String {
        format!(
            r#"<d:response><d:href>/dav/{name}/</d:href><d:propstat><d:prop>
<d:resourcetype><d:collection/><x:calendar/><x:addressbook/></d:resourcetype>{props}
</d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"#
        )
    }

    fn home(collections: &[String]) -> String {
        format!(
            r#"<d:multistatus xmlns:d="DAV:" xmlns:x="x">{}</d:multistatus>"#,
            collections.concat()
        )
    }

    #[test]
    fn collections_of_the_server_itself_are_left_out() {
        let names = [
            "personal",
            "inbox",
            "outbox",
            "trashbin",
            "system",
            "z-app-generated--contactsinteraction--recent",
        ];
        let xml = home(&names.map(|name| collection(name, "")));
        let names =
            |service| -> Vec<String> { found(service, &xml).into_iter().map(|c| c.name).collect() };
        assert_eq!(names(DavService::CalDav), ["personal", "system"]);
        assert_eq!(
            names(DavService::CardDav),
            ["personal", "inbox", "outbox", "trashbin"]
        );
    }

    #[test]
    fn only_some_privileges_allow_writing() {
        let may = |name: &str, privileges: &str| {
            let set = format!(
                "<d:current-user-privilege-set>{privileges}</d:current-user-privilege-set>"
            );
            collection(name, &set)
        };
        let read = "<d:privilege><d:read/></d:privilege>";
        let xml = home(&[
            may("write", "<d:privilege><d:write/></d:privilege>"),
            may("content", "<d:privilege><d:write-content/></d:privilege>"),
            may("read", read),
            may(
                "properties",
                &format!("{read}<d:privilege><d:write-properties/></d:privilege>"),
            ),
            collection("silent", ""),
        ]);
        let found: Vec<_> = found(DavService::CalDav, &xml)
            .into_iter()
            .map(|c| (c.name, c.can_write))
            .collect();
        let expected = [
            ("write", true),
            ("content", true),
            ("read", false),
            ("properties", false),
            ("silent", true),
        ];
        assert_eq!(found, expected.map(|(name, can)| (name.to_string(), can)));
    }

    #[test]
    fn collections_say_what_they_accept() {
        let set = |components: &str| {
            format!(
                "<x:supported-calendar-component-set>{components}</x:supported-calendar-component-set>"
            )
        };
        let xml = home(&[
            collection("events", &set(r#"<x:comp name="vevent"/>"#)),
            collection("tasks", &set(r#"<x:comp name="VTODO"/>"#)),
            collection("empty", &set("")),
            collection("silent", ""),
        ]);
        let found: Vec<_> = found(DavService::CalDav, &xml)
            .iter()
            .map(|c| (c.accepts("VEVENT"), c.accepts("VTODO")))
            .collect();
        assert_eq!(
            found,
            [(true, false), (false, true), (true, true), (true, true)]
        );
    }

    /// Such as the login page of a hotel, with status 200.
    #[test]
    fn a_page_that_is_no_listing_is_an_error() {
        for page in ["", "<html><body>Hello</body></html>", &HOME[..900]] {
            assert!(parse_collections(DavService::CalDav, page, "https://x").is_err());
        }
    }
}
