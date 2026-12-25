//! List the calendars owned by a Nextcloud user.
//!
//! Nextcloud puts every user's calendars under a stable home URL:
//!
//! ```text
//! /remote.php/dav/calendars/<user-id>/
//! ```
//!
//! A PROPFIND with `Depth: 1` returns the home plus one `<response>`
//! per child collection. We keep only the ones whose `<resourcetype>`
//! contains a CalDAV `<calendar/>` marker — Nextcloud also exposes
//! pseudo-collections (trash, birthday feeds, subscriptions) at the
//! same depth, and some of those refuse `sync-collection` REPORTs,
//! so filtering them here prevents broken syncs later.
//!
//! # calendar-color
//!
//! Nextcloud advertises a per-calendar hex colour via the
//! `<apple:calendar-color>` extension (`xmlns:apple="http://apple.com/ns/ical/"`).
//! We capture it when present — the UI can use it for chips and event
//! dots. Missing is fine; not every server implements it.

use serde::{Deserialize, Serialize};

use unkai_core::UnkaiError;
use unkai_core::models::TrustedCert;

use unkai_dav::DavService;
use unkai_dav::collection::{Collection, list_collections};

/// One calendar on the server.
///
/// `path` is the absolute URL used for sync REPORTs (already resolved).
/// `name` is the slug at the end of `path` — stable identifier for the
/// local cache even if `display_name` changes server-side.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Calendar {
    pub path: String,
    pub name: String,
    pub display_name: Option<String>,
    pub color: Option<String>,
    pub ctag: Option<String>,
    pub sync_token: Option<String>,
    /// True when the user can only *read* this calendar — typical
    /// for shared calendars where the owner granted view-only
    /// access.  Derived from the CalDAV
    /// `current-user-privilege-set` PROPFIND prop (RFC 3744 §5.4):
    /// no `write` / `write-content` privilege in the set means the
    /// user can't add events or change existing ones.  Servers that don't advertise the prop
    /// default to writable so the existing happy path is
    /// preserved (#236).
    #[serde(default)]
    pub read_only: bool,
    /// False for collections that only take something else, such as
    /// task lists. They are `read_only` for events.
    pub accepts_events: bool,
}

/// List the calendars under an explicit collection-home URL (#413).
///
/// The home comes from `NextcloudAccount::caldav_home_url`: the
/// server layout for Nextcloud, the RFC 6764-resolved home for
/// generic CalDAV servers. Hrefs in the response are
/// resolved against the home's origin, since a generic server's base
/// URL may itself carry a path (e.g. `https://host/dav.php`).
pub async fn list_calendars(
    home_url: &str,
    username: &str,
    app_password: &str,
    trusted_certs: &[TrustedCert],
) -> Result<Vec<Calendar>, UnkaiError> {
    let service = DavService::CalDav;
    let found = list_collections(service, home_url, username, app_password, trusted_certs).await?;
    Ok(found.into_iter().map(to_calendar).collect())
}

fn to_calendar(found: Collection) -> Calendar {
    let accepts_events = found.accepts("VEVENT");
    Calendar {
        path: found.url,
        name: found.name,
        display_name: found.display_name,
        color: found.color,
        ctag: found.ctag,
        sync_token: found.sync_token,
        read_only: !found.can_write || !accepts_events,
        accepts_events,
    }
}

/// Find the calendar home of `username` on a generic CalDAV server.
pub async fn resolve_calendar_home(
    server_url: &str,
    username: &str,
    app_password: &str,
    trusted_certs: &[TrustedCert],
) -> Result<String, UnkaiError> {
    unkai_dav::discovery::resolve_home(
        DavService::CalDav,
        server_url,
        username,
        app_password,
        trusted_certs,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use unkai_dav::collection::parse_collections;

    /// A task list next to a calendar (#683).
    #[test]
    fn a_task_list_does_not_accept_events() {
        let collection = |name: &str, component: &str| {
            format!(
                r#"<d:response><d:href>/dav/{name}/</d:href><d:propstat><d:prop>
<d:resourcetype><d:collection/><cal:calendar/></d:resourcetype>
<cal:supported-calendar-component-set><cal:comp name="{component}"/></cal:supported-calendar-component-set>
</d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"#
            )
        };
        let xml = format!(
            r#"<d:multistatus xmlns:d="DAV:" xmlns:cal="urn:ietf:params:xml:ns:caldav">{}{}</d:multistatus>"#,
            collection("events", "vevent"),
            collection("tasks", "VTODO"),
        );
        let found: Vec<_> = parse_collections(DavService::CalDav, &xml, "https://x")
            .unwrap()
            .into_iter()
            .map(to_calendar)
            .map(|c| (c.name, c.accepts_events, c.read_only))
            .collect();
        let expected = [("events", true, false), ("tasks", false, true)];
        assert_eq!(found, expected.map(|(n, a, r)| (n.to_string(), a, r)));
    }
}
