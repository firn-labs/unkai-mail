//! Nextcloud Forms via the Forms app's OCS API v3 (#572).
//!
//! # Why its own module
//!
//! Forms is a separate Nextcloud app (`apps/forms`) with its own OCS
//! namespace, its own share model (form shares are *not* Files
//! shares — different table, different ids, different link scheme)
//! and its own JSON conventions (request bodies are JSON, not
//! form-encoded like the Files Sharing API).  Keeping it apart from
//! `shares.rs` means neither module has to special-case the other.
//!
//! # Endpoint shape
//!
//! ```text
//!   GET    {server}/ocs/v2.php/apps/forms/api/v3/forms?type=owned
//!   POST   {server}/ocs/v2.php/apps/forms/api/v3/forms
//!   GET    {server}/ocs/v2.php/apps/forms/api/v3/forms/{id}
//!   PATCH  {server}/ocs/v2.php/apps/forms/api/v3/forms/{id}
//!            { "keyValuePairs": { "title": "…" } }
//!   DELETE {server}/ocs/v2.php/apps/forms/api/v3/forms/{id}
//!   POST   {server}/ocs/v2.php/apps/forms/api/v3/forms/{id}/shares
//!            { "shareType": 3, "permissions": ["submit"] }
//!   OCS-APIRequest: true
//!   Accept: application/json
//! ```
//!
//! Every response is the standard OCS envelope (`ocs.meta` +
//! `ocs.data`).  Like the Files Sharing API, Forms answers a denied
//! request with an envelope whose `data` is an empty array, so the
//! payload is held as opaque JSON until `meta` says "ok".
//!
//! # Links
//!
//! A form has two URLs the UI cares about:
//!
//! - **Editor / owner URL** — `{server}/apps/forms/{form.hash}`.
//!   Requires a logged-in Nextcloud session; the in-app popout uses
//!   it so the user can add questions.
//! - **Public URL** — `{server}/apps/forms/s/{share.shareWith}` for a
//!   *link share* (`shareType == 3`).  This is what goes into a mail.
//!   The hash in `shareWith` is minted server-side when the link
//!   share is created; a form has no public URL until then.
//!
//! # Scope
//!
//! Questions and submissions are deliberately out of scope — the
//! Forms web editor is far better at building a questionnaire than
//! anything we'd ship inside a mail client.  We create the shell
//! (title + public link), hand the editor to the user, and manage
//! the lifecycle (list / copy link / open / delete).

use reqwest::{Method, RequestBuilder, StatusCode};
use serde::Deserialize;
use serde_json::json;

use unkai_core::UnkaiError;

use crate::client;
use crate::session::{self, OcsAnswer, Session};

/// Nextcloud share-type discriminator for a public link — same value
/// the Files Sharing API uses (`IShare::TYPE_LINK`).
pub const SHARE_TYPE_LINK: u8 = 3;

/// `Constants::FORM_STATE_*` on the Forms side.  Surfaced as a plain
/// `u8` so the UI can badge closed / archived forms without the
/// crate having to know every future state.
pub const FORM_STATE_ACTIVE: u8 = 0;
pub const FORM_STATE_CLOSED: u8 = 1;
pub const FORM_STATE_ARCHIVED: u8 = 2;

/// A fresh `POST /forms` answers with explicit `null` for fields the
/// user hasn't touched yet (`state`, `expires`, `lastUpdated`, …).
/// `#[serde(default)]` only covers *missing* keys, so every scalar
/// the Forms app may null out goes through this instead.
fn null_to_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// Condensed row from `GET /forms` (the Forms app calls this the
/// "partial" form — no questions, no shares).
#[derive(Debug, Clone, Deserialize)]
pub struct FormSummary {
    pub id: i64,
    pub hash: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub title: String,
    /// Unix timestamp; `0` = never expires.
    #[serde(default, deserialize_with = "null_to_default")]
    pub expires: i64,
    /// Unix timestamp of the last edit (questions included).
    #[serde(default, rename = "lastUpdated", deserialize_with = "null_to_default")]
    pub last_updated: i64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub state: u8,
    /// Only present when the caller may see results — for owned
    /// forms that's always.
    #[serde(default, rename = "submissionCount")]
    pub submission_count: Option<i64>,
}

