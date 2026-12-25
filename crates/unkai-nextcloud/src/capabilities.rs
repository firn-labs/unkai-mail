//! Capability detection — what does this Nextcloud server actually support?
//!
//! Nextcloud returns a deeply nested capability tree from
//! `/ocs/v2.php/cloud/capabilities`. The structure changes between
//! versions and apps, so we parse only the fields we care about and
//! ignore the rest via `#[serde(default)]` — future NC versions that
//! move things around won't break auth.
//!
//! We detect four apps:
//!
//! | Flag    | Marker in the JSON tree                                |
//! |---------|--------------------------------------------------------|
//! | `talk`  | `capabilities.spreed` present (Nextcloud Talk's app id)|
//! | `files` | `capabilities.files` present                           |
//! | `caldav`| `capabilities.dav.chunking` or `bulkupload` (as proxy) |
//! | `carddav`| same — CalDAV/CardDAV are both under `dav`            |
//!
//! The CalDAV/CardDAV detection is a heuristic: `/ocs/v2.php/cloud/capabilities`
//! doesn't list them explicitly, but they're bundled with Nextcloud core
//! and any server exposing the `dav` capability supports both. If a
//! future issue needs stricter detection (e.g. probing the DAV
//! endpoints), we can refine here without touching the UI.

use reqwest::Method;
use serde::Deserialize;

use unkai_core::UnkaiError;
use unkai_core::models::NextcloudCapabilities;

use crate::session::{OcsAnswer, Session, ocs, send};

// ── Wire format ────────────────────────────────────────────────
// These mirror Nextcloud's JSON literally. Everything is Option so a
// missing field is just "not supported", never an error.

#[derive(Debug, Deserialize)]
struct CapabilitiesData {
    version: Option<Version>,
    capabilities: Capabilities,
}

