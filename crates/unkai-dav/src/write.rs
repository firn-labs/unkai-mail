//! Names and results of resources we write.

use reqwest::Response;
use reqwest::header::ETAG;

use crate::DavService;

/// Result of a successful create / update: the canonical href and the
/// new etag, both ready to drop into the local cache row.
#[derive(Debug, Clone)]
pub struct WriteOutcome {
    pub href: String,
    pub etag: String,
}

/// URL for a new resource: `{collection}/{uid}.ics` or `.vcf`. Servers
/// let the client choose, so no request is needed to learn it.
pub fn resource_url(service: DavService, collection_url: &str, uid: &str) -> String {
    format!(
        "{}/{}.{}",
        collection_url.trim_end_matches('/'),
        uid_to_filename(uid),
        service.file_extension()
    )
}

/// UIDs are mostly UUID-shaped already. This covers the odd ones with
/// spaces or slashes, which would get a 400 back.
fn uid_to_filename(uid: &str) -> String {
    uid.chars()
        .map(|c| match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '_' | '.' => c,
            _ => '_',
        })
        .collect()
}

/// The etag of an answer without its quotes, as the cache stores it.
pub fn read_etag(resp: &Response) -> Option<String> {
    resp.headers()
        .get(ETAG)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim_matches('"').to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resource_url_joins_safely() {
        for collection in ["https://x/dav/c/", "https://x/dav/c"] {
            assert_eq!(
                resource_url(DavService::CalDav, collection, "abc-123"),
                "https://x/dav/c/abc-123.ics"
            );
            assert_eq!(
                resource_url(DavService::CardDav, collection, "abc-123"),
                "https://x/dav/c/abc-123.vcf"
            );
        }
    }

    #[test]
    fn uid_to_filename_strips_path_chars() {
        assert_eq!(uid_to_filename("a/b c"), "a_b_c");
        assert_eq!(uid_to_filename("urn:uuid:1234"), "urn_uuid_1234");
    }
}
