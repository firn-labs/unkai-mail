//! JMAP client: mail access over HTTPS and JSON.
//!
//! Everything here speaks in JMAP's own IDs.  The mapping to the numbers
//! the rest of the app uses is `JmapBackend`'s job (in `unkai-backend`).

use chrono::{DateTime, SecondsFormat, Utc};
use reqwest::header::{HeaderMap, WWW_AUTHENTICATE};
use reqwest::{Client, RequestBuilder, Response, StatusCode};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::time::Duration;
use tracing::{info, warn};
use unkai_core::error::UnkaiError;
use unkai_core::http::{client_builder, network_error};
use unkai_core::models::{EmailEnvelope, Folder, TrustedCert, priority_from_headers};
use unkai_core::search::MailQuery;
use unkai_core::url::{ensure_https, percent_encode};
use url::Url;

use crate::search::filter;
use crate::types::*;

/// An authenticated JMAP client.
///
/// Unlike `ImapClient`, this has no connection to keep alive: each call
/// is one HTTP request.  The session metadata (API URL, account ID)
/// comes from the discovery at the start.
pub struct JmapClient {
    http: Client,
    login: Login,
    session: Session,
    /// The primary mail account ID on this server.
    account_id: String,
    /// Base URL of the server (for resolving relative URLs).
    base_url: Url,
}

/// The JMAP capabilities URIs we declare in every request.
const CAPABILITIES: &[&str] = &[
    "urn:ietf:params:jmap:core",
    "urn:ietf:params:jmap:mail",
    "urn:ietf:params:jmap:submission",
];

/// IDs per request.  Every server has to accept this many (RFC 8620 §2).
const IDS_PER_CALL: usize = 500;

/// IDs per page when listing a whole mailbox.
const IDS_PER_PAGE: usize = 5000;

/// What [`JmapClient::envelopes`] needs.
const ENVELOPE_PROPERTIES: &[&str] = &[
    "id",
    "mailboxIds",
    "from",
    // #417: the conversation grouper compares participants.
    "to",
    "subject",
    "receivedAt",
    "keywords",
    "messageId",
    "inReplyTo",
    "references",
    // #414: priority is a header, not a keyword.
    "header:X-Priority:asText",
    "header:Importance:asText",
    "header:X-MSMail-Priority:asText",
    // #416: spot incoming read receipts (multipart/report).
    "header:Content-Type:asText",
];

/// A complete message as the server stores it.
pub struct RawMessage {
    pub bytes: Vec<u8>,
    pub is_read: bool,
    pub is_starred: bool,
    pub received: Option<DateTime<Utc>>,
}

/// The keywords we know about, of one message.
pub struct Keywords {
    pub is_read: bool,
    pub is_starred: bool,
    pub is_answered: bool,
}

impl Keywords {
    fn of(email: &JmapEmail) -> Self {
        let has = |name| email.keywords.get(name).copied().unwrap_or(false);
        Self {
            is_read: has("$seen"),
            is_starred: has("$flagged"),
            is_answered: has("$answered"),
        }
    }
}

/// One finished message and who gets it.
pub struct Submission<'a> {
    /// The exact bytes to send, without a `Bcc:` header.
    pub message: &'a [u8],
    /// Bare address.
    pub sender: &'a str,
    /// Bare addresses.
    pub recipients: &'a [String],
    pub request_delivery_receipt: bool,
}

impl JmapClient {
    /// Discover the JMAP session and authenticate.
    ///
    /// Sends `GET /.well-known/jmap` (RFC 8620 §2.2).  The answer says
    /// where to send method calls and which mail account to use.
    ///
    /// `base_url` is the server root, e.g. `https://mail.example.com`.
    /// `password` can also be an API token: some servers take nothing
    /// else.  What it is shows when signing in.  `scheme` is what
    /// [`Self::login_scheme`] said last time and is tried first: servers
    /// block those who have too many failed logins.
    /// `trusted_certs` are the certificates the user accepted for this
    /// account, as for IMAP.
    pub async fn connect(
        base_url: &str,
        username: &str,
        password: &str,
        scheme: LoginScheme,
        trusted_certs: &[TrustedCert],
    ) -> Result<Self, UnkaiError> {
        info!("Discovering JMAP session at {base_url}");
        let base = Url::parse(base_url)
            .map_err(|e| UnkaiError::Network(format!("Invalid JMAP URL '{base_url}': {e}")))?;
        let well_known = base
            .join("/.well-known/jmap")
            .map_err(|e| UnkaiError::Network(format!("Failed to build .well-known URL: {e}")))?;
        ensure_https(well_known.as_str())?;

        let http = http_client(trusted_certs)?;
        let (login, response) = Login::find(&http, &well_known, username, password, scheme).await?;
        let session: Session = response.json().await.map_err(|e| {
            UnkaiError::Protocol(format!("Failed to parse JMAP session response: {e}"))
        })?;

        // The key in `primaryAccounts` is the capability URI.
        let account_id = session
            .primary_accounts
            .get("urn:ietf:params:jmap:mail")
            .cloned()
            .ok_or_else(|| {
                UnkaiError::Protocol("Server has no primary mail account in JMAP session".into())
            })?;
        info!("JMAP session established");
        Ok(Self {
            http,
            login,
            session,
            account_id,
            base_url: base,
        })
    }

    /// How this server wanted the password or token.
    pub fn login_scheme(&self) -> LoginScheme {
        self.login.scheme
    }

