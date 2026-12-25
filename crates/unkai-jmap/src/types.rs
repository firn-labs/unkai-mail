//! JMAP protocol types — serde models for the JSON structures defined
//! in RFC 8620 (JMAP Core) and RFC 8621 (JMAP Mail).
//!
//! These are internal to the crate; the public API uses `unkai_core::models`.
//!
//! Many fields are present for protocol completeness but not yet
//! consumed by the client — allow dead_code crate-wide for types.
#![allow(dead_code)]

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use unkai_core::UnkaiError;

// ── Session (RFC 8620 §2) ──────────────────────────────────────

/// The JMAP Session resource, returned by `GET /.well-known/jmap`.
///
/// Contains the API endpoint URLs and the list of accounts the
/// authenticated user has access to, along with their capabilities.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    /// URL to POST method calls to.
    pub api_url: String,
    /// URL template for downloading blobs (attachments, raw messages).
    pub download_url: String,
    /// URL for uploading blobs.
    pub upload_url: String,
    /// URL for Server-Sent Events push notifications.
    pub event_source_url: String,
    /// Map of account ID → account metadata.
    pub accounts: HashMap<String, SessionAccount>,
    /// The ID of the "primary" account for mail (often the only one).
    pub primary_accounts: HashMap<String, String>,
}

/// Per-account metadata within the Session resource.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionAccount {
    pub name: String,
    pub is_personal: bool,
    pub is_read_only: bool,
    /// Capability objects for this account, keyed by capability URI
    /// (RFC 8620 §2).  Deliberately loose-typed: the only thing we
    /// dip into is `urn:ietf:params:jmap:submission` →
    /// `submissionExtensions`, to learn whether the server's
    /// outbound relay implements ESMTP DSN before we put RFC 3461
    /// parameters on a submission envelope (#461).  Modelling every
    /// capability shape here would be dead weight.  Defaulted so
    /// minimal servers (and our test mock) may omit it.
    #[serde(default)]
    pub account_capabilities: HashMap<String, serde_json::Value>,
}

// ── Request / Response envelope (RFC 8620 §3) ──────────────────

/// A JMAP request body — wraps one or more method calls.
///
/// ```json
/// {
///   "using": ["urn:ietf:params:jmap:core", "urn:ietf:params:jmap:mail"],
///   "methodCalls": [
///     ["Mailbox/get", { "accountId": "abc" }, "call0"]
///   ]
/// }
/// ```
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JmapRequest {
    pub using: Vec<String>,
    pub method_calls: Vec<MethodCall>,
}

/// A single method invocation: `[methodName, arguments, callId]`.
///
/// Serialised as a JSON array (not an object) per the spec.
#[derive(Debug, Clone)]
pub struct MethodCall {
    pub name: String,
    pub args: serde_json::Value,
    pub call_id: String,
}

impl Serialize for MethodCall {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        let mut seq = serializer.serialize_seq(Some(3))?;
        seq.serialize_element(&self.name)?;
        seq.serialize_element(&self.args)?;
        seq.serialize_element(&self.call_id)?;
        seq.end()
    }
}

/// A JMAP response body — wraps method responses.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JmapResponse {
    pub method_responses: Vec<MethodResponse>,
    #[serde(default)]
    pub session_state: String,
}

/// A single method response: `[methodName, arguments, callId]`.
///
/// Deserialised from a JSON 3-element array.
#[derive(Debug, Clone)]
pub struct MethodResponse {
    pub name: String,
    pub args: serde_json::Value,
    pub call_id: String,
}

impl<'de> Deserialize<'de> for MethodResponse {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let arr: Vec<serde_json::Value> = Vec::deserialize(deserializer)?;
        if arr.len() != 3 {
            return Err(serde::de::Error::custom(format!(
                "expected 3-element array, got {}",
                arr.len()
            )));
        }
        let name = arr[0]
            .as_str()
            .ok_or_else(|| serde::de::Error::custom("method name must be a string"))?
            .to_string();
        let call_id = arr[2]
            .as_str()
            .ok_or_else(|| serde::de::Error::custom("call ID must be a string"))?
            .to_string();
        Ok(Self {
            name,
            args: arr[1].clone(),
            call_id,
        })
    }
}

// ── Mailbox (RFC 8621 §2) ──────────────────────────────────────

/// A JMAP Mailbox — the equivalent of an IMAP folder.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JmapMailbox {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub parent_id: Option<String>,
    /// Standard role: "inbox", "sent", "drafts", "trash", "junk", "archive", etc.
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub sort_order: u32,
    #[serde(default)]
    pub total_emails: u32,
    #[serde(default)]
    pub unread_emails: u32,
    #[serde(default)]
    pub total_threads: u32,
    #[serde(default)]
    pub unread_threads: u32,
}

// ── Email (RFC 8621 §4) ────────────────────────────────────────

