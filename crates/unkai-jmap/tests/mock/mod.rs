//! A small JMAP server in memory, also used by the tests of
//! `unkai-backend`.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};

pub struct Mail {
    pub raw: Vec<u8>,
    pub mailbox: String,
    pub keywords: BTreeMap<String, bool>,
    pub received: String,
}

#[derive(Default)]
pub struct Server {
    port: u16,
    /// By JMAP ID.
    pub mails: BTreeMap<String, Mail>,
    blobs: HashMap<String, Vec<u8>>,
    next: u32,
    /// The arguments of every method call, with its name.
    pub calls: Vec<(String, Value)>,
    /// What was sent: message and envelope.
    pub sent: Vec<(Vec<u8>, Value)>,
    /// Methods that answer with an error.
    pub broken: Vec<&'static str>,
    pub refuse_submission: bool,
    /// Entries per `Email/query`, however many were asked for.
    pub page_size: Option<usize>,
}

impl Server {
    /// Put a mail into a mailbox.  `minute` orders them.
    pub fn deliver(&mut self, id: &str, mailbox: &str, minute: u32, raw: &str) {
        self.mails.insert(
            id.into(),
            Mail {
                raw: raw.replace('\n', "\r\n").into_bytes(),
                mailbox: mailbox.into(),
                keywords: BTreeMap::new(),
                received: format!("2026-01-01T{:02}:{:02}:00Z", minute / 60, minute % 60),
            },
        );
    }

    pub fn count(&self, method: &str) -> usize {
        self.calls.iter().filter(|(name, _)| name == method).count()
    }

    fn answer(&mut self, name: &str, args: &Value) -> Vec<(&'static str, Value)> {
        if self.broken.contains(&name) {
            return vec![(
                "error",
                json!({ "type": "serverFail", "description": "oops" }),
            )];
        }
        match name {
            "Mailbox/get" => vec![("Mailbox/get", self.mailboxes())],
            "Identity/get" => vec![(
                "Identity/get",
                json!({ "accountId": "acc", "state": "1", "list": [
                    { "id": "other", "email": "other@example.com" },
                    { "id": "any", "email": "*@example.org" },
                    { "id": "me", "email": "me@example.com" },
                ]}),
            )],
            "Email/query" => vec![("Email/query", self.query(args))],
            "Email/get" => {
                let ids = args["ids"].as_array().unwrap();
                let list: Vec<Value> = ids
                    .iter()
                    .filter_map(|id| self.email(id.as_str().unwrap()))
                    .collect();
                vec![(
                    "Email/get",
                    json!({ "accountId": "acc", "state": "1", "list": list }),
                )]
            }
            "Email/set" => vec![("Email/set", self.set(args))],
            "Email/import" => vec![("Email/import", self.import(&args["emails"]["m"]))],
            "EmailSubmission/set" => self.submit(args),
            other => panic!("unknown method {other}"),
        }
    }

    fn mailboxes(&self) -> Value {
        json!({ "accountId": "acc", "state": "1", "list": [
            { "id": "in", "name": "Inbox", "role": "inbox", "unreadEmails": 3 },
            { "id": "drafts", "name": "Drafts", "role": "drafts" },
            { "id": "sent", "name": "Sent", "role": "sent" },
            { "id": "work", "name": "Work", "parentId": "in" },
            { "id": "a", "name": "A", "parentId": "b" },
            { "id": "b", "name": "B", "parentId": "a" },
        ]})
    }

    fn query(&self, args: &Value) -> Value {
        let mut hits: Vec<_> = self
            .mails
            .iter()
            .filter(|(_, m)| args["filter"]["inMailbox"] == m.mailbox.as_str())
            .map(|(id, m)| (&m.received, id))
            .collect();
        hits.sort();
        hits.reverse();
        let limit = args["limit"].as_u64().unwrap() as usize;
        let limit = limit.min(self.page_size.unwrap_or(usize::MAX));
        let page: Vec<_> = hits
            .iter()
            .skip(args["position"].as_u64().unwrap() as usize)
            .take(limit)
            .map(|(_, id)| id)
            .collect();
        json!({ "accountId": "acc", "ids": page, "total": hits.len(), "queryState": "1" })
    }

    fn email(&self, id: &str) -> Option<Value> {
        let mail = self.mails.get(id)?;
        let raw = String::from_utf8_lossy(&mail.raw);
        let header = |name: &str| {
            raw.lines()
                .take_while(|line| !line.is_empty())
                .find_map(|line| line.strip_prefix(&format!("{name}: ")))
                .map(str::to_string)
        };
        let ids = |name: &str| {
            header(name).map(|ids| {
                ids.split(' ')
                    .map(|id| id.trim_matches(['<', '>']).to_string())
                    .collect::<Vec<_>>()
            })
        };
        Some(json!({
            "id": id,
            "blobId": format!("blob-{id}"),
            "from": [{ "name": null, "email": header("From") }],
            "to": [{ "name": "Me", "email": "me@example.com" }],
            "subject": header("Subject"),
            "receivedAt": mail.received,
            "keywords": mail.keywords,
            "messageId": ids("Message-ID"),
            "inReplyTo": ids("In-Reply-To"),
            "references": ids("References"),
        }))
    }

    fn set(&mut self, args: &Value) -> Value {
        let mut not_updated = json!({});
        for (id, patch) in args["update"].as_object().into_iter().flatten() {
            let Some(mail) = self.mails.get_mut(id) else {
                not_updated[id] = json!({ "type": "notFound" });
                continue;
            };
            for (path, value) in patch.as_object().unwrap() {
                match path.split_once('/').unwrap() {
                    ("keywords", keyword) if value.is_null() => {
                        mail.keywords.remove(keyword);
                    }
                    ("keywords", keyword) => {
                        mail.keywords.insert(keyword.into(), true);
                    }
                    (_, mailbox) => mail.mailbox = mailbox.into(),
                }
            }
        }
        for id in args["destroy"].as_array().into_iter().flatten() {
            self.mails.remove(id.as_str().unwrap());
        }
        json!({ "accountId": "acc", "notUpdated": not_updated })
    }