    /// Fill in a URL template from the session (RFC 6570, level 1).
    fn session_url(&self, template: &str, values: &[(&str, &str)]) -> Result<Url, UnkaiError> {
        let mut url = template.to_string();
        for (name, value) in values {
            url = url.replace(&format!("{{{name}}}"), &percent_encode(value));
        }
        let url = self
            .base_url
            .join(&url)
            .map_err(|e| UnkaiError::Network(format!("Failed to resolve URL '{url}': {e}")))?;
        ensure_https(url.as_str())?;
        Ok(url)
    }

    fn signed_in(&self, request: RequestBuilder) -> RequestBuilder {
        self.login.add_to(request)
    }

    /// Send a batch of method calls.
    async fn call(&self, method_calls: Vec<MethodCall>) -> Result<Answers, UnkaiError> {
        let url = self.session_url(&self.session.api_url, &[])?;
        let request = JmapRequest {
            using: CAPABILITIES.iter().map(|s| s.to_string()).collect(),
            method_calls,
        };
        let request = self.http.post(url).json(&request).timeout(CALL_TIMEOUT);
        let answer: JmapResponse = send(self.signed_in(request), "request")
            .await?
            .json()
            .await
            .map_err(|e| UnkaiError::Protocol(format!("Failed to parse JMAP response: {e}")))?;
        Ok(Answers(answer.method_responses))
    }

    /// Send one method call and read its answer.
    async fn call_one<T: DeserializeOwned>(
        &self,
        name: &str,
        mut args: Value,
    ) -> Result<T, UnkaiError> {
        args["accountId"] = json!(self.account_id);
        self.call(vec![MethodCall {
            name: name.into(),
            args,
            call_id: "0".into(),
        }])
        .await?
        .read(name, "0")
    }

    async fn mailboxes(&self) -> Result<Vec<JmapMailbox>, UnkaiError> {
        let result: GetResult<JmapMailbox> = self.call_one("Mailbox/get", json!({})).await?;
        Ok(result.list)
    }

    /// List all mailboxes (folders) on the server.
    ///
    /// Uses `Mailbox/get` to fetch all mailboxes with their names, roles,
    /// and unread counts, then maps them to `unkai_core::models::Folder`.
    pub async fn list_folders(&self) -> Result<Vec<Folder>, UnkaiError> {
        let mailboxes = self.mailboxes().await?;

        // Build a map of id → mailbox for resolving parent names.
        let by_id: HashMap<&str, &JmapMailbox> =
            mailboxes.iter().map(|m| (m.id.as_str(), m)).collect();

        let mut folders: Vec<Folder> = mailboxes
            .iter()
            .map(|mbox| {
                // Build the full path name by walking up parent_id links.
                let full_name = build_full_name(mbox, &by_id);

                // Map the JMAP role to IMAP-style attributes so the existing
                // Sidebar icon logic works without changes.
                let attributes = match mbox.role.as_deref() {
                    Some("inbox") => vec!["Inbox".into()],
                    Some("sent") => vec!["Sent".into()],
                    Some("drafts") => vec!["Drafts".into()],
                    Some("trash") => vec!["Trash".into()],
                    Some("junk") => vec!["Junk".into()],
                    Some("archive") => vec!["Archive".into()],
                    Some(other) => vec![other.to_string()],
                    None => vec![],
                };

                Folder {
                    name: full_name,
                    delimiter: Some("/".into()),
                    attributes,
                    unread_count: Some(mbox.unread_emails),
                }
            })
            .collect();

        // Sort: Inbox first, then by name.
        folders.sort_by(|a, b| {
            let a_inbox = a.name.eq_ignore_ascii_case("inbox");
            let b_inbox = b.name.eq_ignore_ascii_case("inbox");
            match (a_inbox, b_inbox) {
                (true, false) => std::cmp::Ordering::Less,
                (false, true) => std::cmp::Ordering::Greater,
                _ => a.name.cmp(&b.name),
            }
        });

        info!("JMAP: found {} mailboxes", folders.len());
        Ok(folders)
    }

    /// The ID of the mailbox [`Self::list_folders`] calls `folder`, and
    /// the IDs of all mailboxes by their name there.
    pub async fn find_mailbox(
        &self,
        folder: &str,
    ) -> Result<(String, HashMap<String, String>), UnkaiError> {
        let mailboxes = self.mailboxes().await?;
        let id = find_mailbox(&mailboxes, folder)
            .map(|m| m.id.clone())
            .ok_or_else(|| no_mailbox(folder))?;
        let by_id = mailboxes.iter().map(|m| (m.id.as_str(), m)).collect();
        let all = mailboxes
            .iter()
            .map(|m| (build_full_name(m, &by_id), m.id.clone()))
            .collect();
        Ok((id, all))
    }

    /// Create a mailbox, and those above it that are missing.
    pub async fn create_mailbox(&self, path: &str) -> Result<(), UnkaiError> {
        let mailboxes = self.mailboxes().await?;
        if exact_mailbox(&mailboxes, path).is_some() {
            return Err(UnkaiError::Protocol(format!(
                "There already is a folder '{path}'"
            )));
        }
        self.ensure_mailbox(&mailboxes, path).await?;
        Ok(())
    }

    /// Delete a mailbox with its messages.  Those that are in other
    /// mailboxes too stay there.
    pub async fn delete_mailbox(&self, path: &str) -> Result<(), UnkaiError> {
        let mailboxes = self.mailboxes().await?;
        let mailbox = exact_mailbox(&mailboxes, path).ok_or_else(|| no_mailbox(path))?;
        let args = json!({ "destroy": [mailbox.id], "onDestroyRemoveEmails": true });
        let result: SetResult = self.call_one("Mailbox/set", args).await?;
        result.all_done("delete the folder")
    }

