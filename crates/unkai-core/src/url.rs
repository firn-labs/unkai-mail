//! Small URL helpers used by the protocol crates: a guard for
//! credentials, percent-encoding, and safe path segments.
//!
//! These exist to make sure we never accidentally send credentials
//! over an unencrypted transport.  IMAP, SMTP, JMAP, CalDAV and
//! CardDAV all carry HTTP Basic auth (or comparable) headers in the
//! request itself; if the URL turned out to be `http://` instead
//! of `https://` (server misconfig, autoconfig fallback bug, a
//! freshly-typed account where the user dropped the `s`) we'd leak
//! the password in cleartext.  Calling `ensure_https()` before any
//! authenticated request short-circuits with a clear error instead
//! of trusting the URL.

use reqwest::Url;

use crate::UnkaiError;

/// Reject any URL that doesn't carry the `https://` scheme — with a
/// narrow exemption for HTTP loopback (`127.0.0.1`, `[::1]`,
/// `localhost`).
///
/// This is a defence-in-depth guard.  Account discovery and the
/// autoconfig flow already filter out HTTP endpoints, so under
/// normal use this never trips — but a misconfigured Nextcloud
/// instance, a typo in a manually-entered server URL, or a future
/// regression in discovery would otherwise silently put credentials
/// over plaintext HTTP.  Refuse to proceed instead.
///
/// The loopback exemption exists because:
///   * mock servers in `tests/` bind to `http://127.0.0.1:<port>`
///     and the integration tests pass real credentials to them.
///     Loopback never leaves the machine, so cleartext is safe.
///   * Developers running a local Nextcloud instance for testing
///     also commonly do so over plain HTTP on localhost.
pub fn ensure_https(url: &str) -> Result<(), UnkaiError> {
    if url.starts_with("https://") {
        return Ok(());
    }
    if let Some(rest) = url.strip_prefix("http://") {
        // Cheap host extraction — everything up to the first `/`,
        // `?`, `#`, or end of string.  Strip an `userinfo@` prefix
        // and a `:port` suffix on the way through.
        let host_with_port = rest.split(['/', '?', '#']).next().unwrap_or("");
        let host_with_port = host_with_port.rsplit('@').next().unwrap_or(host_with_port);
        // IPv6 literals come bracketed: `[::1]:8080`.
        let host = if let Some(end) = host_with_port.strip_prefix('[') {
            end.split(']').next().unwrap_or("")
        } else {
            host_with_port.split(':').next().unwrap_or("")
        };
        if matches!(host, "127.0.0.1" | "::1" | "localhost") {
            return Ok(());
        }
    }
    // Without the URL, which can hold a login itself.
    Err(UnkaiError::Network(
        "refusing to send credentials over a non-HTTPS URL".into(),
    ))
}

/// The address of a server as the user typed it, ready to be used, logged
/// and saved. HTTPS is assumed, and there is no trailing slash.
///
/// A login in it (`https://name:password@server`) is dropped: user name and
/// password have their own fields, and an address ends up in logs, errors
/// and account IDs.
pub fn typed_server(typed: &str) -> Result<String, UnkaiError> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Err(UnkaiError::Other("server URL must not be empty".into()));
    }
    let invalid = || UnkaiError::Other("the server address is not valid".into());
    let mut url = if typed.contains("://") {
        Url::parse(typed)
    } else {
        Url::parse(&format!("https://{typed}"))
    }
    .map_err(|_| invalid())?;
    ensure_https(url.as_str())?;
    url.set_username("").map_err(|()| invalid())?;
    url.set_password(None).map_err(|()| invalid())?;
    url.set_query(None);
    url.set_fragment(None);
    Ok(url.as_str().trim_end_matches('/').to_string())
}

/// The server in a URL, for errors and the log.  The rest stays out of
/// them: it can hold a login, and DAV paths contain the user name.
pub fn server_of(url: &str) -> String {
    match Url::parse(url) {
        Ok(url) if url.has_host() => url.origin().ascii_serialization(),
        _ => "an invalid address".into(),
    }
}

