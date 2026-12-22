//! Incremental sync of one CardDAV addressbook. The protocol is in
//! `unkai_dav::sync`; this module turns the bodies into contacts.

use serde::{Deserialize, Serialize};

use unkai_core::UnkaiError;
use unkai_core::models::TrustedCert;

use unkai_dav::DavService;
use unkai_dav::sync::{Resource, sync_collection};

use crate::vcard::{ParsedVcard, VcardAddress, VcardEmail, VcardPhone, parse_vcard};

/// One contact resource as seen on the server, with all the bookkeeping
/// the local cache needs: where it lives (`href`), what version it is
/// (`etag`), and the parsed vCard fields.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawContact {
    pub href: String,
    pub etag: String,
    pub vcard_uid: String,
    pub display_name: String,
    /// Email addresses paired with the vCard `EMAIL;TYPE=…` kind.
    pub emails: Vec<VcardEmail>,
    /// Phone numbers paired with the vCard `TEL;TYPE=…` kind hint.
    pub phones: Vec<VcardPhone>,
    pub organization: Option<String>,
    pub photo_mime: Option<String>,
    pub photo_data: Option<Vec<u8>>,
    /// Job title (vCard `TITLE`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Birthday (vCard `BDAY`) as the literal vCard text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub birthday: Option<String>,
    /// Free-form note (vCard `NOTE`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Postal addresses (vCard `ADR`). Carries the original "home"/
    /// "work"/"other" hint so the UI can group them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub addresses: Vec<VcardAddress>,
    /// Personal/work URLs (vCard `URL`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub urls: Vec<String>,
    /// Raw vCard text — kept so we can re-parse without re-syncing
    /// if the model evolves later.
    pub vcard_raw: String,
    /// vCard `KIND` (RFC 6350 §6.1.4) — `"group"` for a contact
    /// group / mailing list, empty for individuals.  Forwarded
    /// to the cache so the IPC layer can split groups out from
    /// regular contacts (#133, #113).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub kind: String,
    /// `MEMBER` URIs for `KIND:group` cards.  Preserved verbatim
    /// so the resolver can match `urn:uuid:<uid>` references
    /// against other vCards.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub member_uids: Vec<String>,
    /// `CATEGORIES` tag list (RFC 6350 §6.7.1).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<String>,
    /// `KEY:` values from the vCard, exactly as parsed.  Each entry
    /// is a `data:application/pgp-keys;base64,...` URI or a raw URL
    /// -- the carddav crate doesn't decode them itself.  The Tauri
    /// layer feeds these to `unkai_crypto::parse_public_key` when
    /// auto-importing recipient PGP keys after a sync (#57).  Empty
    /// for the vast majority of contacts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<String>,
}

/// Result of one sync round: what to upsert, what to delete, and the
/// new sync token to persist for next time. `deleted` holds full hrefs
/// (matching `RawContact::href`) since that's how the server identifies
/// them in the response.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncDelta {
    pub upserts: Vec<RawContact>,
    pub deleted_hrefs: Vec<String>,
    pub new_sync_token: Option<String>,
    /// See `unkai_dav::sync::CollectionChanges::unsupported`.
    #[serde(default)]
    pub unsupported: bool,
}

/// Sync a single addressbook.
///
/// Pass `prev_sync_token = None` (or an empty string) for the initial
/// pull. The returned `new_sync_token` should be persisted by the
/// caller so the next call can be incremental.
pub async fn sync_addressbook(
    addressbook_url: &str,
    username: &str,
    app_password: &str,
    prev_sync_token: Option<&str>,
    trusted_certs: &[TrustedCert],
) -> Result<SyncDelta, UnkaiError> {
    let changes = sync_collection(
        DavService::CardDav,
        addressbook_url,
        username,
        app_password,
        prev_sync_token,
        trusted_certs,
    )
    .await?;
    Ok(SyncDelta {
        upserts: changes.changed.into_iter().filter_map(to_contact).collect(),
        deleted_hrefs: changes.deleted_hrefs,
        new_sync_token: changes.new_sync_token,
        unsupported: changes.unsupported,
    })
}