    /// Rename a mailbox, or move it below another one.
    pub async fn rename_mailbox(&self, from: &str, to: &str) -> Result<(), UnkaiError> {
        let mailboxes = self.mailboxes().await?;
        let mailbox = exact_mailbox(&mailboxes, from).ok_or_else(|| no_mailbox(from))?;
        let old_parent = from.rsplit_once('/').map(|(parent, _)| parent);
        let (parent, name) = match to.rsplit_once('/') {
            Some((parent, name)) => (Some(parent), name),
            None => (None, to),
        };
        let mut patch = json!({ "name": name });
        if parent != old_parent {
            patch["parentId"] = match parent {
                Some(parent) => json!(self.ensure_mailbox(&mailboxes, parent).await?),
                None => Value::Null,
            };
        }
        let args = json!({ "update": { mailbox.id.as_str(): patch } });
        let result: SetResult = self.call_one("Mailbox/set", args).await?;
        result.all_done("rename the folder")
    }

    /// The ID of the mailbox with this path, created if it is missing.
    async fn ensure_mailbox(
        &self,
        mailboxes: &[JmapMailbox],
        path: &str,
    ) -> Result<String, UnkaiError> {
        if let Some(mailbox) = find_mailbox(mailboxes, path) {
            return Ok(mailbox.id.clone());
        }
        // The longest part of the path that exists.
        let above = path.rmatch_indices('/').find_map(|(at, _)| {
            find_mailbox(mailboxes, &path[..at]).map(|m| (m.id.clone(), &path[at + 1..]))
        });
        let (mut parent, missing) = match above {
            Some((id, rest)) => (Some(id), rest),
            None => (None, path),
        };
        for name in missing.split('/') {
            let args = json!({ "create": { "m": { "name": name, "parentId": parent } } });
            let result: SetResult = self.call_one("Mailbox/set", args).await?;
            parent = Some(result.created("m", "create the folder")?);
        }
        parent.ok_or_else(|| no_mailbox(path))
    }

    /// The IDs of the newest `limit` messages in a mailbox, newest first.
    pub async fn newest_ids(
        &self,
        mailbox_id: &str,
        limit: u32,
    ) -> Result<Vec<String>, UnkaiError> {
        let filter = json!({ "inMailbox": mailbox_id });
        Ok(self.query(&filter, 0, limit as usize).await?.ids)
    }

    /// The IDs of all messages in a mailbox, newest first.
    ///
    /// Whatever is missing here gets removed from the cache.  So if the
    /// mailbox changes between two pages, this starts over.
    ///
    /// Also returns the state of the list, for [`Self::list_state`].
    pub async fn all_ids(&self, mailbox_id: &str) -> Result<(Vec<String>, String), UnkaiError> {
        self.all_matching(json!({ "inMailbox": mailbox_id })).await
    }

    /// How many messages are in a mailbox, and the state of their list.
    /// As long as the state is the same, so are the messages.
    pub async fn list_state(&self, mailbox_id: &str) -> Result<(Option<u64>, String), UnkaiError> {
        self.state_of(&json!({ "inMailbox": mailbox_id })).await
    }

    async fn state_of(&self, filter: &Value) -> Result<(Option<u64>, String), UnkaiError> {
        let result = self.query(filter, 0, 1).await?;
        Ok((result.total, result.query_state))
    }

    /// The IDs of all unread messages in a mailbox.
    ///
    /// Also returns the state of the list, for [`Self::unread_state`].
    pub async fn unread_ids(&self, mailbox_id: &str) -> Result<(Vec<String>, String), UnkaiError> {
        self.all_matching(unread(mailbox_id)).await
    }

    /// As [`Self::list_state`], for the unread messages.
    pub async fn unread_state(
        &self,
        mailbox_id: &str,
    ) -> Result<(Option<u64>, String), UnkaiError> {
        self.state_of(&unread(mailbox_id)).await
    }

    /// The IDs of all messages in a mailbox that match, newest first.
    pub async fn search_ids(
        &self,
        mailbox_id: &str,
        query: &MailQuery,
    ) -> Result<Vec<String>, UnkaiError> {
        let (ids, _state) = self.all_matching(filter(mailbox_id, query)).await?;
        Ok(ids)
    }