#[derive(Debug, Deserialize)]
struct Version {
    /// Dotted version string, e.g. "28.0.4"
    string: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Capabilities {
    /// Nextcloud Talk uses the internal app id `spreed`.
    spreed: Option<serde_json::Value>,
    /// Files app (usually always present).
    files: Option<serde_json::Value>,
    /// DAV capabilities — presence implies CalDAV + CardDAV are reachable.
    dav: Option<serde_json::Value>,
    /// Nextcloud Office / Collabora exposes its capability block
    /// under the app id `richdocuments`. We don't read any of the
    /// inner fields — presence alone is the signal that the editor
    /// URL flow (`apps/richdocuments/index.json`) will work.
    richdocuments: Option<serde_json::Value>,
    /// Nextcloud Notes app id.  Presence alone is the signal that
    /// `/index.php/apps/notes/api/v1/notes` is reachable.
    notes: Option<serde_json::Value>,
    /// Nextcloud Tasks app id.  The Tasks app reuses CalDAV (VTODO)
    /// for storage, so the chip is purely informational — it tells
    /// the user the server has Tasks installed alongside its
    /// calendars.
    tasks: Option<serde_json::Value>,
    /// Nextcloud Forms app id (#572).  Forms publishes a capability
    /// block (`version` + `apiVersions`), so presence is the primary
    /// signal; the navigation list is the fallback for servers that
    /// prune capability blocks.
    forms: Option<serde_json::Value>,
}

async fn ask(session: &Session) -> Result<OcsAnswer, UnkaiError> {
    let req = session.request(Method::GET, "/ocs/v2.php/cloud/capabilities");
    ocs(req, "capabilities").await
}

/// Does the server have the Maps app? Its capability block has no fixed
/// place, so any key named `maps` counts.
pub async fn has_maps(session: &Session) -> Result<bool, UnkaiError> {
    let tree: serde_json::Value = ask(session).await?.data()?;
    Ok(tree.to_string().to_ascii_lowercase().contains("\"maps\""))
}

/// Query `/ocs/v2.php/cloud/capabilities` and map it to our flat
/// `NextcloudCapabilities` shape.
pub async fn fetch_capabilities(session: &Session) -> Result<NextcloudCapabilities, UnkaiError> {
    let CapabilitiesData {
        version,
        capabilities,
    } = ask(session).await?.data()?;

    // Tasks (and older Notes) don't publish capability blocks under
    // /cloud/capabilities — they only register a navigation entry
    // and a CalDAV / REST endpoint.  Hit /cloud/navigation/apps as a
    // fallback so the chip flips on for any server where the user
    // can actually open the app.  Best-effort: if the call 404s on
    // an ancient NC version we just leave the navigation set empty
    // and fall back to whatever the capabilities tree already told
    // us.
    let nav_apps = fetch_navigation_apps(session).await.unwrap_or_default();
    tracing::debug!("Nextcloud navigation/apps ids: {nav_apps:?}");
    // Match navigation entries case-insensitively and on
    // substring — the Tasks app has been registered under at
    // least three ids over the years (`tasks`, `tasks-app`, and
    // a versioned id on Nextcloud Hub releases) so a strict
    // equality check misses real installs.
    let nav_match = |needle: &str| {
        nav_apps
            .iter()
            .any(|a| a.to_ascii_lowercase().contains(needle))
    };

    // Final fallback: probe the app's web entry point.  Both
    // Notes and Tasks expose `/index.php/apps/<id>/` once the
    // app is enabled for the current user, regardless of whether
    // they publish a capability block or a navigation entry.  A
    // 200 / 302 / 401 means "the route exists" — which is enough
    // to claim the chip; 404 is the only definitive negative.
    let notes_present = capabilities.notes.is_some()
        || nav_match("notes")
        || probe_app_route(session, "notes").await;
    let tasks_present = capabilities.tasks.is_some()
        || nav_match("tasks")
        || probe_app_route(session, "tasks").await;

    let forms_present = capabilities.forms.is_some() || nav_match("forms");

    let dav_present = capabilities.dav.is_some();
    let caps = NextcloudCapabilities {
        version: version.and_then(|v| v.string),
        talk: capabilities.spreed.is_some(),
        files: capabilities.files.is_some(),
        caldav: dav_present,
        carddav: dav_present,
        office: capabilities.richdocuments.is_some(),
        notes: notes_present,
        tasks: tasks_present,
        forms: forms_present,
    };
    tracing::info!(
        "Nextcloud capabilities: version={:?} talk={} files={} dav={} office={} notes={} tasks={} forms={}",
        caps.version,
        caps.talk,
        caps.files,
        dav_present,
        caps.office,
        caps.notes,
        caps.tasks,
        caps.forms,
    );
    Ok(caps)
}

/// Hit `/ocs/v2.php/cloud/navigation/apps?format=json` and return
/// the `id` of every navigation entry the user can see.  Used as a
/// fallback signal for apps that don't publish a `capabilities`
/// block (notably Tasks, which only registers a CalDAV VTODO
/// provider + a nav entry).
async fn fetch_navigation_apps(session: &Session) -> Result<Vec<String>, UnkaiError> {
    let req = session.request(Method::GET, "/ocs/v2.php/cloud/navigation/apps");
    let apps: Vec<NavApp> = ocs(req, "navigation apps").await?.data()?;
    Ok(apps.into_iter().filter_map(|a| a.id).collect())
}

#[derive(Debug, Deserialize)]
struct NavApp {
    #[serde(default)]
    id: Option<String>,
}

/// Probe `<server>/index.php/apps/<app_id>/` and return `true` when
/// the response status looks like the route exists.  A 200 / 302 /
/// 303 means the SPA loaded (or redirected to its login flow); a
/// 401 means the route is gated by auth (still a positive signal —
/// the app is wired up); only a 404 / network error counts as
/// "definitely not installed".  Belt-and-suspenders detection for
/// apps that don't expose a capability block AND aren't in the
/// navigation list (Tasks under some Hub releases, custom NC
/// configurations that hide nav entries).
async fn probe_app_route(session: &Session, app_id: &str) -> bool {
    let req = session.request(Method::HEAD, &format!("/index.php/apps/{app_id}/"));
    match send(req, "app probe").await {
        Ok(resp) => matches!(resp.status().as_u16(), 200 | 302 | 303),
        Err(e) => matches!(e, UnkaiError::Auth(_)),
    }
}

// ── Tests ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimal but realistic slice of what Nextcloud 28 returns.
    const SAMPLE: &str = r#"{
      "ocs": {
        "data": {
          "version": { "string": "28.0.4" },
          "capabilities": {
            "spreed": { "features": [] },
            "files":  { "bigfilechunking": true },
            "dav":    { "chunking": "1.0" },
            "notes":  { "api_version": ["1.3"] },
            "tasks":  {},
            "forms":  { "version": "5.0.0", "apiVersions": ["v3"] }
          }
        }
      }
    }"#;

    #[test]
    fn parses_full_caps() {
        let data: CapabilitiesData = OcsAnswer::fake(200, SAMPLE).data().unwrap();
        assert!(data.capabilities.spreed.is_some());
        assert!(data.capabilities.files.is_some());
        assert!(data.capabilities.dav.is_some());
        assert!(data.capabilities.notes.is_some());
        assert!(data.capabilities.tasks.is_some());
        assert!(data.capabilities.forms.is_some());
    }

    #[test]
    fn missing_apps_are_false() {
        let json = r#"{
          "ocs": { "data": { "capabilities": {} } }
        }"#;
        let data: CapabilitiesData = OcsAnswer::fake(200, json).data().unwrap();
        assert!(data.capabilities.spreed.is_none());
        assert!(data.capabilities.files.is_none());
        assert!(data.capabilities.dav.is_none());
        assert!(data.capabilities.notes.is_none());
        assert!(data.capabilities.tasks.is_none());
        assert!(data.capabilities.forms.is_none());
    }
}
