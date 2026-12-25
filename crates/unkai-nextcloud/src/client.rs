//! HTTP client for Nextcloud. Signed-in calls go through
//! [`crate::session::Session`]; only the login uses the client directly.

use reqwest::Client;
use std::sync::Arc;
use std::time::Duration;

use unkai_core::UnkaiError;
use unkai_core::models::TrustedCert;
use unkai_core::tls::build_client_config;
use unkai_core::url::ensure_https;

/// Build the HTTP client for requests to `url`.
///
/// Fails if `url` isn't HTTPS: every request carries the app password or
/// a login token. Taking the URL here means no endpoint can forget it.
///
/// `trusted_certs` is the per-account pre-trusted self-signed list.
/// Empty for the common public-CA case; populated for self-hosted NC
/// servers whose cert isn't in webpki-roots.  We plug it into the
/// shared rustls verifier (`unkai_core::tls::build_client_config`)
/// so the same fingerprint-fallback path that handles IMAP/SMTP
/// trust extends to NC HTTPS traffic.
pub fn build(url: &str, trusted_certs: &[TrustedCert]) -> Result<Client, UnkaiError> {
    ensure_https(url)?;
    // `use_preconfigured_tls` accepts the rustls config directly.
    // Unwrap the `Arc` because `use_preconfigured_tls` takes
    // `Any + Send + Sync` (it stashes the value internally) and
    // unwrap-or-clone is cheap when nothing else holds the Arc.
    let rustls_config = Arc::unwrap_or_clone(build_client_config(trusted_certs));
    Client::builder()
        // Timeouts kept generous — Login Flow v2 polling is short but
        // some self-hosted Nextclouds answer slowly on cold starts.
        .timeout(Duration::from_secs(30))
        .connect_timeout(Duration::from_secs(10))
        .user_agent(concat!("Unkai Mail/", env!("CARGO_PKG_VERSION")))
        .use_preconfigured_tls(rustls_config)
        .build()
        .map_err(|e| UnkaiError::Network(format!("failed to build HTTP client: {e}")))
}

/// Strip a trailing `/` from a server URL so our `format!("{base}/foo")`
/// concatenations never produce `//foo`.
pub fn normalize_server_url(url: &str) -> String {
    url.trim_end_matches('/').to_string()
}

/// Start of an error page, short enough for a message to the user.
pub(crate) fn error_excerpt(body: &str) -> String {
    const MAX_CHARS: usize = 240;
    let body = body.trim();
    match body.char_indices().nth(MAX_CHARS) {
        Some((end, _)) => format!("{}…", &body[..end]),
        None => body.to_string(),
    }
}

/// Use HTTPS for a URL the server named if we reached it over HTTPS.
///
/// Behind a proxy Nextcloud often believes it is served over HTTP and
/// says so in its answers. A URL with a port stays as it is, because the
/// port would be wrong for HTTPS.
pub(crate) fn keep_https(url: String, reached_at: &str) -> String {
    match url.strip_prefix("http://") {
        Some(rest)
            if reached_at.starts_with("https://")
                && !rest.split('/').next().unwrap_or_default().contains(':') =>
        {
            format!("https://{rest}")
        }
        _ => url,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_plain_http() {
        assert!(build("http://cloud.example.com", &[]).is_err());
        assert!(build("https://cloud.example.com", &[]).is_ok());
    }

    #[test]
    fn excerpt_cuts_between_characters() {
        let page = format!("{}ü{}", "a".repeat(239), "b".repeat(50));
        assert_eq!(error_excerpt(&page), format!("{}ü…", "a".repeat(239)));
        assert_eq!(error_excerpt(" short "), "short");
    }

    #[test]
    fn keeps_https_behind_a_proxy() {
        let secure = "https://cloud.example.com/poll";
        let fix = |url: &str, at: &str| keep_https(url.to_string(), at);
        assert_eq!(
            fix("http://cloud.example.com/nc", secure),
            "https://cloud.example.com/nc"
        );
        assert_eq!(
            fix("http://cloud.example.com:8080", secure),
            "http://cloud.example.com:8080"
        );
        assert_eq!(
            fix("http://127.0.0.1", "http://127.0.0.1"),
            "http://127.0.0.1"
        );
    }
}