    async fn all_matching(&self, filter: Value) -> Result<(Vec<String>, String), UnkaiError> {
        'again: for _ in 0..3 {
            let first = self.query(&filter, 0, IDS_PER_PAGE).await?;
            let mut ids = first.ids;
            let mut last_page = ids.len();
            while last_page > 0 && first.total.is_none_or(|total| (ids.len() as u64) < total) {
                let page = self.query(&filter, ids.len(), IDS_PER_PAGE).await?;
                if page.query_state != first.query_state {
                    continue 'again;
                }
                last_page = page.ids.len();
                ids.extend(page.ids);
            }
            if first.total.is_some_and(|total| (ids.len() as u64) < total) {
                return Err(UnkaiError::Protocol(
                    "The JMAP server listed only a part of the mailbox".into(),
                ));
            }
            return Ok((ids, first.query_state));
        }
        Err(UnkaiError::Protocol(
            "The mailbox kept changing while it was listed".into(),
        ))
    }

    async fn query(
        &self,
        filter: &Value,
        position: usize,
        limit: usize,
    ) -> Result<EmailQueryResult, UnkaiError> {
        self.call_one(
            "Email/query",
            json!({
                "filter": filter,
                "sort": [{ "property": "receivedAt", "isAscending": false }],
                "position": position,
                "limit": limit,
                "calculateTotal": true,
            }),
        )
        .await
    }

    /// Properties of any number of messages.  IDs the server doesn't know
    /// (any more) are left out.
    async fn get_emails(
        &self,
        ids: &[String],
        properties: &[&str],
    ) -> Result<Vec<JmapEmail>, UnkaiError> {
        let mut all = Vec::with_capacity(ids.len());
        for ids in ids.chunks(IDS_PER_CALL) {
            let result: GetResult<JmapEmail> = self
                .call_one("Email/get", json!({ "ids": ids, "properties": properties }))
                .await?;
            all.extend(result.list);
        }
        Ok(all)
    }

    /// Envelopes by ID, in no particular order, of the messages that are
    /// still in the mailbox.  `uid`, `folder` and `account_id` are for the
    /// caller to fill in.
    pub async fn envelopes(
        &self,
        mailbox_id: &str,
        ids: &[String],
    ) -> Result<HashMap<String, EmailEnvelope>, UnkaiError> {
        let emails = self.get_emails(ids, ENVELOPE_PROPERTIES).await?;
        Ok(emails
            .into_iter()
            .filter(|email| is_in(email, mailbox_id))
            .map(|email| (email.id.clone(), envelope(email)))
            .collect())
    }

    /// The Message-IDs in a mailbox, without angle brackets.
    pub async fn message_ids(&self, mailbox_id: &str) -> Result<HashSet<String>, UnkaiError> {
        let (ids, _state) = self.all_ids(mailbox_id).await?;
        let emails = self.get_emails(&ids, &["id", "messageId"]).await?;
        Ok(emails
            .into_iter()
            .flat_map(|email| email.message_id.unwrap_or_default())
            .collect())
    }

    /// Find a message in a mailbox by its Message-ID.
    pub async fn find_message(
        &self,
        mailbox_id: &str,
        message_id: &str,
    ) -> Result<Option<String>, UnkaiError> {
        let message_id = message_id.trim().trim_matches(['<', '>']);
        let filter = json!({ "inMailbox": mailbox_id, "header": ["Message-ID", message_id] });
        // Not every server can search for a header, but then a message we
        // just stored is among the newest.
        let mut ids = match self.query(&filter, 0, 10).await {
            Ok(result) => result.ids,
            Err(UnkaiError::Protocol(_)) => Vec::new(),
            Err(e) => return Err(e),
        };
        ids.extend(self.newest_ids(mailbox_id, 50).await?);
        let emails = self.get_emails(&ids, &["id", "messageId"]).await?;
        Ok(emails
            .into_iter()
            .find(|email| email.message_id.iter().flatten().any(|id| id == message_id))
            .map(|email| email.id))
    }

    /// The current keywords of messages that still exist.
    pub async fn keywords(&self, ids: &[String]) -> Result<HashMap<String, Keywords>, UnkaiError> {
        let emails = self.get_emails(ids, &["id", "keywords"]).await?;
        Ok(emails
            .into_iter()
            .map(|email| (email.id.clone(), Keywords::of(&email)))
            .collect())
    }

    /// Download a message exactly as it arrived (RFC 8621 §4.1.4).
    ///
    /// The server could also hand out its parts already decoded, but then
    /// JMAP mail would need its own parser, and signatures can only be
    /// checked against the original bytes.
    pub async fn raw_message(&self, id: &str) -> Result<RawMessage, UnkaiError> {
        let email = self
            .get_emails(
                &[id.to_string()],
                &["id", "blobId", "keywords", "receivedAt"],
            )
            .await?
            .into_iter()
            .next()
            .ok_or(UnkaiError::MessageGone)?;
        let blob_id = email.blob_id.as_deref().ok_or_else(|| {
            UnkaiError::Protocol("The JMAP server didn't say where the message is".into())
        })?;
        let url = self.session_url(
            &self.session.download_url,
            &[
                ("accountId", &self.account_id),
                ("blobId", blob_id),
                ("name", "message.eml"),
                ("type", "message/rfc822"),
            ],
        )?;
        let bytes = send(self.signed_in(self.http.get(url)), "download")
            .await?
            .bytes()
            .await
            .map_err(|e| failed("download", e))?;
        let keywords = Keywords::of(&email);
        Ok(RawMessage {
            bytes: bytes.to_vec(),
            is_read: keywords.is_read,
            is_starred: keywords.is_starred,
            received: email.received_at.as_deref().and_then(parse_jmap_date),
        })
    }

    /// Set or remove a keyword, JMAP's name for a flag.
    pub async fn set_keyword(&self, id: &str, keyword: &str, on: bool) -> Result<(), UnkaiError> {
        // Removing one means setting it to null, not to false.
        let value = if on { Value::Bool(true) } else { Value::Null };
        self.update_email(id, json!({ format!("keywords/{keyword}"): value }))
            .await
    }

    async fn update_email(&self, id: &str, patch: Value) -> Result<(), UnkaiError> {
        let result: SetResult = self
            .call_one("Email/set", json!({ "update": { id: patch } }))
            .await?;
        match result.not_updated.unwrap_or_default().get(id) {
            None => Ok(()),
            Some(e) if e.kind == "notFound" => Err(UnkaiError::MessageGone),
            Some(e) => Err(e.refused("change the message")),
        }
    }

    /// Mark any number of messages as read.
    pub async fn mark_read(&self, ids: &[String]) -> Result<(), UnkaiError> {
        self.update_emails(ids, &json!({ "keywords/$seen": true }))
            .await
    }

    async fn update_emails(&self, ids: &[String], patch: &Value) -> Result<(), UnkaiError> {
        for ids in ids.chunks(IDS_PER_CALL) {
            let update: serde_json::Map<String, Value> =
                ids.iter().map(|id| (id.clone(), patch.clone())).collect();
            let result: SetResult = self
                .call_one("Email/set", json!({ "update": update }))
                .await?;
            result.all_done("change the messages")?;
        }
        Ok(())
    }

    // ── Moving and deleting ────────────────────────────────────

    /// Move messages from one mailbox to another.  Returns those that
    /// were still there.
    pub async fn move_emails(
        &self,
        ids: &[String],
        from: &str,
        to: &str,
    ) -> Result<Vec<String>, UnkaiError> {
        let mut present = self.get_emails(ids, &["id", "mailboxIds"]).await?;
        present.retain(|email| is_in(email, from));
        let present: Vec<String> = present.into_iter().map(|email| email.id).collect();
        if from != to {
            let patch = json!({
                format!("mailboxIds/{from}"): null,
                format!("mailboxIds/{to}"): true,
            });
            self.update_emails(&present, &patch).await?;
        }
        Ok(present)
    }

    /// Delete messages for good.  One that is in other mailboxes too only
    /// disappears from this one.  Returns those that were still there.
    pub async fn delete_emails(
        &self,
        ids: &[String],
        mailbox_id: &str,
    ) -> Result<Vec<String>, UnkaiError> {
        let mut deleted = Vec::new();
        for ids in ids.chunks(IDS_PER_CALL) {
            let mut destroy = Vec::new();
            let mut update = serde_json::Map::new();
            for email in self.get_emails(ids, &["id", "mailboxIds"]).await? {
                if !is_in(&email, mailbox_id) {
                    continue;
                }
                deleted.push(email.id.clone());
                if email.mailbox_ids.values().filter(|there| **there).count() > 1 {
                    let patch = json!({ format!("mailboxIds/{mailbox_id}"): null });
                    update.insert(email.id, patch);
                } else {
                    destroy.push(email.id);
                }
            }
            if destroy.is_empty() && update.is_empty() {
                continue;
            }
            let args = json!({ "update": update, "destroy": destroy });
            let result: SetResult = self.call_one("Email/set", args).await?;
            result.all_done("delete the messages")?;
        }
        Ok(deleted)
    }

    // ── Sending ────────────────────────────────────────────────

    /// Send a finished message to its recipients.  Keeps no copy.
    ///
    /// The server only sends messages it stores, so this puts one into
    /// Drafts first, which disappears as soon as it is sent.
    pub async fn submit(&self, submission: &Submission<'_>) -> Result<(), UnkaiError> {
        let identity = self.find_identity(submission.sender).await?;
        let mailboxes = self.mailboxes().await?;
        let mailbox = with_role(&mailboxes, "drafts").or_else(|_| with_role(&mailboxes, "sent"))?;
        let email_id = self
            .import(submission.message, mailbox, &["$draft", "$seen"], None)
            .await?
            .id();
        let result = self.submit_stored(&email_id, &identity, submission).await;
        if result.is_err() {
            // Otherwise every attempt would leave a draft behind.
            let destroyed: Result<Value, _> = self
                .call_one("Email/set", json!({ "destroy": [email_id] }))
                .await;
            if let Err(e) = destroyed {
                warn!("could not remove the draft of a failed submission: {e}");
            }
        }
        result
    }

    async fn submit_stored(
        &self,
        email_id: &str,
        identity_id: &str,
        submission: &Submission<'_>,
    ) -> Result<(), UnkaiError> {
        // #461: a request for delivery receipts needs a server that can
        // pass it on, and others may refuse the mail because of it.
        let with_dsn = submission.request_delivery_receipt && self.submission_supports_dsn();
        if submission.request_delivery_receipt && !with_dsn {
            warn!("the JMAP server can't request delivery receipts, sending without");
        }
        let recipients: Vec<Value> = submission
            .recipients
            .iter()
            .map(|address| {
                if with_dsn {
                    json!({ "email": address, "parameters": { "NOTIFY": "SUCCESS,FAILURE" } })
                } else {
                    json!({ "email": address })
                }
            })
            .collect();
        // The answer also reports on the destroyed draft, under the same
        // call ID, so it matters that `read` looks at the name too.
        let result: SetResult = self
            .call_one(
                "EmailSubmission/set",
                json!({
                    "create": {
                        "sub": {
                            "emailId": email_id,
                            "identityId": identity_id,
                            "envelope": {
                                "mailFrom": { "email": submission.sender },
                                "rcptTo": recipients,
                            },
                        },
                    },
                    "onSuccessDestroyEmail": ["#sub"],
                }),
            )
            .await?;
        result.created("sub", "send the email")?;
        info!("JMAP: email submitted");
        Ok(())
    }

    /// Store a copy of a sent message in the Sent mailbox.
    pub async fn store_in_sent(&self, message: &[u8]) -> Result<(), UnkaiError> {
        let mailboxes = self.mailboxes().await?;
        let sent = with_role(&mailboxes, "sent")?;
        self.store(message, sent, &["$seen"], None).await
    }

    /// Store a message in a mailbox.  `received` is when it originally
    /// arrived, `None` means now.
    pub async fn store(
        &self,
        message: &[u8],
        mailbox_id: &str,
        keywords: &[&str],
        received: Option<DateTime<Utc>>,
    ) -> Result<(), UnkaiError> {
        let imported = self.import(message, mailbox_id, keywords, received).await?;
        let Imported::Existing(id) = imported else {
            return Ok(());
        };
        let mut patch = json!({ format!("mailboxIds/{mailbox_id}"): true });
        if !keywords.contains(&"$draft") {
            patch["keywords/$draft"] = Value::Null;
        }
        for keyword in keywords {
            patch[format!("keywords/{keyword}")] = json!(true);
        }
        self.update_email(&id, patch).await
    }

    /// Upload a message and add it to a mailbox (RFC 8621 §4.8).
    async fn import(
        &self,
        message: &[u8],
        mailbox_id: &str,
        keywords: &[&str],
        received: Option<DateTime<Utc>>,
    ) -> Result<Imported, UnkaiError> {
        let url = self.session_url(&self.session.upload_url, &[("accountId", &self.account_id)])?;
        let request = self
            .http
            .post(url)
            .header("Content-Type", "message/rfc822")
            .body(message.to_vec());
        let blob: UploadResult = send(self.signed_in(request), "upload")
            .await?
            .json()
            .await
            .map_err(|e| UnkaiError::Protocol(format!("Failed to parse JMAP upload: {e}")))?;
        let keywords: serde_json::Map<String, Value> = keywords
            .iter()
            .map(|keyword| (keyword.to_string(), json!(true)))
            .collect();
        let mut email = json!({
            "blobId": blob.blob_id,
            "mailboxIds": { mailbox_id: true },
            "keywords": keywords,
        });
        if let Some(received) = received {
            email["receivedAt"] = json!(received.to_rfc3339_opts(SecondsFormat::Secs, true));
        }
        let mut result: SetResult = self
            .call_one("Email/import", json!({ "emails": { "m": email } }))
            .await?;
        // Some servers store equal messages only once.
        if let Some(existing) = result
            .not_created
            .as_mut()
            .and_then(|errors| errors.get_mut("m"))
            .and_then(|error| error.existing_id.take())
        {
            return Ok(Imported::Existing(existing));
        }
        result.created("m", "store the email").map(Imported::New)
    }

    /// The identity to send as.
    ///
    /// Without a match the first one is as good as any: the server
    /// decides whether it accepts the sender.
    async fn find_identity(&self, sender: &str) -> Result<String, UnkaiError> {
        let result: GetResult<Identity> = self.call_one("Identity/get", json!({})).await?;
        let domain = sender.rsplit_once('@').map(|(_, domain)| domain);
        let exact = |id: &&Identity| id.email.eq_ignore_ascii_case(sender);
        // `*@example.com` stands for every address there (RFC 8621 §6).
        let wildcard = |id: &&Identity| {
            id.email
                .strip_prefix("*@")
                .is_some_and(|d| domain.is_some_and(|domain| d.eq_ignore_ascii_case(domain)))
        };
        let identities = &result.list;
        identities
            .iter()
            .find(exact)
            .or_else(|| identities.iter().find(wildcard))
            .or_else(|| identities.first())
            .map(|id| id.id.clone())
            .ok_or_else(|| UnkaiError::Protocol("No JMAP identities available for sending".into()))
    }

    /// Whether this account's submission capability advertises the
    /// ESMTP `DSN` extension (#461).
    ///
    /// RFC 8621 §1.3: the `urn:ietf:params:jmap:submission`
    /// capability object carries `submissionExtensions`, a map of
    /// ESMTP keyword → argument list for every extension the
    /// server's outbound relay accepts envelope parameters for.
    /// Only when `DSN` appears there is it legal to put RFC 3461
    /// `NOTIFY` parameters on a submission envelope — servers may
    /// reject envelopes carrying parameters they didn't advertise.
    fn submission_supports_dsn(&self) -> bool {
        self.session
            .accounts
            .get(&self.account_id)
            .and_then(|acc| {
                acc.account_capabilities
                    .get("urn:ietf:params:jmap:submission")
            })
            .and_then(|cap| cap.get("submissionExtensions"))
            .and_then(|ext| ext.as_object())
            .is_some_and(|exts| exts.keys().any(|k| k.eq_ignore_ascii_case("DSN")))
    }

    /// Return the event source URL for push notifications.
    ///
    /// The frontend (or a background task) can connect to this URL with
    /// an EventSource/SSE client to receive real-time change notifications
    /// without polling.
    pub fn event_source_url(&self) -> Result<String, UnkaiError> {
        // The session's eventSourceUrl is a template with `{types}`,
        // `{closeafter}`, and `{ping}` placeholders (RFC 8620 §7.3).
        let url = self
            .session
            .event_source_url
            .replace("{types}", "*")
            .replace("{closeafter}", "no")
            .replace("{ping}", "30");
        self.session_url(&url, &[]).map(String::from)
    }

    /// The JMAP account ID for this session.
    pub fn account_id(&self) -> &str {
        &self.account_id
    }

    /// Test the JMAP connection — used during account setup.
    pub async fn test(
        base_url: &str,
        username: &str,
        password: &str,
        trusted_certs: &[TrustedCert],
    ) -> Result<String, UnkaiError> {
        let client = Self::connect(
            base_url,
            username,
            password,
            LoginScheme::default(),
            trusted_certs,
        )
        .await?;
        let account_name = client
            .session
            .accounts
            .get(&client.account_id)
            .map(|a| a.name.as_str())
            .unwrap_or("unknown");
        Ok(format!(
            "JMAP login succeeded (account: {account_name}, id: {})",
            client.account_id
        ))
    }
}

