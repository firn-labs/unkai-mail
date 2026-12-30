//! The base of every HTTP client: certificate check, redirects, user agent.

use std::sync::Arc;

use reqwest::redirect::{Attempt, Policy};
use reqwest::{Client, ClientBuilder, Response};

use crate::error::UnkaiError;
use crate::models::TrustedCert;
use crate::tls::build_client_config;
use crate::url::ensure_https;

const MAX_REDIRECTS: usize = 10;

/// Start here for every HTTP client, then set the timeouts.
///
/// `trusted` are the certificates the user accepted for this account.
/// Pass none for servers that don't belong to an account.
///
/// Redirects are only followed to HTTPS. reqwest's own policy also follows
/// them to HTTP, and it keeps the password if host and port stay the same.
pub fn client_builder(trusted: &[TrustedCert]) -> ClientBuilder {
    Client::builder()
        .user_agent(concat!("Unkai Mail/", env!("CARGO_PKG_VERSION")))
        .use_preconfigured_tls(Arc::unwrap_or_clone(build_client_config(trusted)))
        .redirect(Policy::custom(|attempt: Attempt| {
            let previous = attempt.previous();
            if previous.len() > MAX_REDIRECTS {
                attempt.error("too many redirects")
            } else if may_redirect(previous.last().map(|u| u.as_str()), attempt.url().as_str()) {
                attempt.follow()
            } else {
                // Without the address: these errors are logged, and it can
                // contain what the user looked for.
                attempt.error("the server redirects to an unencrypted address")
            }
        }))
}

/// HTTP is fine between local test servers, but nobody on the internet
/// gets to send us to a local port.
fn may_redirect(from: Option<&str>, to: &str) -> bool {
    to.starts_with("https://")
        || (from.is_some_and(|from| from.starts_with("http://")) && ensure_https(to).is_ok())
}

/// An error with its causes.  reqwest's own text only says that the request
/// failed, not that the name is unknown or the certificate isn't trusted.
///
/// The URL is left out: errors are logged, and it can hold a key, a name or
/// what the user looked for.
pub fn describe(error: reqwest::Error) -> String {
    let error = error.without_url();
    let mut text = error.to_string();
    let mut source = std::error::Error::source(&error);
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

/// The error for a request that failed. `what` names it to the user.
///
/// The UI finds out from the causes that a certificate isn't trusted.
///
/// Not for an answer that can't be parsed: that cause can quote the answer,
/// which after a login holds the app password.
pub fn network_error(what: &str, error: reqwest::Error) -> UnkaiError {
    UnkaiError::Network(format!("{what}: {}", describe(error)))
}

/// The body of an answer, or `None` if it is larger than `max` bytes.
pub async fn read_body(
    mut response: Response,
    max: u64,
) -> Result<Option<Vec<u8>>, reqwest::Error> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if (body.len() + chunk.len()) as u64 > max {
            return Ok(None);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Some(body))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Answers every request with `response`.
    async fn serve(response: String) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let _ = socket.read(&mut [0; 4096]).await;
                let _ = socket.write_all(response.as_bytes()).await;
            }
        });
        url
    }

    fn redirect_to(url: &str) -> String {
        format!(
            "HTTP/1.1 302 Found\r\nlocation: {url}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
        )
    }

    async fn get(url: &str) -> Result<Response, reqwest::Error> {
        client_builder(&[]).build().unwrap().get(url).send().await
    }

    #[test]
    fn a_redirect_never_leaves_https() {
        let https = Some("https://cloud.example.com/a");
        assert!(may_redirect(https, "https://other.example.com/b"));
        assert!(!may_redirect(https, "http://cloud.example.com/a"));
        assert!(!may_redirect(https, "http://127.0.0.1:631/"));
        let local = Some("http://127.0.0.1:1234/a");
        assert!(may_redirect(local, "http://127.0.0.1:1234/b"));
        assert!(!may_redirect(local, "http://example.com/"));
    }

    #[tokio::test]
    async fn the_client_refuses_an_unencrypted_redirect() {
        let url = serve(redirect_to("http://example.invalid/secret")).await;
        let error = get(&url).await.unwrap_err();
        assert!(error.is_redirect(), "{error:?}");
    }

    #[tokio::test]
    async fn redirects_are_followed_but_not_forever() {
        let target =
            serve("HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok".into())
                .await;
        let url = serve(redirect_to(&target)).await;
        assert_eq!(get(&url).await.unwrap().text().await.unwrap(), "ok");

        let endless = serve(redirect_to("/")).await;
        assert!(get(&endless).await.unwrap_err().is_redirect());
    }

    #[tokio::test]
    async fn the_description_names_the_cause() {
        let url = serve(redirect_to("http://example.invalid/secret")).await;
        let error = get(&url).await.unwrap_err();
        assert!(!error.to_string().contains("unencrypted"));
        let description = describe(error);
        assert!(description.contains("unencrypted"), "{description}");
        assert!(!description.contains(&url), "{description}");
    }

    #[tokio::test]
    async fn a_body_over_the_limit_is_not_read() {
        let url =
            serve("HTTP/1.1 200 OK\r\ncontent-length: 5\r\nconnection: close\r\n\r\nhello".into())
                .await;
        let read = async |max| read_body(get(&url).await.unwrap(), max).await.unwrap();
        assert_eq!(read(5).await.as_deref(), Some(b"hello".as_slice()));
        assert_eq!(read(4).await, None);
    }
}
