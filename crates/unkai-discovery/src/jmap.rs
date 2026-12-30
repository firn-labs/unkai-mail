//! Finding the JMAP server of an email address (RFC 8620, 2.2).

use std::time::Duration;

use reqwest::{Client, StatusCode, Url};
use serde::{Deserialize, Serialize};
use tracing::debug;
use unkai_core::http::{client_builder, describe};

use crate::{DiscoveryError, domain_of, presets, srv};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct JmapServer {
    /// Without a path, as `https://jmap.example.com`.
    pub url: String,
    /// The user has to agree before this server is used, see
    /// [`crate::DiscoveredAccount::confirm`].
    pub confirm: bool,
}

/// Look for a JMAP server: in our own list, in DNS, then on the mail
/// domain and on `mail_host`, the IMAP server if it is known already.
/// Small servers often run both and have no DNS record for it.
pub async fn discover(email: &str, mail_host: Option<&str>) -> Result<JmapServer, DiscoveryError> {
    let domain = domain_of(email)?;
    if let Some(url) = presets::for_domain(&domain).and_then(|preset| preset.jmap_url) {
        return Ok(JmapServer {
            url,
            confirm: false,
        });
    }
    match srv::jmap(&domain).await {
        Ok(server) => {
            return Ok(JmapServer {
                confirm: !srv::is_inside(&server.host, &domain),
                url: match server.port {
                    443 => format!("https://{}", server.host),
                    port => format!("https://{}:{port}", server.host),
                },
            });
        }
        Err(e) => debug!("no JMAP server in DNS for '{domain}': {e}"),
    }

    let client = client_builder(&[])
        .timeout(Duration::from_secs(5))
        .build()
        .map_err(|e| DiscoveryError::Network(format!("build http client: {e}")))?;
    let ask = async |host: Option<String>| probe(&client, server_url(&host?)?).await;
    // At the same time: a host that doesn't answer takes the whole timeout.
    let mail_host = mail_host.map(|host| host.trim().to_lowercase());
    let (at_domain, at_mail_host) = tokio::join!(ask(Some(domain)), ask(mail_host));
    // The certificate shows that this is the host the user named, so it may
    // also name another one.
    at_domain
        .or(at_mail_host)
        .map(|url| JmapServer {
            url,
            confirm: false,
        })
        .ok_or(DiscoveryError::NotFound)
}

/// `None` if `host` is more than a name: it is what the user typed.
fn server_url(host: &str) -> Option<Url> {
    let url = Url::parse(&format!("https://{host}/")).ok()?;
    (url.host_str() == Some(host)).then_some(url)
}

/// The address of the JMAP server that `server` runs or refers to.
///
/// Asks without a login, so a JMAP server has to refuse.  Any other answer
/// comes from a website that shows something for every address.
async fn probe(client: &Client, server: Url) -> Option<String> {
    let url = server.join("/.well-known/jmap").ok()?;
    match client.get(url).send().await {
        Ok(answer) if answer.status() == StatusCode::UNAUTHORIZED => {
            Some(answer.url().origin().ascii_serialization())
        }
        Ok(answer) => {
            debug!("no JMAP server at {server}: HTTP {}", answer.status());
            None
        }
        Err(e) => {
            debug!("no JMAP server at {server}: {}", describe(&e));
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Answers every request with this status and header.
    async fn serve(status: &str, header: &str) -> Url {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let answer = format!(
            "HTTP/1.1 {status}\r\n{header}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
        );
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let _ = socket.read(&mut [0; 4096]).await;
                let _ = socket.write_all(answer.as_bytes()).await;
            }
        });
        url.parse().unwrap()
    }

    #[tokio::test]
    async fn a_server_that_wants_a_login_is_found() {
        let client = client_builder(&[]).build().unwrap();
        let server = serve("401 Unauthorized", "www-authenticate: Basic").await;
        let origin = server.origin().ascii_serialization();
        assert_eq!(probe(&client, server).await, Some(origin.clone()));

        // The address it refers to is the one that gets the password.
        let referring = serve("302 Found", &format!("location: {origin}/session")).await;
        assert_eq!(probe(&client, referring).await, Some(origin));

        for status in ["200 OK", "404 Not Found"] {
            let website = serve(status, "content-type: text/html").await;
            assert_eq!(probe(&client, website).await, None);
        }
    }

    #[test]
    fn only_a_plain_name_is_asked() {
        assert!(server_url("mail.example.com").is_some());
        for bad in [
            "",
            "example.com/x",
            "me@example.com",
            "example.com:81",
            "a b",
        ] {
            assert!(server_url(bad).is_none(), "{bad:?}");
        }
    }

    /// Asks the real DNS: `cargo test -p unkai-discovery -- --ignored`.
    #[tokio::test]
    #[ignore = "needs the internet"]
    async fn finds_a_published_server() {
        let server = srv::jmap("fastmail.com").await.expect("a record");
        assert_eq!(
            (server.host.as_str(), server.port),
            ("api.fastmail.com", 443)
        );
    }
}
