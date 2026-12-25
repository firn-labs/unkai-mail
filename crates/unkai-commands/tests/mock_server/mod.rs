//! A tiny HTTP server for tests against a fake Nextcloud.

use std::sync::Arc;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use unkai_core::models::NextcloudAccount;

// Every test file compiles this module and not all use every field.
#[allow(dead_code)]
pub struct Request {
    pub method: String,
    pub path: String,
    /// The `Authorization` header.
    pub login: String,
    /// The `If-Match` header.
    pub if_match: String,
    pub body: String,
}

/// Status and body.
pub type Answer = (u16, String);

/// Start a server that answers with `answer`. Returns its origin.
pub async fn start(answer: impl Fn(&Request) -> Answer + Send + Sync + 'static) -> String {
    let answer = Arc::new(answer);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let answer = answer.clone();
            tokio::spawn(async move { serve(stream, &*answer).await });
        }
    });
    format!("http://127.0.0.1:{port}")
}

async fn serve(mut stream: TcpStream, answer: &(impl Fn(&Request) -> Answer + Send + Sync)) {
    let mut raw = Vec::new();
    let mut chunk = [0u8; 4096];
    let (head, body) = loop {
        let n = stream.read(&mut chunk).await.unwrap_or(0);
        if n == 0 {
            return;
        }
        raw.extend_from_slice(&chunk[..n]);
        let text = String::from_utf8_lossy(&raw).into_owned();
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let length = header(head, "content-length").parse().unwrap_or(0);
            if body.len() >= length {
                break (head.to_string(), body.to_string());
            }
        }
    };
    let mut words = head.split_whitespace().map(str::to_string);
    let (status, body) = answer(&Request {
        method: words.next().unwrap(),
        path: words.next().unwrap(),
        login: header(&head, "authorization"),
        if_match: header(&head, "if-match"),
        body,
    });
    let reply = format!(
        "HTTP/1.1 {status} X\r\nETag: \"new\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(reply.as_bytes()).await;
}

fn header(head: &str, name: &str) -> String {
    head.lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.trim().to_string())
        .unwrap_or_default()
}

pub fn multistatus(responses: &str) -> String {
    format!(
        r#"<?xml version="1.0"?><d:multistatus xmlns:d="DAV:" xmlns:cal="urn:ietf:params:xml:ns:caldav" xmlns:card="urn:ietf:params:xml:ns:carddav">{responses}</d:multistatus>"#
    )
}

pub fn response(href: &str, props: &str) -> String {
    format!(
        "<d:response><d:href>{href}</d:href><d:propstat><d:prop>{props}</d:prop>\
         <d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"
    )
}

/// An account right after the login, before the user ID is known.
pub fn account(server_url: String, login: &str) -> NextcloudAccount {
    NextcloudAccount {
        id: "nc1".into(),
        server_url,
        username: login.into(),
        user_id: None,
        display_name: None,
        capabilities: None,
        trusted_certs: Vec::new(),
        kind: Default::default(),
        carddav_home: None,
        caldav_home: None,
    }
}