// ── Free-standing helpers ──────────────────────────────────────

/// Time for one method call.  Uploads and downloads may take longer, for
/// them only silence counts.
const CALL_TIMEOUT: Duration = Duration::from_secs(60);

fn http_client(trusted_certs: &[TrustedCert]) -> Result<Client, UnkaiError> {
    client_builder(trusted_certs)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(120))
        .build()
        .map_err(|e| network_error("Failed to build HTTP client", e))
}

/// The filter for the unread messages in a mailbox.
fn unread(mailbox_id: &str) -> Value {
    json!({ "inMailbox": mailbox_id, "notKeyword": "$seen" })
}

/// How a request proves who it is from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LoginScheme {
    /// Username and password.
    #[default]
    Basic,
    /// An API token.
    Bearer,
}

impl LoginScheme {
    fn other(self) -> Self {
        match self {
            Self::Basic => Self::Bearer,
            Self::Bearer => Self::Basic,
        }
    }

    /// Whether a server that refused the login names this scheme.
    fn is_offered(self, headers: &HeaderMap) -> bool {
        let name = match self {
            Self::Basic => "basic",
            Self::Bearer => "bearer",
        };
        headers
            .get_all(WWW_AUTHENTICATE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            // One header can hold several challenges.
            .flat_map(|value| value.split(','))
            .filter_map(|part| part.split_whitespace().next())
            .any(|word| word.eq_ignore_ascii_case(name))
    }
}

/// What the user entered, and how this server wants it.
///
/// Nobody has to say whether it is a password or a token: if one way is
/// refused and the server offers the other, that is tried too.
struct Login {
    username: String,
    secret: String,
    scheme: LoginScheme,
}

impl Login {
    fn add_to(&self, request: RequestBuilder) -> RequestBuilder {
        match self.scheme {
            LoginScheme::Basic => request.basic_auth(&self.username, Some(&self.secret)),
            LoginScheme::Bearer => request.bearer_auth(&self.secret),
        }
    }