    fn import(&mut self, email: &Value) -> Value {
        let raw = self.blobs[email["blobId"].as_str().unwrap()].clone();
        if let Some((id, _)) = self.mails.iter().find(|(_, m)| m.raw == raw) {
            let error = json!({ "type": "alreadyExists", "existingId": id });
            return json!({ "accountId": "acc", "created": null, "notCreated": { "m": error } });
        }
        self.next += 1;
        let id = format!("imported-{}", self.next);
        let mailbox = email["mailboxIds"].as_object().unwrap().keys().next();
        self.mails.insert(
            id.clone(),
            Mail {
                raw,
                mailbox: mailbox.unwrap().clone(),
                keywords: serde_json::from_value(email["keywords"].clone()).unwrap(),
                received: "2026-01-02T00:00:00Z".into(),
            },
        );
        json!({ "accountId": "acc", "created": { "m": { "id": id } } })
    }

    fn submit(&mut self, args: &Value) -> Vec<(&'static str, Value)> {
        let create = &args["create"]["sub"];
        if self.refuse_submission {
            let error = json!({ "type": "forbiddenFrom", "description": "not you" });
            return vec![(
                "EmailSubmission/set",
                json!({ "accountId": "acc", "notCreated": { "sub": error } }),
            )];
        }
        let id = create["emailId"].as_str().unwrap();
        let mail = &self.mails[id];
        self.sent.push((mail.raw.clone(), create.clone()));
        if args["onSuccessDestroyEmail"] == json!(["#sub"]) {
            self.mails.remove(id);
        }
        // The spec wants both answers under one call ID.  The order here
        // is the unfriendly one.
        vec![
            (
                "Email/set",
                json!({ "accountId": "acc", "destroyed": [id] }),
            ),
            (
                "EmailSubmission/set",
                json!({ "accountId": "acc", "created": { "sub": { "id": "s1" } } }),
            ),
        ]
    }
}

type Shared = State<Arc<Mutex<Server>>>;

fn signed_in(headers: &HeaderMap) -> Result<(), StatusCode> {
    // me@example.com:secret
    let expected = "Basic bWVAZXhhbXBsZS5jb206c2VjcmV0";
    match headers.get("authorization") {
        Some(value) if value == expected => Ok(()),
        _ => Err(StatusCode::UNAUTHORIZED),
    }
}

async fn session(State(server): Shared, headers: HeaderMap) -> Result<Json<Value>, StatusCode> {
    signed_in(&headers)?;
    let base = format!("http://127.0.0.1:{}", server.lock().unwrap().port);
    Ok(Json(json!({
        "apiUrl": "/api",
        "downloadUrl": format!("{base}/download/{{accountId}}/{{blobId}}/{{name}}?type={{type}}"),
        "uploadUrl": format!("{base}/upload/{{accountId}}/"),
        "eventSourceUrl": "/events?types={types}&closeafter={closeafter}&ping={ping}",
        "accounts": { "acc": {
            "name": "Test User", "isPersonal": true, "isReadOnly": false,
            "accountCapabilities": {
                "urn:ietf:params:jmap:submission": { "submissionExtensions": { "DSN": [] } },
            },
        }},
        "primaryAccounts": { "urn:ietf:params:jmap:mail": "acc" },
    })))
}

async fn api(
    State(server): Shared,
    headers: HeaderMap,
    Json(request): Json<Value>,
) -> Result<Json<Value>, StatusCode> {
    signed_in(&headers)?;
    let mut server = server.lock().unwrap();
    let mut responses = Vec::new();
    for call in request["methodCalls"].as_array().unwrap() {
        let name = call[0].as_str().unwrap();
        server.calls.push((name.into(), call[1].clone()));
        for (name, args) in server.answer(name, &call[1]) {
            responses.push(json!([name, args, call[2]]));
        }
    }
    Ok(Json(json!({ "methodResponses": responses })))
}

async fn download(
    State(server): Shared,
    headers: HeaderMap,
    Path((_, blob, _)): Path<(String, String, String)>,
) -> Result<Vec<u8>, StatusCode> {
    signed_in(&headers)?;
    let server = server.lock().unwrap();
    let mail = server.mails.get(blob.trim_start_matches("blob-"));
    mail.map(|m| m.raw.clone()).ok_or(StatusCode::NOT_FOUND)
}

async fn upload(
    State(server): Shared,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, StatusCode> {
    signed_in(&headers)?;
    let mut server = server.lock().unwrap();
    let id = format!("upload-{}", server.blobs.len());
    server.blobs.insert(id.clone(), body.to_vec());
    Ok(Json(json!({ "accountId": "acc", "blobId": id })))
}

/// A running server and its state.
pub struct Mock {
    pub url: String,
    state: Arc<Mutex<Server>>,
}

impl Mock {
    pub async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let state = Arc::new(Mutex::new(Server {
            port,
            ..Server::default()
        }));
        let app = Router::new()
            .route("/.well-known/jmap", get(session))
            .route("/api", post(api))
            .route("/download/{account}/{blob}/{name}", get(download))
            .route("/upload/{account}/", post(upload))
            .with_state(state.clone());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self {
            url: format!("http://127.0.0.1:{port}"),
            state,
        }
    }

    pub fn server(&self) -> MutexGuard<'_, Server> {
        self.state.lock().unwrap()
    }
}
