//! JMAP client: mail access over HTTPS and JSON.
//!
//! Everything here speaks in JMAP's own IDs.  The mapping to the numbers
//! the rest of the app uses is `JmapBackend`'s job (in `unkai-backend`).

use chrono::{DateTime, Utc};
use reqwest::{Client, RequestBuilder, Response, StatusCode};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tracing::{info, warn};
use unkai_core::error::UnkaiError;
use unkai_core::models::{EmailEnvelope, Folder, TrustedCert, priority_from_headers};
use unkai_core::tls::build_client_config;
use unkai_core::url::{ensure_https, percent_encode};
use url::Url;

use crate::types::*;

/// An authenticated JMAP client.
///
/// Unlike `ImapClient`, this has no connection to keep alive: each call
/// is one HTTP request.  The session metadata (API URL, account ID)
/// comes from the discovery at the start.
pub struct JmapClient {
    http: Client,
    username: String,
    password: String,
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
    /// where to send method calls and which mail account to use.  Signing
    /// in is HTTP Basic Auth on every request.
    ///
    /// `base_url` is the server root, e.g. `https://mail.example.com`.
    /// `trusted_certs` are the certificates the user accepted for this
    /// account, as for IMAP.
    pub async fn connect(
        base_url: &str,
        username: &str,
        password: &str,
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
        let request = http
            .get(well_known)
            .basic_auth(username, Some(password))
            .timeout(CALL_TIMEOUT);
        let session: Session = send(request, "session discovery")
            .await?
            .json()
            .await
            .map_err(|e| {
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
            username: username.to_string(),
            password: password.to_string(),
            session,
            account_id,
            base_url: base,
        })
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
        request.basic_auth(&self.username, Some(&self.password))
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

    /// The ID of the mailbox [`Self::list_folders`] calls `folder`.
    pub async fn mailbox_id(&self, folder: &str) -> Result<String, UnkaiError> {
        let mailboxes = self.mailboxes().await?;
        let by_id: HashMap<&str, &JmapMailbox> =
            mailboxes.iter().map(|m| (m.id.as_str(), m)).collect();
        let named = |same: fn(&str, &str) -> bool| {
            mailboxes
                .iter()
                .find(|m| same(&build_full_name(m, &by_id), folder))
        };
        // Two names may differ only in case, so the exact one goes first.
        named(|a, b| a == b)
            .or_else(|| named(str::eq_ignore_ascii_case))
            .or_else(|| {
                // The inbox has the same name everywhere in the app.
                mailboxes.iter().find(|m| {
                    folder.eq_ignore_ascii_case("inbox") && m.role.as_deref() == Some("inbox")
                })
            })
            .map(|m| m.id.clone())
            .ok_or_else(|| UnkaiError::Protocol(format!("No JMAP mailbox matching '{folder}'")))
    }

    /// The IDs of the newest `limit` messages in a mailbox, newest first.
    pub async fn newest_ids(
        &self,
        mailbox_id: &str,
        limit: u32,
    ) -> Result<Vec<String>, UnkaiError> {
        Ok(self.query(mailbox_id, 0, limit as usize).await?.ids)
    }

    /// The IDs of all messages in a mailbox, newest first.
    ///
    /// Whatever is missing here gets removed from the cache.  So if the
    /// mailbox changes between two pages, this starts over.
    pub async fn all_ids(&self, mailbox_id: &str) -> Result<Vec<String>, UnkaiError> {
        'again: for _ in 0..3 {
            let first = self.query(mailbox_id, 0, IDS_PER_PAGE).await?;
            let mut ids = first.ids;
            let mut last_page = ids.len();
            while last_page > 0 && first.total.is_none_or(|total| (ids.len() as u64) < total) {
                let page = self.query(mailbox_id, ids.len(), IDS_PER_PAGE).await?;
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
            return Ok(ids);
        }
        Err(UnkaiError::Protocol(
            "The mailbox kept changing while it was listed".into(),
        ))
    }

    async fn query(
        &self,
        mailbox_id: &str,
        position: usize,
        limit: usize,
    ) -> Result<EmailQueryResult, UnkaiError> {
        self.call_one(
            "Email/query",
            json!({
                "filter": { "inMailbox": mailbox_id },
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

    /// Envelopes by ID, in no particular order.  `uid`, `folder` and
    /// `account_id` are for the caller to fill in.
    pub async fn envelopes(
        &self,
        ids: &[String],
    ) -> Result<HashMap<String, EmailEnvelope>, UnkaiError> {
        let emails = self.get_emails(ids, ENVELOPE_PROPERTIES).await?;
        Ok(emails
            .into_iter()
            .map(|email| (email.id.clone(), envelope(email)))
            .collect())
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
            .map_err(|e| UnkaiError::Network(format!("JMAP download failed: {e}")))?;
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
            .import(
                submission.message,
                mailbox,
                json!({ "$draft": true, "$seen": true }),
            )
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
        match self.import(message, sent, json!({ "$seen": true })).await? {
            Imported::New(_) => Ok(()),
            Imported::Existing(id) => {
                let patch = json!({
                    format!("mailboxIds/{sent}"): true,
                    "keywords/$seen": true,
                    "keywords/$draft": null,
                });
                self.update_email(&id, patch).await
            }
        }
    }

    /// Upload a message and add it to a mailbox (RFC 8621 §4.8).
    async fn import(
        &self,
        message: &[u8],
        mailbox_id: &str,
        keywords: Value,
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
        let mut result: SetResult = self
            .call_one(
                "Email/import",
                json!({
                    "emails": {
                        "m": {
                            "blobId": blob.blob_id,
                            "mailboxIds": { mailbox_id: true },
                            "keywords": keywords,
                        },
                    },
                }),
            )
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
        let client = Self::connect(base_url, username, password, trusted_certs).await?;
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
    // A redirect must not lead the password to an unencrypted address.
    let redirects = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 5 {
            attempt.error("too many redirects")
        } else if let Err(e) = ensure_https(attempt.url().as_str()) {
            attempt.error(e)
        } else {
            attempt.follow()
        }
    });
    Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(120))
        .use_preconfigured_tls(Arc::unwrap_or_clone(build_client_config(trusted_certs)))
        .redirect(redirects)
        .build()
        .map_err(|e| UnkaiError::Network(format!("Failed to build HTTP client: {e}")))
}

/// Send a request and turn everything but a success into an error.
async fn send(request: RequestBuilder, what: &str) -> Result<Response, UnkaiError> {
    let response = request
        .send()
        .await
        .map_err(|e| UnkaiError::Network(format!("JMAP {what} failed: {e}")))?;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    match status {
        StatusCode::UNAUTHORIZED => Err(UnkaiError::Auth(
            "JMAP authentication failed — check username and password".into(),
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
/// E.g. if "Work" has parent "INBOX", the result is "INBOX/Work".
fn build_full_name(mbox: &JmapMailbox, by_id: &HashMap<&str, &JmapMailbox>) -> String {
    let mut parts = vec![mbox.name.as_str()];
    let mut seen = HashSet::from([mbox.id.as_str()]);
    let mut current = mbox.parent_id.as_deref();
    // A broken server might send a circle.
    while let Some(parent) = current.and_then(|id| by_id.get(id))
        && seen.insert(&parent.id)
    {
        parts.push(&parent.name);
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