    /// Whether the secret can be a token.  Others don't fit in the header.
    fn may_use(&self, scheme: LoginScheme) -> bool {
        scheme == LoginScheme::Basic || self.secret.bytes().all(|b| b.is_ascii_graphic())
    }

    /// Sign in at `url` and return the server's answer.
    async fn find(
        http: &Client,
        url: &Url,
        username: &str,
        secret: &str,
        scheme: LoginScheme,
    ) -> Result<(Self, Response), UnkaiError> {
        const WHAT: &str = "session discovery";
        let mut login = Self {
            username: username.to_string(),
            secret: secret.to_string(),
            scheme,
        };
        if !login.may_use(login.scheme) {
            login.scheme = login.scheme.other();
        }
        let attempt = |login: &Self| {
            let request = http.get(url.clone()).timeout(CALL_TIMEOUT);
            login.add_to(request).send()
        };
        let mut response = attempt(&login).await.map_err(|e| failed(WHAT, e))?;
        let other = login.scheme.other();
        if response.status() == StatusCode::UNAUTHORIZED
            && response.url().origin() == url.origin()
            && other.is_offered(response.headers())
            && login.may_use(other)
        {
            login.scheme = other;
            response = attempt(&login).await.map_err(|e| failed(WHAT, e))?;
        }
        // On the way to another server the login is left out.  Its address
        // has to come from the user, as it gets the password.
        if response.status() == StatusCode::UNAUTHORIZED && response.url().origin() != url.origin()
        {
            return Err(UnkaiError::Protocol(format!(
                "The JMAP server is at another address: {}",
                response.url().origin().ascii_serialization()
            )));
        }
        let response = check(response, WHAT).await?;
        Ok((login, response))
    }
}

fn failed(what: &str, error: reqwest::Error) -> UnkaiError {
    network_error(&format!("JMAP {what} failed"), error)
}

/// Send a request and turn everything but a success into an error.
async fn send(request: RequestBuilder, what: &str) -> Result<Response, UnkaiError> {
    let response = request.send().await.map_err(|e| failed(what, e))?;
    check(response, what).await
}

async fn check(response: Response, what: &str) -> Result<Response, UnkaiError> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    match status {
        StatusCode::UNAUTHORIZED => Err(UnkaiError::Auth(
            "JMAP authentication failed — check the password or API token".into(),
        )),
        // The message was there a moment ago.
        StatusCode::NOT_FOUND if what == "download" => Err(UnkaiError::MessageGone),
        _ => {
            let body = response.text().await.unwrap_or_default();
            let body: String = body.chars().take(300).collect();
            Err(UnkaiError::Protocol(format!(
                "JMAP {what} returned HTTP {status}: {body}"
            )))
        }
    }
}