/// Percent-encode a path segment or query value: everything outside
/// RFC 3986's unreserved characters, so also `/`.
pub fn percent_encode(value: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            other => {
                let _ = write!(&mut out, "%{other:02X}");
            }
        }
    }
    out
}

/// Encode an ID for use as one segment of a URL path.
///
/// `.` and `..` are refused: encoding doesn't change them, and the URL
/// parser resolves them, so the request would go to another endpoint.
/// Slashes are refused too: nginx and others decode `%2F` before they
/// resolve `..`, and no ID we handle contains one.
pub fn path_segment(value: &str) -> Result<String, UnkaiError> {
    if matches!(value, "" | "." | "..") || value.contains(['/', '\\']) {
        return Err(UnkaiError::Other(format!(
            "'{value}' can't be part of a URL path"
        )));
    }
    Ok(percent_encode(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_segment_cannot_leave_its_place() {
        assert_eq!(path_segment("42").unwrap(), "42");
        assert_eq!(path_segment("a?b=#c").unwrap(), "a%3Fb%3D%23c");
        for bad in ["", ".", "..", "../x", "a/b", "..\\x"] {
            assert!(path_segment(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn percent_encode_keeps_only_unreserved() {
        assert_eq!(percent_encode("Café Berlin"), "Caf%C3%A9%20Berlin");
        assert_eq!(percent_encode("a-b_c.d~e"), "a-b_c.d~e");
        assert_eq!(percent_encode("a/b@c+d"), "a%2Fb%40c%2Bd");
    }

    #[test]
    fn a_typed_server_has_no_login() {
        for (typed, server) in [
            (" cloud.example.com/ ", "https://cloud.example.com"),
            ("https://example.com/cloud//", "https://example.com/cloud"),
            (
                "jane:secret@example.com:8443/dav",
                "https://example.com:8443/dav",
            ),
            ("https://jane:s%40cret@example.com", "https://example.com"),
            (
                "https://example.com/dav?key=secret#x",
                "https://example.com/dav",
            ),
            ("http://jane@127.0.0.1:8080", "http://127.0.0.1:8080"),
        ] {
            assert_eq!(typed_server(typed).unwrap(), server);
        }
        for bad in [
            "",
            " ",
            "https://",
            "http://jane:secret@example.com",
            "ftp://jane:secret@x",
        ] {
            let error = typed_server(bad).unwrap_err().to_string();
            assert!(!error.contains("secret"), "{error}");
        }
    }

    #[test]
    fn only_the_server_of_a_url_is_shown() {
        for (url, server) in [
            (
                "https://jane:secret@example.com:8443/dav/calendars/jane/x?key=1",
                "https://example.com:8443",
            ),
            ("/dav/calendars/jane", "an invalid address"),
            ("mailto:jane@example.com", "an invalid address"),
        ] {
            assert_eq!(server_of(url), server);
        }
    }

    #[test]
    fn https_passes() {
        assert!(ensure_https("https://example.com/path").is_ok());
    }

    #[test]
    fn http_loopback_passes() {
        assert!(ensure_https("http://127.0.0.1:8080/path").is_ok());
        assert!(ensure_https("http://localhost:3000/").is_ok());
        assert!(ensure_https("http://[::1]:8080/api").is_ok());
    }

    #[test]
    fn http_public_rejected() {
        let err = ensure_https("http://example.com/path").unwrap_err();
        assert!(format!("{err}").contains("non-HTTPS"));
    }

    #[test]
    fn http_userinfo_does_not_spoof_loopback() {
        // `userinfo@host` — the userinfo is `127.0.0.1`, host is
        // `evil.com`.  Must reject.
        assert!(ensure_https("http://127.0.0.1@evil.com/path").is_err());
    }

    #[test]
    fn other_schemes_rejected() {
        assert!(ensure_https("ftp://example.com").is_err());
        assert!(ensure_https("ws://example.com").is_err());
        assert!(ensure_https("file:///etc/passwd").is_err());
    }

    #[test]
    fn empty_rejected() {
        assert!(ensure_https("").is_err());
    }
}