/// One share row from a full form (`GET /forms/{id}`).  For a link
/// share `share_with` holds the public hash.
#[derive(Debug, Clone, Deserialize)]
pub struct FormShare {
    pub id: i64,
    #[serde(rename = "shareType")]
    pub share_type: u8,
    #[serde(default, rename = "shareWith", deserialize_with = "null_to_default")]
    pub share_with: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub permissions: Vec<String>,
}

/// Full form from `GET /forms/{id}` / `POST /forms`, minus the
/// question tree we never read.
#[derive(Debug, Clone, Deserialize)]
pub struct FormDetails {
    pub id: i64,
    pub hash: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub title: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub description: String,
    /// Unix timestamp of creation.
    #[serde(default, deserialize_with = "null_to_default")]
    pub created: i64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub expires: i64,
    #[serde(default, rename = "lastUpdated", deserialize_with = "null_to_default")]
    pub last_updated: i64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub state: u8,
    #[serde(default, rename = "submissionCount")]
    pub submission_count: Option<i64>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub shares: Vec<FormShare>,
}

impl FormDetails {
    /// The first public link share on the form, if any.
    pub fn link_share(&self) -> Option<&FormShare> {
        self.shares
            .iter()
            .find(|s| s.share_type == SHARE_TYPE_LINK && !s.share_with.is_empty())
    }
}

/// Owner-side editor URL for a form.
pub fn form_editor_url(server_url: &str, hash: &str) -> String {
    let server = client::normalize_server_url(server_url);
    format!("{server}/apps/forms/{hash}")
}

/// Owner-side results page for a form.
pub fn form_results_url(server_url: &str, hash: &str) -> String {
    let server = client::normalize_server_url(server_url);
    format!("{server}/apps/forms/{hash}/results")
}

/// Public URL for a link share's hash — what recipients open.
pub fn form_public_url(server_url: &str, share_hash: &str) -> String {
    let server = client::normalize_server_url(server_url);
    format!("{server}/apps/forms/s/{share_hash}")
}

const FORMS: &str = "/ocs/v2.php/apps/forms/api/v3/forms";

/// Send a request to the Forms API.
async fn call(req: RequestBuilder, what: &str) -> Result<OcsAnswer, UnkaiError> {
    let answer = session::ocs(req, what).await?;
    if answer.status == StatusCode::NOT_FOUND {
        // 404 can mean that the app isn't enabled or that the form
        // doesn't exist. Only the second comes with a message.
        return Err(UnkaiError::Nextcloud(answer.message().unwrap_or_else(
            || {
                "Nextcloud Forms is not available on this server (app not installed or disabled)"
                    .into()
            },
        )));
    }
    Ok(answer)
}

// ── Public API ─────────────────────────────────────────────────

/// List every form the user owns (`GET /forms?type=owned`).
pub async fn list_forms(session: &Session) -> Result<Vec<FormSummary>, UnkaiError> {
    let req = session.request(Method::GET, &format!("{FORMS}?type=owned"));
    call(req, "forms list").await?.data()
}

/// Fetch one form with its shares (`GET /forms/{id}`).
pub async fn get_form(session: &Session, form_id: i64) -> Result<FormDetails, UnkaiError> {
    let req = session.request(Method::GET, &format!("{FORMS}/{form_id}"));
    call(req, "form fetch").await?.data()
}

/// Create an empty form, then set its title.
///
/// `POST /forms` takes no parameters on API v3 — the server mints an
/// untitled form and we `PATCH` the title straight after.  An empty
/// `title` skips the second call so the form stays "untitled" the
/// way the web UI would leave it.  The returned details reflect the
/// title we set (the `POST` response predates the `PATCH`).
pub async fn create_form(session: &Session, title: &str) -> Result<FormDetails, UnkaiError> {
    let req = session.request(Method::POST, FORMS);
    let mut form: FormDetails = call(req, "form create").await?.data()?;

    let title = title.trim();
    if !title.is_empty() {
        update_form_title(session, form.id, title).await?;
        form.title = title.to_string();
    }
    Ok(form)
}

/// Rename a form (`PATCH /forms/{id}` with `keyValuePairs.title`).
pub async fn update_form_title(
    session: &Session,
    form_id: i64,
    title: &str,
) -> Result<(), UnkaiError> {
    let req = session
        .request(Method::PATCH, &format!("{FORMS}/{form_id}"))
        .json(&json!({ "keyValuePairs": { "title": title } }));
    call(req, "form rename").await?.done()
}

