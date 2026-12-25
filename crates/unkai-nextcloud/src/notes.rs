//! Nextcloud Notes integration — list / get / create / update / delete
//! markdown notes via the Notes app's REST API.
//!
//! # Endpoint shape
//!
//! Unlike Talk and Files, Notes lives outside OCS. Every call hits
//! `/index.php/apps/notes/api/v1/notes` with plain JSON in / out — no
//! two-level `ocs.data` envelope, just the resource itself.
//!
//! # MVP scope (issue #67)
//!
//! - [`list_notes`] — fetch every note the user has access to.
//! - [`get_note`] — fetch a single note by id (used after the list to
//!   pull the body, since list responses include it but a fresh fetch
//!   guarantees the latest etag for the upcoming PUT).
//! - [`create_note`] — POST a brand-new note.
//! - [`update_note`] — PUT title / content / category changes.
//! - [`delete_note`] — drop a note.
//!
//! Categories and the `favorite` flag round-trip cleanly but the UI
//! doesn't surface them in this slice — they're carried so a future
//! iteration can add filtering / pinning without a wire-format change.

use reqwest::Method;
use serde::{Deserialize, Serialize};

use unkai_core::UnkaiError;

use crate::session::{Session, send};

/// One note as the UI cares about it. Mirrors the Notes app's JSON
/// shape exactly so we can serde the wire format straight in / out
/// without an intermediate `Wire*` struct (the Talk / Shares modules
/// need the wire-vs-domain split because OCS wraps everything; Notes
/// doesn't, so the extra type would be pure ceremony).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Note {
    /// Server-assigned id. `0` on a fresh local draft before
    /// `create_note` returns — the server stamps the real id.
    pub id: u64,
    /// Optimistic-concurrency token. Sent back on `update_note` via
    /// the `If-Match` header; the server rejects the PUT with `412`
    /// if another client has saved in the meantime.
    #[serde(default)]
    pub etag: String,
    /// Unix epoch seconds of the last modification.
    #[serde(default)]
    pub modified: i64,
    /// Note title — derived by the server from the first line of
    /// `content` if the client doesn't set it explicitly. We mirror
    /// the server's behaviour by sending an empty title on create
    /// and letting it auto-fill, but `update_note` accepts a
    /// caller-supplied override.
    #[serde(default)]
    pub title: String,
    /// Folder-style grouping (e.g. `"Work/Meetings"`). Empty string
    /// = uncategorized. Round-trips cleanly even though the current
    /// UI ignores it.
    #[serde(default)]
    pub category: String,
    /// Markdown body. The Notes web UI renders this with its own
    /// markdown pipeline; Unkai shows it plain in the MVP and lets
    /// markdown round-trip through the editor.
    #[serde(default)]
    pub content: String,
    /// User-pinned flag. Round-trips but isn't surfaced in the MVP.
    #[serde(default)]
    pub favorite: bool,
}

/// Body of a `create_note` POST. Separate from `Note` so callers
/// don't have to invent an `id` / `etag` / `modified` for a note
/// that doesn't exist yet — the server fills those in on the
/// response.
#[derive(Debug, Clone, Default, Serialize)]
pub struct NewNote<'a> {
    pub title: &'a str,
    pub content: &'a str,
    pub category: &'a str,
    /// Unix epoch seconds.  The server takes the current time if it
    /// is missing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modified: Option<i64>,
}

/// Body of an `update_note` PUT. Each field is optional — the
/// server only touches the ones we send, so a category-only edit
/// doesn't have to round-trip the whole note. The Notes app
/// accepts these field names verbatim under
/// `PUT /apps/notes/api/v1/notes/{id}`.
#[derive(Debug, Clone, Serialize, Default)]
pub struct NoteUpdate<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub favorite: Option<bool>,
}

/// Path prefix shared by every Notes endpoint. Pulled out as a const
/// so the URL shape lives in one place — if Notes ever ships a v2
/// (currently no signs of it) we change this constant.
const NOTES_BASE: &str = "/index.php/apps/notes/api/v1/notes";