/// The answers to one batch of method calls.
struct Answers(Vec<MethodResponse>);

impl Answers {
    /// The answer to the call `call_id` of the method `name`.
    ///
    /// A failed call is answered with a method called `error`, and one
    /// call may cause several answers (RFC 8620 §3.4 and §3.6).
    fn read<T: DeserializeOwned>(self, name: &str, call_id: &str) -> Result<T, UnkaiError> {
        let mut answers = self.0.into_iter().filter(|a| a.call_id == call_id);
        let answer = answers
            .find(|a| a.name == name || a.name == "error")
            .ok_or_else(|| UnkaiError::Protocol(format!("The JMAP server didn't answer {name}")))?;
        if answer.name == "error" {
            let text = |key: &str| answer.args[key].as_str().unwrap_or_default().to_string();
            return Err(UnkaiError::Protocol(format!(
                "The JMAP server refused {name}: {} {}",
                text("type"),
                text("description")
            )));
        }
        serde_json::from_value(answer.args)
            .map_err(|e| UnkaiError::Protocol(format!("Failed to parse {name}: {e}")))
    }
}

/// Where an imported message ended up.
enum Imported {
    New(String),
    Existing(String),
}

impl Imported {
    fn id(self) -> String {
        match self {
            Self::New(id) | Self::Existing(id) => id,
        }
    }
}

fn is_in(email: &JmapEmail, mailbox_id: &str) -> bool {
    email.mailbox_ids.get(mailbox_id) == Some(&true)
}

fn no_mailbox(folder: &str) -> UnkaiError {
    UnkaiError::Protocol(format!("No JMAP mailbox matching '{folder}'"))
}

/// The mailbox with exactly this path, for changes to the mailbox itself.
fn exact_mailbox<'a>(mailboxes: &'a [JmapMailbox], path: &str) -> Option<&'a JmapMailbox> {
    let by_id = mailboxes.iter().map(|m| (m.id.as_str(), m)).collect();
    mailboxes
        .iter()
        .find(|m| build_full_name(m, &by_id) == path)
}