/// Delete a form and everything under it — questions, submissions,
/// and shares (`DELETE /forms/{id}`).  Irreversible server-side.
pub async fn delete_form(session: &Session, form_id: i64) -> Result<(), UnkaiError> {
    let req = session.request(Method::DELETE, &format!("{FORMS}/{form_id}"));
    call(req, "form delete").await?.done()
}

/// Mint a public link share for a form (`POST /forms/{id}/shares`
/// with `shareType == 3`).  The server generates the hash and hands
/// it back in `shareWith`; `form_public_url` turns it into the URL
/// recipients open.  Link shares may only carry the `submit`
/// permission (plus `embed`), which is exactly what a mailed form
/// needs.
pub async fn create_link_share(session: &Session, form_id: i64) -> Result<FormShare, UnkaiError> {
    let req = session
        .request(Method::POST, &format!("{FORMS}/{form_id}/shares"))
        .json(&json!({ "shareType": SHARE_TYPE_LINK, "permissions": ["submit"] }));
    call(req, "form link share").await?.data()
}

// ── Tests ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_partial_form_list() {
        let body = r#"{"ocs":{"meta":{"status":"ok","statuscode":200,"message":"OK"},
          "data":[{"id":3,"hash":"abc123","title":"Team lunch","expires":0,
                   "lastUpdated":1700000000,"permissions":["edit","results","submit"],
                   "partial":true,"state":0,"lockedBy":null,"lockedUntil":null,
                   "submissionCount":4}]}}"#;
        let rows: Vec<FormSummary> = OcsAnswer::fake(200, body).data().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, 3);
        assert_eq!(rows[0].hash, "abc123");
        assert_eq!(rows[0].title, "Team lunch");
        assert_eq!(rows[0].state, FORM_STATE_ACTIVE);
        assert_eq!(rows[0].submission_count, Some(4));
    }

    #[test]
    fn full_form_finds_link_share() {
        let body = r#"{"ocs":{"meta":{"status":"ok","statuscode":200,"message":"OK"},
          "data":{"id":3,"hash":"abc123","title":"Team lunch","description":"",
                  "ownerId":"alex","created":1699999000,"expires":0,"state":1,
                  "questions":[],"submissionCount":0,
                  "shares":[
                    {"id":7,"formId":3,"shareType":0,"shareWith":"jane","permissions":["submit"],"displayName":"Jane"},
                    {"id":8,"formId":3,"shareType":3,"shareWith":"pUbL1cHaSh","permissions":["submit"],"displayName":""}
                  ]}}}"#;
        let form: FormDetails = OcsAnswer::fake(200, body).data().unwrap();
        assert_eq!(form.state, FORM_STATE_CLOSED);
        let link = form.link_share().expect("link share");
        assert_eq!(link.id, 8);
        assert_eq!(
            form_public_url("https://cloud.example.com/", &link.share_with),
            "https://cloud.example.com/apps/forms/s/pUbL1cHaSh"
        );
        assert_eq!(
            form_editor_url("https://cloud.example.com", &form.hash),
            "https://cloud.example.com/apps/forms/abc123"
        );
    }

    #[test]
    fn fresh_form_with_null_fields_parses() {
        // Shape of a `POST /forms` answer before the user touched
        // anything — nulls, not absent keys.
        let body = r#"{"ocs":{"meta":{"status":"ok","statuscode":200},
          "data":{"id":9,"hash":"newhash","title":"","description":null,
                  "created":1700000000,"expires":null,"lastUpdated":null,
                  "state":null,"submissionCount":null,"shares":null}}}"#;
        let form: FormDetails = OcsAnswer::fake(200, body).data().unwrap();
        assert_eq!(form.id, 9);
        assert_eq!(form.state, FORM_STATE_ACTIVE);
        assert_eq!(form.expires, 0);
        assert!(form.shares.is_empty());
    }

    #[test]
    fn missing_link_share_is_none() {
        let body = r#"{"ocs":{"meta":{"status":"ok","statuscode":200},
          "data":{"id":1,"hash":"h","shares":[]}}}"#;
        let form: FormDetails = OcsAnswer::fake(200, body).data().unwrap();
        assert!(form.link_share().is_none());
        assert_eq!(form.title, "");
    }
}