/// `None` for vCards that don't parse: one weird record shouldn't fail
/// the entire sync.
fn to_contact(resource: Resource) -> Option<RawContact> {
    let parsed: ParsedVcard = match parse_vcard(&resource.data) {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!("Skipping unparseable vCard at {}: {e}", resource.href);
            return None;
        }
    };
    Some(RawContact {
        href: resource.href,
        etag: resource.etag,
        vcard_uid: parsed.uid,
        display_name: parsed.display_name,
        emails: parsed.emails,
        phones: parsed.phones,
        organization: parsed.organization,
        photo_mime: parsed.photo_mime,
        photo_data: parsed.photo_data,
        title: parsed.title,
        birthday: parsed.birthday,
        note: parsed.note,
        addresses: parsed.addresses,
        urls: parsed.urls,
        vcard_raw: resource.data,
        kind: parsed.kind,
        member_uids: parsed.members,
        categories: parsed.categories,
        keys: parsed.keys,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use unkai_dav::sync::parse_multiget;

    fn contacts(xml: &str) -> Vec<RawContact> {
        parse_multiget(DavService::CardDav, xml, "https://cloud.example.com")
            .unwrap()
            .into_iter()
            .filter_map(to_contact)
            .collect()
    }

    /// Regression for #479 — the exact response shape sabre/Nextcloud
    /// emits: compact XML (no pretty-printing), etags wrapped in
    /// `&quot;` entities, and every CRLF line ending of the vCard body
    /// encoded as a `&#13;` character reference followed by a literal
    /// LF. quick-xml ≥0.37 delivers those references as separate
    /// `GeneralRef` events; dropping them (plus reader-level text
    /// trimming) used to strip every line break, making every vCard
    /// unparseable — the sync then cached zero contacts while still
    /// storing the sync token.
    #[test]
    fn parses_multiget_with_char_ref_line_endings() {
        let xml = "<?xml version=\"1.0\"?>\n\
            <d:multistatus xmlns:d=\"DAV:\" xmlns:s=\"http://sabredav.org/ns\" xmlns:card=\"urn:ietf:params:xml:ns:carddav\">\
            <d:response><d:href>/remote.php/dav/addressbooks/users/alex/contacts/AAAA-1111.vcf</d:href>\
            <d:propstat><d:prop><d:getetag>&quot;etag-1&quot;</d:getetag>\
            <card:address-data>BEGIN:VCARD&#13;\nVERSION:3.0&#13;\nN:Morgan;Alex;;;&#13;\nFN:Alex Morgan&#13;\nEMAIL;type=INTERNET;type=WORK;type=pref:alex.morgan@example.com&#13;\nUID:aaaa-1111&#13;\nEND:VCARD&#13;\n</card:address-data>\
            </d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>\
            </d:multistatus>";

        let contacts = contacts(xml);
        assert_eq!(
            contacts.len(),
            1,
            "the vCard must survive entity-ref line endings"
        );
        let c = &contacts[0];
        assert_eq!(c.vcard_uid, "aaaa-1111");
        assert_eq!(c.display_name, "Alex Morgan");
        assert_eq!(c.emails.len(), 1);
        assert_eq!(c.emails[0].value, "alex.morgan@example.com");
        assert_eq!(
            c.etag, "etag-1",
            "etag quotes arrive as &quot; and must be stripped"
        );
        assert!(
            c.vcard_raw.contains("BEGIN:VCARD\r\nVERSION:3.0"),
            "raw vCard must keep real CRLF line endings, got: {:?}",
            &c.vcard_raw[..40.min(c.vcard_raw.len())]
        );
    }

    /// Folded vCard lines (RFC 6350 §3.2: CRLF + single space marks a
    /// continuation) must survive extraction byte-for-byte — base64
    /// `PHOTO`/`KEY` payloads span dozens of folded lines and any lost
    /// continuation space corrupts them.
    #[test]
    fn multiget_preserves_folded_lines() {
        let xml = "<?xml version=\"1.0\"?>\n\
            <d:multistatus xmlns:d=\"DAV:\" xmlns:card=\"urn:ietf:params:xml:ns:carddav\">\
            <d:response><d:href>/dav/ab/x.vcf</d:href>\
            <d:propstat><d:prop><d:getetag>&quot;e&quot;</d:getetag>\
            <card:address-data>BEGIN:VCARD&#13;\nVERSION:3.0&#13;\nFN:Jane Smith&#13;\nUID:x&#13;\nNOTE:first half&#13;\n second half&#13;\nEND:VCARD&#13;\n</card:address-data>\
            </d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>\
            </d:multistatus>";

        let contacts = contacts(xml);
        assert_eq!(contacts.len(), 1);
        assert!(
            contacts[0].vcard_raw.contains("first half\r\n second half"),
            "the continuation line's leading space must survive, got: {:?}",
            contacts[0].vcard_raw
        );
    }
}