fn find_mailbox<'a>(mailboxes: &'a [JmapMailbox], path: &str) -> Option<&'a JmapMailbox> {
    // Two names may differ only in case, so the exact one goes first.
    exact_mailbox(mailboxes, path)
        .or_else(|| {
            let by_id = mailboxes.iter().map(|m| (m.id.as_str(), m)).collect();
            mailboxes
                .iter()
                .find(|m| build_full_name(m, &by_id).eq_ignore_ascii_case(path))
        })
        .or_else(|| {
            // The inbox has the same name everywhere in the app.
            mailboxes
                .iter()
                .find(|m| path.eq_ignore_ascii_case("inbox") && m.role.as_deref() == Some("inbox"))
        })
}

fn with_role<'a>(mailboxes: &'a [JmapMailbox], role: &str) -> Result<&'a str, UnkaiError> {
    mailboxes
        .iter()
        .find(|m| m.role.as_deref() == Some(role))
        .map(|m| m.id.as_str())
        .ok_or_else(|| UnkaiError::Protocol(format!("No JMAP mailbox with role '{role}'")))
}

fn envelope(email: JmapEmail) -> EmailEnvelope {
    let keywords = Keywords::of(&email);
    let display = |list: &Option<Vec<EmailAddress>>| -> Vec<String> {
        list.iter().flatten().map(EmailAddress::display).collect()
    };
    EmailEnvelope {
        uid: 0,
        folder: String::new(),
        account_id: String::new(),
        from: display(&email.from).into_iter().next().unwrap_or_default(),
        to_addrs: display(&email.to),
        date: email
            .received_at
            .as_deref()
            .and_then(parse_jmap_date)
            .unwrap_or_else(Utc::now),
        is_read: keywords.is_read,
        is_starred: keywords.is_starred,
        is_answered: keywords.is_answered,
        // Both are lists, but only ever have one entry in practice.
        message_id: email.message_id.into_iter().flatten().next(),
        in_reply_to: email.in_reply_to.into_iter().flatten().next(),
        references_ids: email.references.unwrap_or_default(),
        priority: priority_from_headers(
            email.header_x_priority.as_deref(),
            email.header_importance.as_deref(),
            email.header_msmail_priority.as_deref(),
        ),
        is_mdn_report: is_mdn_report_content_type(email.header_content_type.as_deref()),
        has_attachments: false,
        subject: email.subject.unwrap_or_default(),
        // Known once the message was opened.
        protection: None,
        signature_status: None,
        // The rest exists only in the cache, which fills it in.
        replied_kind: None,
        thread_id: None,
        thread_total_count: None,
        is_pinned: false,
        reminder_at: None,
        priority_override: None,
    }
}

/// Build a full hierarchical folder name by walking up parent_id links.
///
/// E.g. if "Work" has parent "INBOX", the result is "INBOX/Work".  The
/// inbox is always "INBOX", whatever the server calls it: the cache would
/// otherwise keep its mail twice, under both names.
fn build_full_name(mbox: &JmapMailbox, by_id: &HashMap<&str, &JmapMailbox>) -> String {
    let name = |m: &'_ JmapMailbox| match (m.role.as_deref(), &m.parent_id) {
        (Some("inbox"), None) => "INBOX".to_string(),
        _ => m.name.clone(),
    };
    let mut parts = vec![name(mbox)];
    let mut seen = HashSet::from([mbox.id.as_str()]);
    let mut current = mbox.parent_id.as_deref();
    // A broken server might send a circle.
    while let Some(parent) = current.and_then(|id| by_id.get(id))
        && seen.insert(&parent.id)
    {
        parts.push(name(parent));
        current = parent.parent_id.as_deref();
    }
    parts.reverse();
    parts.join("/")
}

/// #416: is this raw `Content-Type:` header value an incoming read
/// receipt (`multipart/report; report-type=disposition-notification`,
/// RFC 8098 §3 / RFC 6522)?  String-level check on the header text —
/// the JMAP envelope fetch hands us the raw header via the
/// `header:Content-Type:asText` property, and the two substrings
/// together are unambiguous enough that a full MIME parameter parse
/// would buy nothing.  Matching on `disposition-notification` alone
/// (not `report-type=disposition-notification`) keeps both the
/// quoted and unquoted parameter forms covered.
fn is_mdn_report_content_type(ct: Option<&str>) -> bool {
    ct.is_some_and(|v| {
        let v = v.to_ascii_lowercase();
        v.contains("multipart/report") && v.contains("disposition-notification")
    })
}

/// Parse a JMAP date string (RFC 3339 / ISO 8601) to chrono UTC.
fn parse_jmap_date(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
        .or_else(|| {
            // Some servers omit the timezone offset — try naive parse.
            chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S")
                .ok()
                .map(|naive| naive.and_utc())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn challenges_name_the_schemes() {
        let headers = |values: &[&'static str]| {
            let mut headers = HeaderMap::new();
            for value in values {
                headers.append(WWW_AUTHENTICATE, value.parse().unwrap());
            }
            headers
        };
        let token = headers(&["Bearer resource_metadata=\"https://example.com/basic\""]);
        assert!(LoginScheme::Bearer.is_offered(&token));
        assert!(!LoginScheme::Basic.is_offered(&token));
        for both in [
            headers(&["Basic realm=\"mail\", bearer"]),
            headers(&["Basic realm=\"mail\"", "Bearer"]),
        ] {
            assert!(LoginScheme::Bearer.is_offered(&both));
            assert!(LoginScheme::Basic.is_offered(&both));
        }
        assert!(!LoginScheme::Bearer.is_offered(&headers(&[])));
    }
}