/// A JMAP Email object — the full message with headers and body.
///
/// Which properties are returned depends on what we request in
/// `Email/get`'s `properties` argument.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JmapEmail {
    pub id: String,
    #[serde(default)]
    pub blob_id: Option<String>,
    #[serde(default)]
    pub thread_id: Option<String>,
    #[serde(default)]
    pub mailbox_ids: HashMap<String, bool>,
    #[serde(default)]
    pub keywords: HashMap<String, bool>,
    #[serde(default)]
    pub from: Option<Vec<EmailAddress>>,
    #[serde(default)]
    pub to: Option<Vec<EmailAddress>>,
    #[serde(default)]
    pub message_id: Option<Vec<String>>,
    #[serde(default)]
    pub in_reply_to: Option<Vec<String>>,
    #[serde(default)]
    pub references: Option<Vec<String>>,
    #[serde(default)]
    pub subject: Option<String>,
    #[serde(default)]
    pub received_at: Option<String>,
    /// Raw priority headers (#414), requested via RFC 8621 §4.1.3
    /// header-form properties (`header:X-Priority:asText` etc.).
    /// The wire key is the full property name, so these need
    /// explicit renames rather than the struct's camelCase rule.
    #[serde(default, rename = "header:X-Priority:asText")]
    pub header_x_priority: Option<String>,
    #[serde(default, rename = "header:Importance:asText")]
    pub header_importance: Option<String>,
    #[serde(default, rename = "header:X-MSMail-Priority:asText")]
    pub header_msmail_priority: Option<String>,
    /// Raw top-level `Content-Type:` (#416) — requested by the
    /// envelope fetch so incoming `multipart/report;
    /// report-type=disposition-notification` receipts can be
    /// spotted without pulling bodies.
    #[serde(default, rename = "header:Content-Type:asText")]
    pub header_content_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmailAddress {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
}

impl EmailAddress {
    /// Format as "Name <email>" or just "email".
    pub fn display(&self) -> String {
        match (&self.name, &self.email) {
            (Some(n), Some(e)) if !n.is_empty() => format!("{n} <{e}>"),
            (_, Some(e)) => e.clone(),
            (Some(n), _) => n.clone(),
            _ => String::new(),
        }
    }
}

// ── Email/query result ─────────────────────────────────────────

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmailQueryResult {
    pub account_id: String,
    pub ids: Vec<String>,
    #[serde(default)]
    pub total: Option<u64>,
    #[serde(default)]
    pub query_state: String,
}

/// The `list` inside an `Email/get` or `Mailbox/get` response.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetResult<T> {
    pub account_id: String,
    pub state: String,
    pub list: Vec<T>,
    #[serde(default)]
    pub not_found: Vec<String>,
}

// ── Changing things (RFC 8620 §5.3) ────────────────────────────

/// The answer to a `…/set` or `Email/import` call.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SetResult {
    pub created: Option<HashMap<String, CreatedObject>>,
    pub not_created: Option<HashMap<String, SetError>>,
    pub not_updated: Option<HashMap<String, SetError>>,
    pub not_destroyed: Option<HashMap<String, SetError>>,
}

impl SetResult {
    /// An error if the server refused to change or destroy any object.
    /// One that is already gone doesn't count.
    pub fn all_done(&self, action: &str) -> Result<(), UnkaiError> {
        let refused = [&self.not_updated, &self.not_destroyed]
            .into_iter()
            .flatten()
            .flat_map(HashMap::values)
            .find(|e| e.kind != "notFound");
        refused.map_or(Ok(()), |e| Err(e.refused(action)))
    }

    /// The ID of the object we called `key`.  `action` is for the error.
    pub fn created(&self, key: &str, action: &str) -> Result<String, UnkaiError> {
        if let Some(created) = self.created.as_ref().and_then(|c| c.get(key)) {
            return Ok(created.id.clone());
        }
        Err(self
            .not_created
            .as_ref()
            .and_then(|errors| errors.get(key))
            .cloned()
            .unwrap_or_default()
            .refused(action))
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreatedObject {
    pub id: String,
}

/// Why the server didn't create or change an object.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SetError {
    #[serde(rename = "type")]
    pub kind: String,
    pub description: Option<String>,
    /// With `alreadyExists`: the object that is there.
    pub existing_id: Option<String>,
}

impl SetError {
    pub fn refused(&self, action: &str) -> UnkaiError {
        UnkaiError::Protocol(format!(
            "The JMAP server didn't {action}: {} {}",
            if self.kind.is_empty() {
                "no reason given"
            } else {
                &self.kind
            },
            self.description.as_deref().unwrap_or_default()
        ))
    }
}

/// The answer to an upload (RFC 8620 §6.1).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadResult {
    pub blob_id: String,
}

// ── Identity (for EmailSubmission) ─────────────────────────────

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Identity {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub email: String,
}