/// List every note the current user has access to. Returns an empty
/// list (not an error) when the user has no notes yet — that's the
/// "first launch of NotesView" state the UI's empty placeholder
/// covers.
pub async fn list_notes(session: &Session) -> Result<Vec<Note>, UnkaiError> {
    call(session.request(Method::GET, NOTES_BASE), "list notes").await
}

/// Fetch a single note by id. The list response already includes
/// `content`, so this is mostly used right before `update_note` to
/// pick up the freshest `etag` and avoid a 412 collision with a
/// concurrent edit from the web UI.
pub async fn get_note(session: &Session, id: u64) -> Result<Note, UnkaiError> {
    let req = session.request(Method::GET, &format!("{NOTES_BASE}/{id}"));
    call(req, "get note").await
}

/// Create a new note and return the server's freshly-stamped row.
/// The server derives `title` from the first line of `content` when
/// `title` is empty — pass `""` to get that auto-fill behaviour, or
/// a real title to pin one.
pub async fn create_note(session: &Session, note: &NewNote<'_>) -> Result<Note, UnkaiError> {
    let req = session.request(Method::POST, NOTES_BASE).json(note);
    call(req, "create note").await
}

/// Apply a partial update to an existing note. `etag` is the value
/// the caller saw on its last `get_note` (or `list_notes`); the
/// server returns 412 Precondition Failed if another writer has
/// touched the note in the meantime — the caller should re-fetch
/// and retry / merge.
pub async fn update_note(
    session: &Session,
    id: u64,
    etag: &str,
    update: &NoteUpdate<'_>,
) -> Result<Note, UnkaiError> {
    let mut req = session
        .request(Method::PUT, &format!("{NOTES_BASE}/{id}"))
        .json(update);
    if !etag.is_empty() {
        req = req.header("If-Match", format!("\"{etag}\""));
    }
    call(req, "update note").await
}

/// Delete a note by id. Idempotent on the server — deleting a
/// missing note returns 404, which we propagate as `NotFound` so
/// the UI can stay quiet on a double-click of the trash button.
pub async fn delete_note(session: &Session, id: u64) -> Result<(), UnkaiError> {
    let req = session.request(Method::DELETE, &format!("{NOTES_BASE}/{id}"));
    let resp = send(req, "delete note").await?;
    expect_success(&resp, "delete note")
}

/// Send a request and read the JSON it answers with.
async fn call<T: serde::de::DeserializeOwned>(
    req: reqwest::RequestBuilder,
    op: &str,
) -> Result<T, UnkaiError> {
    let resp = send(req.header("Accept", "application/json"), op).await?;
    expect_success(&resp, op)?;
    resp.json()
        .await
        .map_err(|e| UnkaiError::Protocol(format!("{op} parse failed: {e}")))
}

/// Notes uses regular HTTP status codes (no OCS envelope), so a
/// non-2xx is a real error — surface a typed variant for the
/// common cases instead of always tossing the body into a generic
/// `Protocol` so the UI can react meaningfully ("note not found" on 404, conflict-recovery on 412).
fn expect_success(resp: &reqwest::Response, op: &str) -> Result<(), UnkaiError> {
    let status = resp.status();
    if status.is_success() {
        return Ok(());
    }
    Err(match status.as_u16() {
        403 => UnkaiError::Auth(format!("{op}: forbidden")),
        // No dedicated `NotFound` variant; `Nextcloud` is the
        // closest fit and surfaces the per-app context cleanly.
        404 => UnkaiError::Nextcloud(format!("{op}: note not found")),
        // Reuse the same etag-collision variant CalDAV uses so
        // future "refresh and retry" plumbing in the UI can match
        // on a single error type across protocols.
        412 => UnkaiError::EtagMismatch(format!("{op}: note was modified by another client")),
        _ => UnkaiError::Network(format!("{op}: HTTP {status}")),
    })
}
