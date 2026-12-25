//! CardDAV contacts, groups, categories, and mailing lists.
//!
//! Mirrors `ui/src/lib/api/contacts.ts`.

use std::collections::{HashMap, HashSet};

use serde::Deserialize;
use serde::Serialize;
use unkai_carddav::Addressbook;
use unkai_carddav::ParsedVcard;
use unkai_carddav::RawContact;
use unkai_carddav::build_vcard;
use unkai_carddav::delete_contact as carddav_delete_contact;
use unkai_carddav::list_addressbooks;
use unkai_carddav::sync_addressbook;
use unkai_carddav::update_contact as carddav_update_contact;
use unkai_core::UnkaiError;
use unkai_core::models::Contact;
use unkai_core::models::NextcloudAccount;
use unkai_store::Cache;
use unkai_store::cache::ContactRow;
use unkai_store::cache::ContactServerHandle;
use unkai_store::cache::PgpKeySource;
use unkai_store::cache::PgpPublicKeyRow;
use unkai_store::cache::SmimeCertRow;
use unkai_store::cache::SmimeCertSource;
use unkai_store::credentials;

use crate::nextcloud::list_nextcloud_groups;
use crate::server_answers;
use crate::support::{
    LOCAL_ADDRESSBOOK_NAME, SyncStatus, dav_create_contact_for, load_dav_account,
    load_nextcloud_account,
};

// ── CardDAV contacts ────────────────────────────────────────────
//
// Contact sync is driven from a single entry point: the UI calls
// `sync_nextcloud_contacts(nc_id)` (a "Sync now" button in settings,
// or a background tick after login). That command walks the user's
// addressbooks, runs one incremental sync per book via sync-collection
// REPORT, and applies each delta to the local cache transactionally.
//
// The UI never sees hrefs, etags, or sync tokens — it reads fully
// hydrated `Contact` records from the cache via `get_contacts` (list
// view) and `search_contacts` (autocomplete).

/// Summary returned to the UI after a contacts sync run.
///
/// Per-addressbook counts let the UI say something more useful than
/// "done" — e.g. "Contacts: 12 new, 1 removed". `errors` carries the
/// list of addressbooks that failed so the overall sync doesn't look
/// green when one book silently fell over.
#[derive(Debug, Clone, Serialize)]
pub struct SyncContactsReport {
    pub nc_account_id: String,
    pub books_synced: u32,
    pub upserted: u32,
    pub deleted: u32,
    pub errors: Vec<String>,
}

/// Pull the latest contacts from a Nextcloud account.
///
/// Two-step: list addressbooks (PROPFIND on the user's home), then
/// run an incremental sync-collection REPORT against each. Each
/// addressbook's delta is committed to the local cache in its own
/// transaction, so a failure on book N+1 doesn't roll back book N.
/// Per-book errors are logged and accumulated into the report rather
/// than aborting the whole run.
///
/// `ask_again` is for a refresh by hand: it repeats what the server
/// refused lately, see `server_answers` (#683). That includes the
/// members of groups, which the UI loads after this sync.
pub async fn sync_nextcloud_contacts(
    nc_id: String,
    ask_again: bool,
    cache: &Cache,
) -> Result<SyncContactsReport, UnkaiError> {
    let account = load_dav_account(cache, &nc_id).await?;

    let mut report = SyncContactsReport {
        nc_account_id: nc_id.clone(),
        books_synced: 0,
        upserted: 0,
        deleted: 0,
        errors: Vec::new(),
    };

    // A local-only source has nothing to sync with (#413) — the
    // cache *is* the source of truth. Empty report, no error.
    if account.is_local() {
        return Ok(report);
    }
    let app_password = credentials::get_nextcloud_password(&nc_id)?;
    server_answers::forget_if(ask_again, cache, &nc_id);

    let books = list_addressbooks(
        &account.carddav_home_url(),
        &account.username,
        &app_password,
        &account.trusted_certs,
    )
    .await?;
    tracing::info!(
        "CardDAV: {} addressbook(s) to sync for {}",
        books.len(),
        nc_id
    );

    for book in books {
        match sync_addressbook_of(&account, &app_password, &book, cache).await {
            Ok((upserted, deleted)) => {
                report.books_synced += 1;
                report.upserted += upserted;
                report.deleted += deleted;
            }
            Err(e) => {
                tracing::warn!("CardDAV sync failed for book '{}': {e}", book.name);
                report.errors.push(format!("{}: {e}", book.name));
            }
        }
    }

    Ok(report)
}

/// Bring one address book in the cache up to date. Returns how many
/// contacts are new or changed, and how many are gone.
pub async fn sync_addressbook_of(
    account: &NextcloudAccount,
    app_password: &str,
    book: &Addressbook,
    cache: &Cache,
) -> Result<(u32, u32), UnkaiError> {
    let nc_id = account.id.as_str();
    if server_answers::sync_unsupported(cache, nc_id, &book.path) {
        return Ok((0, 0));
    }
    // Prior token (if any) makes the REPORT incremental; missing
    // state means first sync and the CardDAV layer handles that.
    let mut prev_token = cache
        .get_addressbook_sync_state(nc_id, &book.name)
        .ok()
        .flatten()
        .and_then(|s| s.sync_token);

    // Self-heal a poisoned bookmark (#479): a stored sync token
    // next to an *empty* book means some earlier sync persisted
    // its token without its rows (e.g. every fetched body failed
    // to parse). Incremental sync would then report "no changes"
    // forever and the book could never fill. Dropping the token
    // re-runs the full initial pull; for a genuinely empty book
    // on the server that full pull is a no-op, so the reset is
    // always safe.
    if prev_token.is_some()
        && cache
            .count_contacts_in_addressbook(nc_id, &book.name)
            .unwrap_or(0)
            == 0
    {
        tracing::warn!(
            "Addressbook '{}' has a sync token but no cached contacts — \
             discarding the token and re-running a full sync",
            book.name
        );
        prev_token = None;
    }

    let mut delta = sync_addressbook(
        &book.path,
        &account.username,
        app_password,
        prev_token.as_deref(),
        &account.trusted_certs,
    )
    .await?;
    server_answers::note_sync(cache, nc_id, &book.path, delta.unsupported);
    delta.add_missing(|| cache.contact_hrefs(nc_id, &book.name))?;

    let upserts: Vec<ContactRow> = delta.upserts.iter().map(raw_contact_to_row).collect();
    cache.apply_contact_delta(
        nc_id,
        &book.name,
        book.display_name.as_deref(),
        &upserts,
        &delta.deleted_hrefs,
        delta.new_sync_token.as_deref(),
        book.ctag.as_deref(),
    )?;

    // Auto-import OpenPGP keys carried by `KEY:` properties on the
    // freshly-synced vCards into the recipient-key cache (#57, #339).
    // Best-effort — a malformed key on one contact shouldn't fail the
    // whole sync; we log and continue per-contact.
    auto_import_pgp_keys(cache, &delta.upserts);
    // Same pass for X.509 certs on those `KEY:` properties → the
    // S/MIME recipient-cert cache (#338).  The two importers split
    // the same `KEY:` values by media type, so a contact carrying
    // both a PGP key and an S/MIME cert lands in both caches.
    auto_import_smime_certs(cache, &delta.upserts);

    Ok((upserts.len() as u32, delta.deleted_hrefs.len() as u32))
}

/// Walk freshly-synced vCards, pull out any `KEY:` values, and upsert
/// them into the recipient-key cache (#57).
///
/// Supported source forms:
///   - `data:application/pgp-keys;base64,…` (Autocrypt + the form
///     Nextcloud Contacts emits).
///   - Inline ASCII-armored key (rare but legal; some MUAs emit it).
///   - Plain `https://…` URL: skipped here — we don't fetch keys
///     out-of-band; a future PR can add keyserver lookup behind a
///     user-visible toggle.
///
/// Each successfully-parsed key round-trips through
/// `unkai_crypto::parse_public_key` for self-signature validation
/// before it lands in the cache.  Bogus blobs are logged and dropped
/// — better to skip one contact's key than to refuse to sync the
/// whole addressbook.
pub fn auto_import_pgp_keys(cache: &Cache, raw_contacts: &[RawContact]) {
    use base64::Engine;

    for contact in raw_contacts {
        if contact.keys.is_empty() {
            continue;
        }
        let primary_email = contact.emails.first().map(|e| e.value.clone());
        for raw_key in &contact.keys {
            let armored = match decode_vcard_key_value(raw_key) {
                Some(bytes) => bytes,
                None => continue,
            };
            let parsed = match unkai_crypto::parse_public_key(&armored) {
                Ok(p) => p,
                Err(e) => {
                    tracing::warn!(
                        "Skipping unparseable PGP key on vCard {}: {e}",
                        contact.vcard_uid
                    );
                    continue;
                }
            };
            let row = PgpPublicKeyRow {
                fingerprint: parsed.fingerprint(),
                email: primary_email.clone(),
                armored_key: String::from_utf8(armored.clone()).unwrap_or_else(|_| {
                    // The key parsed but came in as binary — re-armor it
                    // through the standard form so the cache always
                    // stores ASCII.  Fall back to base64 of the raw
                    // bytes if even that fails; the lookup is by
                    // fingerprint so the armor is purely for export.
                    base64::engine::general_purpose::STANDARD.encode(&armored)
                }),
                source: PgpKeySource::Vcard,
                added_at: chrono::Utc::now().timestamp(),
            };
            if let Err(e) = cache.upsert_pgp_public_key(&row) {
                tracing::warn!(
                    "Failed to cache PGP key fp={} for vCard {}: {e}",
                    row.fingerprint,
                    contact.vcard_uid
                );
            }
        }
    }
}

/// Walk freshly-synced vCards, pull out any X.509 certificates carried
/// by `KEY:` properties, and upsert them into the recipient-cert cache
/// (#338 — the S/MIME counterpart to [`auto_import_pgp_keys`]).
///
/// The same `KEY:` property holds both stacks' material;
/// [`decode_vcard_smime_cert_value`] selects only the X.509 entries by
/// their data-URI media type (`application/x-x509-user-cert`,
/// `application/pkcs7-mime`, …) so an OpenPGP key on the same contact
/// is left for [`auto_import_pgp_keys`] and vice versa.
///
/// **Email binding:** the cert's own Subject Alternative Name
/// `rfc822Name` is the authoritative S/MIME address binding (RFC 8551
/// §3, anchor 6), so we prefer it for the `email` column and only fall
/// back to the contact's primary email when the cert carries no SAN
/// email (a non-conformant cert — better findable under the contact's
/// address than orphaned).  This is the reverse priority from the
/// manual `smime_import_public_cert` paste flow, where the user-typed
/// hint wins; here there's no hint, just the contact card.
///
/// Best-effort — a malformed cert on one contact is logged and skipped
/// rather than failing the whole sync, exactly like the PGP path.
pub fn auto_import_smime_certs(cache: &Cache, raw_contacts: &[RawContact]) {
    for contact in raw_contacts {
        if contact.keys.is_empty() {
            continue;
        }
        let primary_email = contact.emails.first().map(|e| e.value.clone());
        for raw_key in &contact.keys {
            let der_or_pem = match decode_vcard_smime_cert_value(raw_key) {
                Some(bytes) => bytes,
                None => continue,
            };
            // `parse_smime_cert_flexible` takes a string (PEM text or
            // base64) but the vCard payload is already raw DER/PEM
            // bytes, so go straight through the byte-level parsers:
            // DER first (the common data-URI form), then PEM (inline
            // `-----BEGIN CERTIFICATE-----`).
            let cert = match unkai_crypto::parse_der_cert(&der_or_pem)
                .or_else(|_| unkai_crypto::parse_pem_cert(&der_or_pem))
            {
                Ok(c) => c,
                Err(e) => {
                    tracing::warn!(
                        "Skipping unparseable S/MIME cert on vCard {}: {e}",
                        contact.vcard_uid
                    );
                    continue;
                }
            };
            let der_cert = match cert.to_der() {
                Ok(d) => d,
                Err(e) => {
                    tracing::warn!(
                        "Skipping S/MIME cert on vCard {} — re-encode failed: {e}",
                        contact.vcard_uid
                    );
                    continue;
                }
            };
            let row = SmimeCertRow {
                fingerprint: cert.fingerprint(),
                email: cert.email().or_else(|| primary_email.clone()),
                der_cert,
                source: SmimeCertSource::Vcard,
                added_at: chrono::Utc::now().timestamp(),
            };
            if let Err(e) = cache.upsert_smime_cert(&row) {
                tracing::warn!(
                    "Failed to cache S/MIME cert fp={} for vCard {}: {e}",
                    row.fingerprint,
                    contact.vcard_uid
                );
            }
        }
    }
}

/// What kind of cryptographic material a vCard `KEY:` value carries,
/// after we've stripped its data-URI / inline-armor wrapper.
///
/// A single `KEY:` property can hold either an OpenPGP public key
/// (#57) or an X.509 certificate (#338) — RFC 6350 §6.8.1 reuses the
/// one property for both, distinguishing them by the data-URI media
/// type.  Classifying once and routing to the right cache keeps the
/// PGP and S/MIME auto-import paths from each having to parse-and-fail
/// on the other stack's material on every contact sync.
pub enum VcardKeyMaterial {
    /// OpenPGP public-key packets — armored ASCII or binary octet
    /// stream, ready for `unkai_crypto::parse_public_key`.
    Pgp(Vec<u8>),
    /// X.509 certificate — DER or PEM bytes, ready for the S/MIME cert
    /// parser (`parse_der_cert` / `parse_pem_cert`).
    Smime(Vec<u8>),
}

/// Classify a vCard `KEY:` property value and decode its payload.
///
/// vCard `KEY:` material arrives in a handful of shapes:
///   - **Inline armor** — `-----BEGIN PGP PUBLIC KEY BLOCK-----…`
///     (PGP) or `-----BEGIN CERTIFICATE-----…` (X.509 PEM).
///   - **`data:` URI** — `data:<media-type>;base64,<payload>`.  The
///     media type routes the stack:
///       * `application/pgp-keys` (Autocrypt) or *no type* → PGP.  The
///         untyped default stays PGP for backward-compat with the #57
///         import, which predates any X.509 support.
///       * `application/x-x509-user-cert` / `application/x-x509-ca-cert`
///         / `application/pkix-cert` / `application/pkcs7-mime` → X.509.
///         These are the media types CardDAV servers emit for S/MIME
///         certs.
///
/// Returns `None` for forms we don't ingest inline — bare HTTP/HTTPS
/// URLs (which would need an out-of-band keyserver/directory fetch,
/// a future follow-up) and malformed data URIs — so callers skip them
/// cleanly rather than emitting a hard error.
///
/// Older versions of Unkai escaped a key again with every edit of its
/// contact, so one level of escaping may be left.  Removing it can't
/// hurt: no form of a key contains backslashes.
pub fn classify_vcard_key_value(value: &str) -> Option<VcardKeyMaterial> {
    use base64::Engine;

    let unescaped = unkai_carddav::unescape_text(value);
    let trimmed = unescaped.trim();

    // Inline armored ASCII — pass through unchanged, routed by the
    // armor header.
    if trimmed.starts_with("-----BEGIN PGP PUBLIC KEY BLOCK-----") {
        return Some(VcardKeyMaterial::Pgp(trimmed.as_bytes().to_vec()));
    }
    if trimmed.starts_with("-----BEGIN CERTIFICATE-----") {
        return Some(VcardKeyMaterial::Smime(trimmed.as_bytes().to_vec()));
    }

    // `data:` URI form.  Split the media-type header from the payload
    // and route by media type.
    if let Some(rest) = trimmed.strip_prefix("data:") {
        let comma = rest.find(',')?;
        let header = &rest[..comma];
        let payload = &rest[comma + 1..];

        // Decode the payload to raw bytes.  `;base64,` is the
        // overwhelmingly common encoding; `data:,…` without base64 is
        // rare for key material and we pass it through verbatim
        // (without decoding %xx escapes).
        let bytes = if header.contains("base64") {
            base64::engine::general_purpose::STANDARD
                .decode(payload.as_bytes())
                .ok()?
        } else {
            payload.as_bytes().to_vec()
        };

        // X.509 media types → S/MIME.  Matched case-insensitively
        // because CardDAV servers aren't consistent about casing.
        let header_lower = header.to_ascii_lowercase();
        if header_lower.contains("x509")
            || header_lower.contains("pkix-cert")
            || header_lower.contains("pkcs7")
        {
            return Some(VcardKeyMaterial::Smime(bytes));
        }

        // `application/pgp-keys` or an untyped data URI → PGP (the
        // historical #57 default).
        return Some(VcardKeyMaterial::Pgp(bytes));
    }

    // HTTP/HTTPS reference — out-of-band fetch is a follow-up.
    None
}

/// Decode a vCard `KEY:` value into the OpenPGP byte blob that
/// `unkai_crypto::parse_public_key` can ingest, or `None` if the value
/// isn't OpenPGP material (an X.509 cert, an unfetchable URL, or a
/// malformed data URI).  Thin PGP-only view over
/// [`classify_vcard_key_value`].
pub fn decode_vcard_key_value(value: &str) -> Option<Vec<u8>> {
    match classify_vcard_key_value(value) {
        Some(VcardKeyMaterial::Pgp(bytes)) => Some(bytes),
        _ => None,
    }
}

/// Decode a vCard `KEY:` value into the X.509 certificate byte blob
/// (DER or PEM) that the S/MIME cert parser can ingest, or `None` if
/// the value isn't X.509 material (an OpenPGP key, an unfetchable URL,
/// or a malformed data URI).  S/MIME counterpart to
/// [`decode_vcard_key_value`] (#338).
pub fn decode_vcard_smime_cert_value(value: &str) -> Option<Vec<u8>> {
    match classify_vcard_key_value(value) {
        Some(VcardKeyMaterial::Smime(bytes)) => Some(bytes),
        _ => None,
    }
}

/// Cache-only list of contacts, optionally scoped to a single NC account.
///
/// Hydrates the extended vCard 4 fields (#143) from each row's cached
/// body — this list is the single source the contacts view *and* its
/// edit form read from, so it must carry every field the form can
/// round-trip (#523).
pub fn get_contacts(nc_id: Option<String>, cache: &Cache) -> Result<Vec<Contact>, UnkaiError> {
    cache
        .list_contacts(nc_id.as_deref(), hydrate_extended_vcard_fields)
        .map_err(Into::into)
}

/// Substring search over cached contacts — feeds the compose
/// autocomplete dropdown. `limit` caps the row count so a stray
/// single-character query can't return the whole address book.
pub fn search_contacts(
    query: String,
    limit: u32,
    cache: &Cache,
) -> Result<Vec<Contact>, UnkaiError> {
    cache.search_contacts(&query, limit).map_err(Into::into)
}

pub fn get_contacts_sync_status(nc_id: String, cache: &Cache) -> Result<SyncStatus, UnkaiError> {
    let last = cache
        .latest_addressbook_sync_at(&nc_id)
        .map_err(UnkaiError::from)?
        .map(|t| t.to_rfc3339());
    let count = cache.count_contacts(&nc_id).map_err(UnkaiError::from)?;
    Ok(SyncStatus {
        last_synced_at: last,
        count,
    })
}

/// Fetched separately from `get_contacts` because photo bytes are
/// huge and Tauri serialises them as JSON number arrays — shipping
/// every photo with the list payload made the contacts view feel
/// laggy. The UI requests photos only for rows it actually paints.
#[derive(Debug, Clone, Serialize)]
pub struct ContactPhoto {
    pub mime: String,
    pub data: Vec<u8>,
}

pub fn get_contact_photo(
    contact_id: String,
    cache: &Cache,
) -> Result<Option<ContactPhoto>, UnkaiError> {
    Ok(cache
        .get_contact_photo(&contact_id)
        .map_err(UnkaiError::from)?
        .map(|(mime, data)| ContactPhoto { mime, data }))
}

/// Field-for-field copy between the CardDAV crate's `RawContact` and
/// the store crate's `ContactRow`. Kept as a free function so neither
/// crate has to depend on the other — the Tauri layer is the only
/// place both are in scope.
pub fn raw_contact_to_row(c: &RawContact) -> ContactRow {
    ContactRow {
        href: c.href.clone(),
        etag: c.etag.clone(),
        vcard_uid: c.vcard_uid.clone(),
        display_name: c.display_name.clone(),
        emails: c
            .emails
            .iter()
            .map(|e| unkai_core::models::ContactEmail {
                kind: e.kind.clone(),
                value: e.value.clone(),
            })
            .collect(),
        phones: c
            .phones
            .iter()
            .map(|p| unkai_core::models::ContactPhone {
                kind: p.kind.clone(),
                value: p.value.clone(),
            })
            .collect(),
        organization: c.organization.clone(),
        photo_mime: c.photo_mime.clone(),
        photo_data: c.photo_data.clone(),
        title: c.title.clone(),
        birthday: c.birthday.clone(),
        note: c.note.clone(),
        addresses: c
            .addresses
            .iter()
            .map(|a| unkai_core::models::ContactAddress {
                kind: a.kind.clone(),
                street: a.street.clone(),
                locality: a.locality.clone(),
                region: a.region.clone(),
                postal_code: a.postal_code.clone(),
                country: a.country.clone(),
            })
            .collect(),
        urls: c.urls.clone(),
        vcard_raw: c.vcard_raw.clone(),
        kind: c.kind.clone(),
        member_uids: c.member_uids.clone(),
        categories: c.categories.clone(),
    }
}

// ── CardDAV writes (create / update / delete) ───────────────────
//
// These three commands are the UI's entry points for editing
// contacts. They each do the same three-step dance:
//
// 1. Build a vCard 4.0 body from the form input.
// 2. PUT / DELETE against the CardDAV server with the right
//    precondition (If-None-Match for create, If-Match for
//    update/delete) so conflicting writes surface as a structured
//    error rather than silently clobbering remote state.
// 3. Write through to the local cache so the UI reflects the
//    change immediately — we don't wait for the next sync tick.
//
// For update/delete we look up the server bookkeeping (href, etag,
// addressbook) by contact id; the UI never has to carry those around.

/// Editable fields for a contact, shared by create and update.
/// The "extended" block (title, birthday, note, addresses, urls)
/// is optional so older UI versions that don't surface those
/// fields keep working — `update_contact` merges over the cached
/// vCard, so missing fields preserve whatever's on the server
/// instead of clobbering it.
#[derive(Debug, Clone, Deserialize)]
pub struct ContactInput {
    pub display_name: String,
    pub emails: Vec<unkai_core::models::ContactEmail>,
    pub phones: Vec<unkai_core::models::ContactPhone>,
    pub organization: Option<String>,
    pub photo_mime: Option<String>,
    pub photo_data: Option<Vec<u8>>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub birthday: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub addresses: Option<Vec<unkai_core::models::ContactAddress>>,
    #[serde(default)]
    pub urls: Option<Vec<String>>,
    // ── #143: vCard 4 fields surfaced in the redesigned form ─────
    #[serde(default)]
    pub structured_name: Option<unkai_core::models::StructuredName>,
    #[serde(default)]
    pub nickname: Option<String>,
    #[serde(default)]
    pub anniversary: Option<String>,
    #[serde(default)]
    pub gender: Option<String>,
    #[serde(default)]
    pub impp: Option<Vec<unkai_core::models::ContactImpp>>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub languages: Option<Vec<String>>,
    #[serde(default)]
    pub geo: Option<String>,
    #[serde(default)]
    pub timezone: Option<String>,
    /// Round-tripped through the vCard's `KEY` property today;
    /// no form UI yet (deferred to a dedicated PGP / X.509 issue).
    #[serde(default)]
    pub keys: Option<Vec<String>>,
    /// Categories — already stored on Contact / ContactRow but
    /// the form couldn't edit them before #143.  Optional so
    /// callers that don't include the field leave the existing
    /// list intact via the merge logic in `update_contact`.
    #[serde(default)]
    pub categories: Option<Vec<String>>,
}

/// Create a new contact on Nextcloud and cache it locally.
///
/// `addressbook_url` is the absolute URL of the target book (the
/// `path` field on `Addressbook`). The UI picks it up from the
/// sync report or a dedicated listing command.
///
/// Generates a fresh UUID for the vCard's UID so callers don't
/// have to, and returns the newly cached `Contact` so the UI can
/// slot it straight into its list without re-fetching.
pub async fn create_contact(
    nc_id: String,
    addressbook_url: String,
    addressbook_name: String,
    input: ContactInput,
    cache: &Cache,
) -> Result<Contact, UnkaiError> {
    let account = load_nextcloud_account(cache, &nc_id)?;

    let uid = format!("urn:uuid:{}", uuid::Uuid::new_v4());
    let parsed = input_to_parsed(&uid, &input);
    let vcard = build_vcard(&parsed);

    let outcome = dav_create_contact_for(&account, &addressbook_url, &uid, &vcard).await?;

    let row = parsed_to_row(&outcome.href, &outcome.etag, &uid, &parsed, vcard);
    cache
        .upsert_single_contact(&nc_id, &addressbook_name, &row)
        .map_err(UnkaiError::from)?;

    Ok(row_to_contact(&nc_id, &addressbook_name, &row))
}

/// What became of an imported contact, event, task or note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Written {
    New,
    /// Skipped as a duplicate.
    AlreadyThere,
}

/// Puts imported contacts into one address book.  Every kind of import
/// uses it, so all of them agree on what a duplicate is.
///
/// Duplicates are looked up in the whole account: the same person in
/// another address book still is one.
pub(crate) struct ContactWriter<'a> {
    cache: &'a Cache,
    account: NextcloudAccount,
    addressbook_url: String,
    addressbook_name: String,
    uids: HashSet<String>,
    /// E-mail address → UID of its contact.
    by_email: HashMap<String, String>,
}

impl<'a> ContactWriter<'a> {
    pub(crate) fn new(
        nc_id: &str,
        addressbook_url: String,
        addressbook_name: String,
        cache: &'a Cache,
    ) -> Result<Self, UnkaiError> {
        let mut writer = Self {
            cache,
            account: load_nextcloud_account(cache, nc_id)?,
            addressbook_url,
            addressbook_name,
            uids: HashSet::new(),
            by_email: HashMap::new(),
        };
        let bare = |id: &str| id.rsplit("::").next().unwrap_or("").to_string();
        for contact in cache.list_contacts(Some(nc_id), |_, _| {})? {
            let emails = contact.email.iter().map(|e| e.value.as_str());
            writer.note(bare(&contact.id), emails);
        }
        for group in cache.list_contact_groups()? {
            if group.nextcloud_account_id == nc_id {
                writer.note(bare(&group.id), std::iter::empty());
            }
        }
        writer.uids.remove("");
        Ok(writer)
    }

    fn note<'e>(&mut self, uid: String, emails: impl Iterator<Item = &'e str>) {
        for email in emails {
            self.by_email
                .entry(email_key(email))
                .or_insert_with(|| uid.clone());
        }
        self.uids.insert(uid);
    }

    /// Add a contact or group, unless there is one with the same UID or
    /// one of its e-mail addresses.
    pub(crate) async fn write(&mut self, mut card: ParsedVcard) -> Result<Written, UnkaiError> {
        // CSV rows and old vCards carry no UID.  Mint one like the
        // create form does.
        if card.uid.is_empty() {
            card.uid = format!("urn:uuid:{}", uuid::Uuid::new_v4());
        }
        if self.uids.contains(&card.uid)
            || card
                .emails
                .iter()
                .any(|e| self.by_email.contains_key(&email_key(&e.value)))
        {
            return Ok(Written::AlreadyThere);
        }
        // Unkai shows the members of a group that are contacts.
        for member in &mut card.members {
            if let Some(uid) = member
                .strip_prefix("mailto:")
                .and_then(|email| self.by_email.get(&email_key(email)))
            {
                *member = member_uri(uid);
            }
        }

        let vcard = build_vcard(&card);
        let result =
            dav_create_contact_for(&self.account, &self.addressbook_url, &card.uid, &vcard).await;
        let written = match result {
            Ok(outcome) => {
                let row = parsed_to_row(&outcome.href, &outcome.etag, &card.uid, &card, vcard);
                self.cache
                    .upsert_single_contact(&self.account.id, &self.addressbook_name, &row)?;
                Written::New
            }
            // Not synced yet.
            Err(UnkaiError::AlreadyExists(_)) => Written::AlreadyThere,
            Err(e) => return Err(e),
        };
        // So a file that lists someone twice adds them once.
        self.note(card.uid, card.emails.iter().map(|e| e.value.as_str()));
        Ok(written)
    }
}

fn email_key(address: &str) -> String {
    address.trim().to_ascii_lowercase()
}

/// How a group refers to a member.
fn member_uri(uid: &str) -> String {
    // Members that are no contacts are listed by their address.
    if uid.starts_with("urn:uuid:") || uid.starts_with("mailto:") {
        uid.to_string()
    } else {
        format!("urn:uuid:{uid}")
    }
}

/// Summary of a completed contact import (#484). Follows the
/// `SyncContactsReport` shape: a long-running, partial-failure-prone
/// operation returns counts plus per-entry errors instead of failing
/// wholesale on the first bad record.
#[derive(Debug, Clone, Serialize)]
pub struct ImportContactsReport {
    /// Entries found in the file (cards, or CSV rows that weren't
    /// blank), before dedup and write attempts.
    pub total: u32,
    /// Contacts actually created in the target addressbook.
    pub imported: u32,
    /// Entries skipped because a contact with the same vCard UID or
    /// the same email address already exists in this account.
    pub skipped_duplicates: u32,
    /// Human-readable reasons for entries that could not be imported
    /// (unusable rows, per-contact write failures).
    pub errors: Vec<String>,
}

/// Import contacts from a `.vcf` / `.vcard` (any number of cards) or
/// `.csv` file into one addressbook (#484).
///
/// Every entry funnels through the same write path as the create
/// form — `build_vcard` → [`dav_create_contact_for`] (which
/// short-circuits for local-only sources) → cache upsert — so an
/// imported contact is indistinguishable from a hand-created one.
///
/// Dedup is conservative on purpose: an entry is skipped when the
/// target account already has a contact with the same vCard UID
/// (re-importing the same export twice) or sharing an email address
/// (the same person exported from elsewhere under a different UID).
/// Contacts without any email are only deduped by UID — matching on
/// name alone would eat distinct people who happen to share one.
pub async fn import_contacts_file(
    nc_id: String,
    addressbook_url: String,
    addressbook_name: String,
    path: String,
    cache: &Cache,
) -> Result<ImportContactsReport, UnkaiError> {
    let bytes = std::fs::read(&path).map_err(|e| UnkaiError::Other(format!("read {path}: {e}")))?;
    let text = crate::contacts_csv::decode_import_text(&bytes);

    // Format detection: extension first, content sniff as fallback so
    // a renamed or extension-less export still imports.
    let lower = path.to_lowercase();
    let is_vcf = lower.ends_with(".vcf")
        || lower.ends_with(".vcard")
        || (!lower.ends_with(".csv") && text.to_ascii_uppercase().contains("BEGIN:VCARD"));

    let mut report = ImportContactsReport {
        total: 0,
        imported: 0,
        skipped_duplicates: 0,
        errors: Vec::new(),
    };

    let mut cards: Vec<ParsedVcard> = Vec::new();
    if is_vcf {
        cards = unkai_carddav::parse_vcards(&text)?;
    } else {
        for outcome in crate::contacts_csv::parse_csv_contacts(&text)? {
            match outcome {
                crate::contacts_csv::CsvRowOutcome::Card(card) => cards.push(*card),
                crate::contacts_csv::CsvRowOutcome::Skipped { line, reason } => {
                    report.total += 1;
                    report.errors.push(format!("line {line}: {reason}"));
                }
            }
        }
    }
    report.total += cards.len() as u32;

    let mut writer = ContactWriter::new(&nc_id, addressbook_url, addressbook_name, cache)?;
    for card in cards {
        let name = card.display_name.clone();
        match writer.write(card).await {
            Ok(Written::New) => report.imported += 1,
            Ok(Written::AlreadyThere) => report.skipped_duplicates += 1,
            Err(e) => report.errors.push(format!("{name}: {e}")),
        }
    }

    Ok(report)
}

/// Change a contact on the server and in the cache. `edit` changes the
/// card and returns whether there is anything to save. Every change to a
/// contact or contact group goes through here.
async fn edit_contact(
    contact_id: &str,
    cache: &Cache,
    edit: impl FnOnce(&mut ParsedVcard) -> bool,
) -> Result<Option<Contact>, UnkaiError> {
    let handle = load_contact_handle(cache, contact_id)?;
    let account = load_nextcloud_account(cache, &handle.nextcloud_account_id)?;
    let app_password = contact_password(&account)?;
    edit_contact_of(&account, &app_password, contact_id, cache, edit).await
}

/// The part of `edit_contact` that talks to the server.
///
/// If the contact changed there since the last sync, we fetch it, merge
/// both changes and try once more.
pub async fn edit_contact_of(
    account: &NextcloudAccount,
    app_password: &str,
    contact_id: &str,
    cache: &Cache,
    edit: impl FnOnce(&mut ParsedVcard) -> bool,
) -> Result<Option<Contact>, UnkaiError> {
    let handle = load_contact_handle(cache, contact_id)?;
    let base = cached_vcard(&handle);
    let mut card = base.clone();
    if !edit(&mut card) {
        return Ok(None);
    }
    match put_contact(account, app_password, &handle, &card, cache).await {
        Err(UnkaiError::EtagMismatch(_)) => {
            tracing::info!("contact {contact_id} changed on the server; merging");
            refresh_book_of(account, app_password, &handle, cache).await?;
            let handle = load_contact_handle(cache, contact_id)?;
            let card = ParsedVcard::merge(base, card, cached_vcard(&handle));
            put_contact(account, app_password, &handle, &card, cache).await
        }
        done => done,
    }
    .map(Some)
}

/// Save `card` as the new version of the contact behind `handle`.
async fn put_contact(
    account: &NextcloudAccount,
    app_password: &str,
    handle: &ContactServerHandle,
    card: &ParsedVcard,
    cache: &Cache,
) -> Result<Contact, UnkaiError> {
    let vcard = build_vcard(card);
    let etag = if account.is_local() {
        // There is no server. A fresh etag keeps the row like the others.
        uuid::Uuid::new_v4().to_string()
    } else {
        carddav_update_contact(
            &handle.href,
            &account.username,
            app_password,
            &handle.etag,
            &vcard,
            &account.trusted_certs,
        )
        .await?
        .etag
    };
    let row = parsed_to_row(&handle.href, &etag, &handle.vcard_uid, card, vcard);
    let (nc_id, book) = (&handle.nextcloud_account_id, &handle.addressbook);
    cache.upsert_single_contact(nc_id, book, &row)?;
    Ok(row_to_contact(nc_id, book, &row))
}

/// A card that doesn't parse is replaced, only its UID stays.
fn cached_vcard(handle: &ContactServerHandle) -> ParsedVcard {
    let mut card = unkai_carddav::parse_vcard(&handle.vcard_raw).unwrap_or_default();
    card.uid = handle.vcard_uid.clone();
    card
}

/// Empty for a local source, which has none.
fn contact_password(account: &NextcloudAccount) -> Result<String, UnkaiError> {
    if account.is_local() {
        return Ok(String::new());
    }
    credentials::get_nextcloud_password(&account.id)
}

/// Sync the address book of one contact.
async fn refresh_book_of(
    account: &NextcloudAccount,
    app_password: &str,
    handle: &ContactServerHandle,
    cache: &Cache,
) -> Result<(), UnkaiError> {
    // The cache has no URL for the book, but the contact lies in it.
    let end = handle.href.rfind('/').map_or(0, |slash| slash + 1);
    let book = Addressbook {
        path: handle.href[..end].to_string(),
        name: handle.addressbook.clone(),
        display_name: None,
        ctag: None,
        sync_token: None,
    };
    sync_addressbook_of(account, app_password, &book, cache).await?;
    Ok(())
}

/// Replace an existing contact on the server with the form's new
/// values.
pub async fn update_contact(
    contact_id: String,
    input: ContactInput,
    cache: &Cache,
) -> Result<Contact, UnkaiError> {
    edit_contact(&contact_id, cache, |card| {
        apply_form(card, &input);
        true
    })
    .await?
    .ok_or_else(|| UnkaiError::Other(format!("contact '{contact_id}' was not saved")))
}

/// Put the form fields over the existing card, so fields the edit form
/// doesn't surface (addresses, birthday, urls, note, title, …) round-trip
/// instead of being silently wiped on every edit.
fn apply_form(parsed: &mut ParsedVcard, input: &ContactInput) {
    parsed.display_name = input.display_name.clone();
    parsed.emails = input
        .emails
        .iter()
        .map(|e| unkai_carddav::VcardEmail {
            kind: e.kind.clone(),
            value: e.value.clone(),
        })
        .collect();
    parsed.phones = input
        .phones
        .iter()
        .map(|p| unkai_carddav::VcardPhone {
            kind: p.kind.clone(),
            value: p.value.clone(),
        })
        .collect();
    parsed.organization = input.organization.clone();
    if input.photo_data.is_some() {
        parsed.photo_mime = input.photo_mime.clone();
        parsed.photo_data = input.photo_data.clone();
    } else if matches!(input.photo_mime.as_deref(), Some("")) {
        // Empty-string mime with no bytes = explicit "remove the
        // avatar" (the same empty-string-clears contract as the
        // scalar fields below).  A data-less `None` still means
        // "no change", so a save racing the UI's lazy photo-byte
        // load can't wipe the avatar (#522).
        parsed.photo_mime = None;
        parsed.photo_data = None;
    }
    // Extended fields: a UI that surfaces a field sends its new
    // value, with the EMPTY STRING meaning "clear this property";
    // a UI that doesn't surface the field omits the key, which
    // deserialises to `None` and leaves the cached value alone.
    // Note that serde cannot tell an explicit JSON `null` from an
    // omitted key — both become `None` — so senders must use ""
    // (never null) to clear.  A null here once made deleting a
    // saved note impossible (#522).
    if let Some(t) = &input.title {
        parsed.title = if t.is_empty() { None } else { Some(t.clone()) };
    }
    if let Some(b) = &input.birthday {
        parsed.birthday = if b.is_empty() { None } else { Some(b.clone()) };
    }
    if let Some(n) = &input.note {
        parsed.note = if n.is_empty() { None } else { Some(n.clone()) };
    }
    if let Some(addrs) = &input.addresses {
        parsed.addresses = addrs
            .iter()
            .map(|a| unkai_carddav::VcardAddress {
                kind: a.kind.clone(),
                street: a.street.clone(),
                locality: a.locality.clone(),
                region: a.region.clone(),
                postal_code: a.postal_code.clone(),
                country: a.country.clone(),
            })
            .collect();
    }
    if let Some(urls) = &input.urls {
        parsed.urls = urls.clone();
    }
    // ── #143: vCard 4 fields ─────────────────────────────────
    // Same merge pattern as the older fields: a `Some` value
    // replaces what's cached (with empty-string clearing the
    // slot for scalar Options), `None` leaves the cached value
    // intact so a UI that doesn't surface the field can still
    // round-trip it.
    if let Some(sn) = &input.structured_name {
        parsed.structured_name = unkai_carddav::VcardStructuredName {
            family: sn.family.clone(),
            given: sn.given.clone(),
            additional: sn.additional.clone(),
            prefix: sn.prefix.clone(),
            suffix: sn.suffix.clone(),
        };
    }
    if let Some(n) = &input.nickname {
        parsed.nickname = if n.is_empty() { None } else { Some(n.clone()) };
    }
    if let Some(a) = &input.anniversary {
        parsed.anniversary = if a.is_empty() { None } else { Some(a.clone()) };
    }
    if let Some(g) = &input.gender {
        parsed.gender = if g.is_empty() { None } else { Some(g.clone()) };
    }
    if let Some(impp) = &input.impp {
        parsed.impp = impp
            .iter()
            .map(|i| unkai_carddav::VcardImpp {
                kind: i.kind.clone(),
                value: i.value.clone(),
            })
            .collect();
    }
    if let Some(r) = &input.role {
        parsed.role = if r.is_empty() { None } else { Some(r.clone()) };
    }
    if let Some(langs) = &input.languages {
        parsed.languages = langs.clone();
    }
    if let Some(g) = &input.geo {
        parsed.geo = if g.is_empty() { None } else { Some(g.clone()) };
    }
    if let Some(tz) = &input.timezone {
        parsed.timezone = if tz.is_empty() {
            None
        } else {
            Some(tz.clone())
        };
    }
    if let Some(ks) = &input.keys {
        parsed.keys = ks.clone();
    }
    if let Some(cats) = &input.categories {
        parsed.categories = cats.clone();
    }
}

/// Delete a contact or contact group from the server and the local cache.
/// If the server refuses, the cache keeps it.
pub async fn delete_contact(contact_id: String, cache: &Cache) -> Result<(), UnkaiError> {
    let handle = load_contact_handle(cache, &contact_id)?;
    let account = load_nextcloud_account(cache, &handle.nextcloud_account_id)?;
    let app_password = contact_password(&account)?;
    delete_contact_of(&account, &app_password, &contact_id, cache).await
}

/// The part of [`delete_contact`] that talks to the server. Like
/// [`edit_contact_of`], it tries again if the contact changed there.
pub async fn delete_contact_of(
    account: &NextcloudAccount,
    app_password: &str,
    contact_id: &str,
    cache: &Cache,
) -> Result<(), UnkaiError> {
    let delete = async |handle: &ContactServerHandle| {
        let (href, etag) = (&handle.href, &handle.etag);
        let (user, certs) = (&account.username, &account.trusted_certs);
        carddav_delete_contact(href, user, app_password, etag, certs).await
    };
    let handle = load_contact_handle(cache, contact_id)?;
    if !account.is_local() {
        match delete(&handle).await {
            Err(UnkaiError::EtagMismatch(_)) => {
                refresh_book_of(account, app_password, &handle, cache).await?;
                // Someone else may have deleted it.
                if let Some(handle) = cache.get_contact_server_handle(contact_id)? {
                    delete(&handle).await?;
                }
            }
            done => done?,
        }
    }
    cache.delete_contact_by_id(contact_id)?;
    Ok(())
}

// ── Reserved Kontaktgruppe (#133 redesign) ────────────────────
//
// Manual mailing lists (KIND:group vCards) are auto-tagged with
// this CATEGORY so iOS / Apple Contacts / NC Contacts surface
// them in a dedicated "Mailing Lists" group.  The
// `list_mailing_lists` IPC filters this exact name out of the
// virtual-row derivation so we don't end up with a circular
// "Mailing Lists" mailing list of mailing lists.
pub const MAILING_LISTS_CATEGORY: &str = "Mailing Lists";

// ── Categories / Kontaktgruppen (#133 redesign) ──────────────

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactCategoryView {
    /// CATEGORY name as written on the vCards.
    pub name: String,
    /// Number of cached contacts carrying this CATEGORY.
    pub member_count: u32,
    /// True when the user has flipped "Use as mailing list"
    /// off on this category — drives both "no virtual row in
    /// the Mailing Lists tab" and "no autocomplete suggestion".
    pub use_as_mailing_list: bool,
}

/// Distinct CATEGORIES across every cached contact, with the
/// per-row "use as mailing list" overlay applied.
///
/// First call after the v17 → v18 migration backfills the
/// `categories_json` column from the cached `vcard_raw` for
/// every row whose tag list is still empty.  Idempotent —
/// once a row has a non-empty `categories_json` it's skipped.
pub fn list_contact_categories(cache: &Cache) -> Result<Vec<ContactCategoryView>, UnkaiError> {
    let _ = cache.backfill_categories(|raw| {
        unkai_carddav::parse_vcard(raw)
            .map(|p| p.categories)
            .unwrap_or_default()
    });
    let cats = cache.list_contact_categories().map_err(UnkaiError::from)?;
    let suppressed = cache
        .get_mailing_list_suppressed()
        .map_err(UnkaiError::from)?;
    Ok(cats
        .into_iter()
        .filter(|(name, _)| name != MAILING_LISTS_CATEGORY)
        .map(|(name, member_count)| {
            let id = format!("cat:{name}");
            ContactCategoryView {
                use_as_mailing_list: !suppressed.contains(&id),
                name,
                member_count,
            }
        })
        .collect())
}

/// Toggle "use as mailing list" for one Kontaktgruppe.
pub fn set_category_use_as_mailing_list(
    name: String,
    enabled: bool,
    cache: &Cache,
) -> Result<(), UnkaiError> {
    let id = format!("cat:{name}");
    cache
        .set_mailing_list_suppressed(&id, !enabled)
        .map_err(UnkaiError::from)
}

/// Add a CATEGORIES tag to one contact's vCard, sync to the
/// server.  Idempotent — a contact already in the category is
/// left alone (no spurious PUT).
pub async fn add_contact_to_category(
    contact_id: String,
    category: String,
    cache: &Cache,
) -> Result<(), UnkaiError> {
    rewrite_contact_categories(&contact_id, &cache, |cats| {
        if !cats.iter().any(|c| c == &category) {
            cats.push(category.clone());
            true
        } else {
            false
        }
    })
    .await
}

/// Remove one CATEGORIES tag from a contact's vCard.
pub async fn remove_contact_from_category(
    contact_id: String,
    category: String,
    cache: &Cache,
) -> Result<(), UnkaiError> {
    rewrite_contact_categories(&contact_id, &cache, |cats| {
        let before = cats.len();
        cats.retain(|c| c != &category);
        cats.len() != before
    })
    .await
}

/// Rename a category across every contact carrying it.  Loops
/// each tagged contact, rewrites the CATEGORIES list, PUTs.
/// Best-effort per-contact: a failure on one row logs and
/// continues so a flaky network doesn't strand the rename
/// half-applied (the next sync would heal anyway).
pub async fn rename_contact_category(
    old: String,
    new: String,
    cache: &Cache,
) -> Result<(), UnkaiError> {
    let new = new.trim().to_string();
    if new.is_empty() {
        return Err(UnkaiError::Other("new category name is empty".into()));
    }
    let contacts = cache
        .list_contacts_with_category(&old)
        .map_err(UnkaiError::from)?;
    for c in contacts {
        if let Err(e) = rewrite_contact_categories_inner(&c.id, cache, |cats| {
            let mut changed = false;
            for cat in cats.iter_mut() {
                if cat == &old {
                    *cat = new.clone();
                    changed = true;
                }
            }
            if !cats.iter().any(|c| c == &new) {
                cats.push(new.clone());
                changed = true;
            }
            cats.retain(|c| c != &old);
            changed
        })
        .await
        {
            tracing::warn!("rename category on {}: {e}", c.id);
        }
    }
    // Carry the suppressed flag over to the new id so the
    // user's "use as mailing list" choice doesn't reset.
    let suppressed = cache
        .get_mailing_list_suppressed()
        .map_err(UnkaiError::from)?;
    if suppressed.contains(&format!("cat:{old}")) {
        cache
            .set_mailing_list_suppressed(&format!("cat:{old}"), false)
            .map_err(UnkaiError::from)?;
        cache
            .set_mailing_list_suppressed(&format!("cat:{new}"), true)
            .map_err(UnkaiError::from)?;
    }
    // Carry the per-list emoji overlay across the rename too.
    cache
        .rename_mailing_list_setting(&format!("cat:{old}"), &format!("cat:{new}"))
        .map_err(UnkaiError::from)?;
    Ok(())
}

/// Delete a category — strips the tag from every contact.  The
/// underlying contacts are untouched, just no longer tagged.
pub async fn delete_contact_category(name: String, cache: &Cache) -> Result<(), UnkaiError> {
    let contacts = cache
        .list_contacts_with_category(&name)
        .map_err(UnkaiError::from)?;
    for c in contacts {
        if let Err(e) = rewrite_contact_categories_inner(&c.id, cache, |cats| {
            let before = cats.len();
            cats.retain(|cc| cc != &name);
            cats.len() != before
        })
        .await
        {
            tracing::warn!("delete category on {}: {e}", c.id);
        }
    }
    Ok(())
}

/// Public wrapper that takes a `&Cache` and forwards
/// to the private inner — keeps the create/rename/delete IPCs
/// tidy without making them all duplicate the cache extraction.
pub async fn rewrite_contact_categories<F>(
    contact_id: &str,
    cache: &&Cache,
    f: F,
) -> Result<(), UnkaiError>
where
    F: FnOnce(&mut Vec<String>) -> bool,
{
    rewrite_contact_categories_inner(contact_id, cache, f).await
}

/// Pull the cached vCard for `contact_id`, mutate its
/// CATEGORIES list via `f`, and PUT the rewritten body back to
/// CardDAV.  Returns early when `f` reports no change so we
/// don't burn a round-trip on a no-op.
pub async fn rewrite_contact_categories_inner<F>(
    contact_id: &str,
    cache: &Cache,
    f: F,
) -> Result<(), UnkaiError>
where
    F: FnOnce(&mut Vec<String>) -> bool,
{
    edit_contact(contact_id, cache, |card| f(&mut card.categories)).await?;
    Ok(())
}

// ── Unified mailing lists (#133 redesign) ─────────────────────
//
// Single IPC the Mailing Lists tab + AddressAutocomplete read
// from.  Combines four sources into one flat list:
//   * `cat:<name>`  — a Kontaktgruppe (CATEGORY tag) with
//     `use_as_mailing_list = true`.
//   * `group:<id>`  — an OCS user group.
//   * `team:<id>`   — a Circles / Teams entry.
//   * `list:<uid>`  — a manual KIND:group vCard.
// The reserved `Mailing Lists` category is filtered out so the
// auto-tag we put on every manual list doesn't generate a
// circular row.

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MailingListView {
    /// Unified id — see source-prefix list above.
    pub id: String,
    /// `category` | `nc-group` | `team` | `manual`.  Drives the
    /// pill colour + the CRUD affordances.
    pub source: String,
    pub name: String,
    pub members: Vec<MailingListMemberView>,
    /// Local-only flag — when true the row is suppressed from
    /// AddressAutocomplete.  Categories use the same flag for
    /// the "Use as mailing list" toggle (off → suppressed).
    pub hidden_from_autocomplete: bool,
    /// Local-only emoji avatar override; `None` falls back to
    /// the source's default icon (🏷️/📨/⚡).
    pub emoji: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MailingListMemberView {
    pub display_name: String,
    pub email: String,
}

/// Build the unified mailing-list view across every source.
/// Read-heavy but cheap — categories are aggregated in one
/// SQL pass and the NC group / team list reuses the existing
/// list_nextcloud_groups path.
pub async fn list_mailing_lists(cache: &Cache) -> Result<Vec<MailingListView>, UnkaiError> {
    // Same lazy backfill list_contact_categories does — this
    // IPC is the entry point the autocomplete uses on first
    // launch, before the contacts UI was opened, so we have to
    // rehydrate categories here too or the category-derived
    // rows would surface with zero members.
    let _ = cache.backfill_categories(|raw| {
        unkai_carddav::parse_vcard(raw)
            .map(|p| p.categories)
            .unwrap_or_default()
    });
    let suppressed = cache
        .get_mailing_list_suppressed()
        .map_err(UnkaiError::from)?;
    let emojis = cache.get_mailing_list_emojis().map_err(UnkaiError::from)?;
    let mut out: Vec<MailingListView> = Vec::new();

    // 1. Categories.  Skip the reserved one we use as a holder
    // for KIND:group vCards.
    let cats = cache.list_contact_categories().map_err(UnkaiError::from)?;
    for (name, _count) in cats {
        if name == MAILING_LISTS_CATEGORY {
            continue;
        }
        let id = format!("cat:{name}");
        // Category rows stay in the Lists tab regardless of
        // the hide flag, so the user can toggle them back on
        // from the same swatch they used to turn them off.
        // The autocomplete client-side filter is what actually
        // suppresses suggestions; the row carries the flag so
        // the UI can render it greyed-out.
        let hidden_from_autocomplete = suppressed.contains(&id);
        let contacts = cache.list_contacts_with_category(&name).unwrap_or_default();
        // Drop members that have no email — a category-derived
        // mailing list is only useful as a sending target, and
        // a row with empty email would just be noise (and
        // would expand to an unaddressable entry in compose
        // autocomplete).  Contacts without email still show
        // up in the Contacts tab under their Contact Group;
        // they only get hidden here in the mailing-list view.
        let members: Vec<MailingListMemberView> = contacts
            .into_iter()
            .filter_map(|c| {
                let email = c
                    .email
                    .into_iter()
                    .next()
                    .map(|e| e.value)
                    .unwrap_or_default();
                if email.is_empty() {
                    None
                } else {
                    Some(MailingListMemberView {
                        display_name: c.display_name,
                        email,
                    })
                }
            })
            .collect();
        let emoji = emojis.get(&id).cloned();
        out.push(MailingListView {
            id,
            source: "category".to_string(),
            name,
            members,
            hidden_from_autocomplete,
            emoji,
        });
    }

    // 2. Manual KIND:group vCards.  These already auto-tag the
    // reserved category so they show up in the Mailing Lists
    // Kontaktgruppe in NC; here we render them directly.
    if let Ok(groups) = cache.list_contact_groups() {
        for g in groups {
            let id = format!("list:{}", g.id);
            let suppressed_row = suppressed.contains(&id);
            let resolved = cache
                .resolve_group_members(&g.nextcloud_account_id, &g.member_uids)
                .unwrap_or_default();
            let members = resolved
                .into_iter()
                .map(|(_id, name, email)| MailingListMemberView {
                    display_name: name,
                    email,
                })
                .collect();
            let emoji = emojis.get(&id).cloned().or_else(|| g.emoji.clone());
            out.push(MailingListView {
                id,
                source: "manual".to_string(),
                name: g.display_name,
                members,
                hidden_from_autocomplete: suppressed_row,
                emoji,
            });
        }
    }

    // 3. Teams.  list_nextcloud_groups already returns OCS
    // user groups + Circles unified under `source = "team"`
    // with cleaned display names — we just forward each row
    // verbatim.  These refresh every call (typically a handful
    // per server, so live OCS round-trip is fine).
    let nc_groups = list_nextcloud_groups(cache).await.unwrap_or_default();
    for g in nc_groups {
        let id = g.id;
        let suppressed_row = suppressed.contains(&id);
        let members = g
            .members
            .into_iter()
            .map(|m| MailingListMemberView {
                display_name: m.display_name,
                email: m.email,
            })
            .collect();
        let emoji = emojis.get(&id).cloned();
        out.push(MailingListView {
            id,
            source: "team".to_string(),
            name: g.display_name,
            members,
            hidden_from_autocomplete: suppressed_row,
            emoji,
        });
    }

    Ok(out)
}

/// Toggle the local hide-from-autocomplete flag for one
/// mailing-list row.  Used by the per-row swatch on
/// non-category rows (manual / NC group / team) — categories
/// use `set_category_use_as_mailing_list` which writes to the
/// same table under the `cat:` id space.
pub fn set_mailing_list_hidden(id: String, hidden: bool, cache: &Cache) -> Result<(), UnkaiError> {
    cache
        .set_mailing_list_suppressed(&id, hidden)
        .map_err(UnkaiError::from)
}

/// Set (or clear) the per-list emoji avatar override.  An empty
/// string clears the override so the row falls back to its
/// source icon.  Works for category / manual / team rows alike,
/// keyed by the unified id.
pub fn set_mailing_list_emoji(
    id: String,
    emoji: Option<String>,
    cache: &Cache,
) -> Result<(), UnkaiError> {
    cache
        .set_mailing_list_emoji(&id, emoji.as_deref().filter(|s| !s.is_empty()))
        .map_err(UnkaiError::from)
}

/// Rename a mailing list, dispatched on the unified id prefix.
/// `cat:<name>` rewrites the CATEGORIES tag on every member
/// contact; `list:<uid>` updates the KIND:group vCard's
/// `display_name`.  Teams are read-only and rejected.
pub async fn rename_mailing_list(
    id: String,
    new_name: String,
    cache: &Cache,
) -> Result<(), UnkaiError> {
    let new_name = new_name.trim().to_string();
    if new_name.is_empty() {
        return Err(UnkaiError::Other("new name is empty".into()));
    }
    if let Some(old) = id.strip_prefix("cat:") {
        rename_contact_category(old.to_string(), new_name, cache).await
    } else if let Some(group_id) = id.strip_prefix("list:") {
        // Reuse update_contact_group with the existing member
        // list — passing None for member_uids keeps them intact.
        update_contact_group(group_id.to_string(), Some(new_name), None, cache)
            .await
            .map(|_| ())
    } else {
        Err(UnkaiError::Other("teams cannot be renamed".into()))
    }
}

// ── Contact groups / mailing lists (#133, #113) ───────────────
//
// Groups are stored on the server as plain `KIND:group` vCards.
// The CardDAV layer doesn't care — they sync just like
// individuals — so the IPCs here are thin wrappers that build the
// right vCard shape, route writes through the same
// create/update/delete CardDAV path the contacts use, and surface
// the local-only `group_emoji` / `group_hidden` overlay from the
// cache.

/// Snapshot of a group, hydrated for the UI.  `members` is the
/// expanded list of contact rows so the picker / chip strip can
/// render names + first emails without a second round-trip.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactGroupView {
    pub id: String,
    pub nextcloud_account_id: String,
    pub display_name: String,
    pub member_uids: Vec<String>,
    pub members: Vec<GroupMemberView>,
    pub emoji: Option<String>,
    pub hidden: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupMemberView {
    /// Composite contact id (`{nc}::{uid}`) — matches what
    /// `get_contacts` / `search_contacts` already expose.
    pub id: String,
    pub display_name: String,
    /// First email address, or empty when the underlying vCard
    /// has none — the UI shows "no email" in that case rather
    /// than failing the expand.
    pub email: String,
}

/// List every contact group across every connected NC account,
/// each with its members already resolved to (id, name, email)
/// triples so the UI doesn't have to chase referenced UIDs.
pub fn list_contact_groups(cache: &Cache) -> Result<Vec<ContactGroupView>, UnkaiError> {
    let groups = cache.list_contact_groups().map_err(UnkaiError::from)?;
    let mut out = Vec::with_capacity(groups.len());
    for g in groups {
        let resolved = cache
            .resolve_group_members(&g.nextcloud_account_id, &g.member_uids)
            .map_err(UnkaiError::from)?;
        let members = resolved
            .into_iter()
            .map(|(id, display_name, email)| GroupMemberView {
                id,
                display_name,
                email,
            })
            .collect();
        out.push(ContactGroupView {
            id: g.id,
            nextcloud_account_id: g.nextcloud_account_id,
            display_name: g.display_name,
            member_uids: g.member_uids,
            members,
            emoji: g.emoji,
            hidden: g.hidden,
        });
    }
    Ok(out)
}

/// Create a new `KIND:group` vCard on the server and cache it.
/// `member_uids` is the bare-UID list (no `urn:uuid:` prefix);
/// the writer wraps each in the canonical URI form.
pub async fn create_contact_group(
    nc_id: String,
    addressbook_url: String,
    addressbook_name: String,
    display_name: String,
    member_uids: Vec<String>,
    cache: &Cache,
) -> Result<ContactGroupView, UnkaiError> {
    let account = load_nextcloud_account(cache, &nc_id)?;

    let uid = format!("urn:uuid:{}", uuid::Uuid::new_v4());
    let parsed = ParsedVcard {
        uid: uid.clone(),
        display_name: display_name.clone(),
        kind: "group".to_string(),
        members: member_uids.iter().map(|uid| member_uri(uid)).collect(),
        // Auto-tag manual mailing lists with the reserved
        // CATEGORY so iOS / NC Contacts surface them in a
        // dedicated Kontaktgruppe.  The list_mailing_lists IPC
        // filters this name out of the virtual-row derivation
        // so we don't end up with a circular "Mailing Lists"
        // mailing list of mailing lists.
        categories: vec![MAILING_LISTS_CATEGORY.to_string()],
        ..Default::default()
    };
    let vcard = build_vcard(&parsed);
    let outcome = dav_create_contact_for(&account, &addressbook_url, &uid, &vcard).await?;
    let row = parsed_to_row(&outcome.href, &outcome.etag, &uid, &parsed, vcard);
    cache
        .upsert_single_contact(&nc_id, &addressbook_name, &row)
        .map_err(UnkaiError::from)?;
    let id = format!("{nc_id}::{uid}");
    Ok(ContactGroupView {
        id,
        nextcloud_account_id: nc_id,
        display_name,
        member_uids,
        members: Vec::new(),
        emoji: None,
        hidden: false,
    })
}

/// Edit an existing group — rename, swap members, both, neither.
/// `display_name` and `member_uids` are optional to keep the IPC
/// usable for partial updates from drag-and-drop (members only)
/// versus the rename modal (name only).
pub async fn update_contact_group(
    group_id: String,
    display_name: Option<String>,
    member_uids: Option<Vec<String>>,
    cache: &Cache,
) -> Result<ContactGroupView, UnkaiError> {
    edit_contact(&group_id, cache, |card| {
        card.kind = "group".to_string();
        if let Some(name) = display_name {
            card.display_name = name;
        }
        if let Some(uids) = member_uids {
            card.members = uids.iter().map(|uid| member_uri(uid)).collect();
        }
        true
    })
    .await?;
    // Re-pull the group with members hydrated so callers can
    // refresh their UI from a single response.
    let groups = cache.list_contact_groups().map_err(UnkaiError::from)?;
    let g = groups
        .into_iter()
        .find(|g| g.id == group_id)
        .ok_or_else(|| UnkaiError::Other(format!("group '{group_id}' missing after update")))?;
    let resolved = cache
        .resolve_group_members(&g.nextcloud_account_id, &g.member_uids)
        .map_err(UnkaiError::from)?;
    Ok(ContactGroupView {
        id: g.id,
        nextcloud_account_id: g.nextcloud_account_id,
        display_name: g.display_name,
        member_uids: g.member_uids,
        members: resolved
            .into_iter()
            .map(|(id, display_name, email)| GroupMemberView {
                id,
                display_name,
                email,
            })
            .collect(),
        emoji: g.emoji,
        hidden: g.hidden,
    })
}

/// Delete a contact group from the server + local cache.
pub async fn delete_contact_group(group_id: String, cache: &Cache) -> Result<(), UnkaiError> {
    delete_contact(group_id, cache).await
}

/// Local-only "hide this group" toggle — drives the contacts
/// sidebar's hidden state and excludes the group from the
/// AddressAutocomplete search.
pub fn set_contact_group_hidden(
    group_id: String,
    hidden: bool,
    cache: &Cache,
) -> Result<(), UnkaiError> {
    cache
        .set_contact_group_hidden(&group_id, hidden)
        .map_err(UnkaiError::from)
}

/// Local-only emoji avatar overlay for a group.  `None` clears
/// it back to the initials fallback.
pub fn set_contact_group_emoji(
    group_id: String,
    emoji: Option<String>,
    cache: &Cache,
) -> Result<(), UnkaiError> {
    let val = emoji.as_deref().filter(|s| !s.is_empty());
    cache
        .set_contact_group_emoji(&group_id, val)
        .map_err(UnkaiError::from)
}

/// A trimmed-down addressbook record for the UI's "save new contact
/// to…" dropdown. We don't ship ctags or sync tokens — those are
/// sync-layer bookkeeping the frontend has no business touching.
#[derive(Debug, Clone, Serialize)]
pub struct AddressbookSummary {
    pub path: String,
    pub name: String,
    pub display_name: Option<String>,
}

/// List the user's addressbooks on a Nextcloud account. Used by
/// the Contacts view to populate a target-addressbook dropdown
/// when creating a new contact. Hits the server (PROPFIND) because
/// the list can change between logins and we want a fresh view.
pub async fn list_nextcloud_addressbooks(
    nc_id: String,
    cache: &Cache,
) -> Result<Vec<AddressbookSummary>, UnkaiError> {
    let account = load_dav_account(cache, &nc_id).await?;
    // A local source has exactly the one addressbook seeded at add
    // time (#413) — nothing to probe.
    if account.is_local() {
        return Ok(vec![AddressbookSummary {
            path: format!("local://{nc_id}/{LOCAL_ADDRESSBOOK_NAME}"),
            name: LOCAL_ADDRESSBOOK_NAME.to_string(),
            display_name: Some("Contacts".to_string()),
        }]);
    }
    let app_password = credentials::get_nextcloud_password(&nc_id)?;
    let books: Vec<Addressbook> = list_addressbooks(
        &account.carddav_home_url(),
        &account.username,
        &app_password,
        &account.trusted_certs,
    )
    .await?;
    Ok(books
        .into_iter()
        .map(|b| AddressbookSummary {
            path: b.path,
            name: b.name,
            display_name: b.display_name,
        })
        .collect())
}

/// Fold a `ContactInput` into the shape `build_vcard` expects. The
/// UID is pulled from the caller because the two code paths (create
/// vs. update) source it differently — a fresh UUID vs. the cached
/// one.
pub fn input_to_parsed(uid: &str, input: &ContactInput) -> ParsedVcard {
    // Auto-derive FN from the structured-name parts when the
    // user filled them in but left `display_name` blank — same
    // convention every desktop contacts app uses (RFC 6350 §6.2.1
    // requires FN, but the form lets users type only the broken-
    // out pieces).  When both are present, `display_name` from
    // the form wins so an explicit override is honoured.
    let derived_fn = input
        .structured_name
        .as_ref()
        .map(|n| {
            [
                n.prefix.trim(),
                n.given.trim(),
                n.additional.trim(),
                n.family.trim(),
                n.suffix.trim(),
            ]
            .iter()
            .filter(|p| !p.is_empty())
            .copied()
            .collect::<Vec<&str>>()
            .join(" ")
        })
        .unwrap_or_default();
    let fn_value = if !input.display_name.trim().is_empty() {
        input.display_name.clone()
    } else if !derived_fn.is_empty() {
        derived_fn
    } else {
        String::new()
    };
    ParsedVcard {
        uid: uid.to_string(),
        display_name: fn_value,
        emails: input
            .emails
            .iter()
            .map(|e| unkai_carddav::VcardEmail {
                kind: e.kind.clone(),
                value: e.value.clone(),
            })
            .collect(),
        phones: input
            .phones
            .iter()
            .map(|p| unkai_carddav::VcardPhone {
                kind: p.kind.clone(),
                value: p.value.clone(),
            })
            .collect(),
        organization: non_empty(&input.organization),
        photo_mime: non_empty(&input.photo_mime),
        photo_data: input.photo_data.clone(),
        title: non_empty(&input.title),
        birthday: non_empty(&input.birthday),
        note: non_empty(&input.note),
        addresses: input
            .addresses
            .as_ref()
            .map(|list| {
                list.iter()
                    .map(|a| unkai_carddav::VcardAddress {
                        kind: a.kind.clone(),
                        street: a.street.clone(),
                        locality: a.locality.clone(),
                        region: a.region.clone(),
                        postal_code: a.postal_code.clone(),
                        country: a.country.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        urls: input.urls.clone().unwrap_or_default(),
        kind: String::new(),
        members: Vec::new(),
        categories: input.categories.clone().unwrap_or_default(),
        // ── #143 ─────────────────────────────────────────────
        structured_name: input
            .structured_name
            .as_ref()
            .map(|n| unkai_carddav::VcardStructuredName {
                family: n.family.clone(),
                given: n.given.clone(),
                additional: n.additional.clone(),
                prefix: n.prefix.clone(),
                suffix: n.suffix.clone(),
            })
            .unwrap_or_default(),
        nickname: non_empty(&input.nickname),
        anniversary: non_empty(&input.anniversary),
        gender: non_empty(&input.gender),
        impp: input
            .impp
            .as_ref()
            .map(|list| {
                list.iter()
                    .map(|i| unkai_carddav::VcardImpp {
                        kind: i.kind.clone(),
                        value: i.value.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        role: non_empty(&input.role),
        languages: input.languages.clone().unwrap_or_default(),
        geo: non_empty(&input.geo),
        timezone: non_empty(&input.timezone),
        keys: input.keys.clone().unwrap_or_default(),
    }
}

/// Normalise an optional scalar form field: the UI sends the empty
/// string for "no value" (see the empty-string-clears contract on
/// `update_contact`), and the vCard builder shouldn't emit an empty
/// property line for it on the create path.
fn non_empty(v: &Option<String>) -> Option<String> {
    v.as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Build a `ContactRow` from a freshly-PUT vCard's outcome. Extracted
/// so create/update both ship the same set of extended fields
/// (addresses, birthday, urls, note, title) into the cache.
pub fn parsed_to_row(
    href: &str,
    etag: &str,
    uid: &str,
    parsed: &ParsedVcard,
    vcard_raw: String,
) -> ContactRow {
    ContactRow {
        href: href.to_string(),
        etag: etag.to_string(),
        vcard_uid: uid.to_string(),
        display_name: parsed.display_name.clone(),
        emails: parsed
            .emails
            .iter()
            .map(|e| unkai_core::models::ContactEmail {
                kind: e.kind.clone(),
                value: e.value.clone(),
            })
            .collect(),
        phones: parsed
            .phones
            .iter()
            .map(|p| unkai_core::models::ContactPhone {
                kind: p.kind.clone(),
                value: p.value.clone(),
            })
            .collect(),
        organization: parsed.organization.clone(),
        photo_mime: parsed.photo_mime.clone(),
        photo_data: parsed.photo_data.clone(),
        title: parsed.title.clone(),
        birthday: parsed.birthday.clone(),
        note: parsed.note.clone(),
        addresses: parsed
            .addresses
            .iter()
            .map(|a| unkai_core::models::ContactAddress {
                kind: a.kind.clone(),
                street: a.street.clone(),
                locality: a.locality.clone(),
                region: a.region.clone(),
                postal_code: a.postal_code.clone(),
                country: a.country.clone(),
            })
            .collect(),
        urls: parsed.urls.clone(),
        vcard_raw,
        kind: parsed.kind.clone(),
        member_uids: parsed.members.clone(),
        categories: parsed.categories.clone(),
    }
}

/// #143: re-parse a cached vCard body and fill in the extended
/// vCard 4 fields the cache schema doesn't store as dedicated
/// columns (structured-name parts, nickname, anniversary, gender,
/// impp, role, languages, geo, timezone, keys).  Round-tripping
/// through the cached body avoids a schema migration; cost is one
/// parse per contact, which is negligible (the parser is
/// microseconds for a typical vCard).  When parsing fails —
/// corrupt cached body, malformed server data, etc. — the fields
/// keep their defaults so the rest of the contact still renders.
///
/// Used both for single rows freshly written by a save
/// (`row_to_contact`) and as the hydrate closure `get_contacts`
/// injects into `Cache::list_contacts` (#523 — the list is what
/// repopulates the edit form, so leaving these defaulted there
/// made the form render empty and the *next* save clear the
/// fields on the server).
pub fn hydrate_extended_vcard_fields(contact: &mut Contact, vcard_raw: &str) {
    let Ok(parsed) = unkai_carddav::parse_vcard(vcard_raw) else {
        return;
    };
    contact.structured_name = unkai_core::models::StructuredName {
        family: parsed.structured_name.family,
        given: parsed.structured_name.given,
        additional: parsed.structured_name.additional,
        prefix: parsed.structured_name.prefix,
        suffix: parsed.structured_name.suffix,
    };
    contact.nickname = parsed.nickname;
    contact.anniversary = parsed.anniversary;
    contact.gender = parsed.gender;
    contact.impp = parsed
        .impp
        .into_iter()
        .map(|i| unkai_core::models::ContactImpp {
            kind: i.kind,
            value: i.value,
        })
        .collect();
    contact.role = parsed.role;
    contact.languages = parsed.languages;
    contact.geo = parsed.geo;
    contact.timezone = parsed.timezone;
    contact.keys = parsed.keys;
}

/// Hydrate a freshly-written `ContactRow` into a UI-facing
/// `Contact`. The composite id has to match the one the store
/// uses internally (`{nc_account_id}::{vcard_uid}`) so the next
/// `get_contacts` call returns the same record.
pub fn row_to_contact(nc_account_id: &str, addressbook: &str, row: &ContactRow) -> Contact {
    let mut contact = Contact {
        id: format!("{nc_account_id}::{}", row.vcard_uid),
        nextcloud_account_id: nc_account_id.to_string(),
        addressbook: addressbook.to_string(),
        display_name: row.display_name.clone(),
        email: row.emails.clone(),
        phone: row.phones.clone(),
        organization: row.organization.clone(),
        photo_mime: row.photo_mime.clone(),
        photo_data: row.photo_data.clone(),
        title: row.title.clone(),
        birthday: row.birthday.clone(),
        note: row.note.clone(),
        addresses: row.addresses.clone(),
        urls: row.urls.clone(),
        kind: row.kind.clone(),
        categories: row.categories.clone(),
        structured_name: unkai_core::models::StructuredName::default(),
        nickname: None,
        anniversary: None,
        gender: None,
        impp: Vec::new(),
        role: None,
        languages: Vec::new(),
        geo: None,
        timezone: None,
        keys: Vec::new(),
    };
    hydrate_extended_vcard_fields(&mut contact, &row.vcard_raw);
    contact
}

pub fn load_contact_handle(
    cache: &Cache,
    contact_id: &str,
) -> Result<ContactServerHandle, UnkaiError> {
    cache
        .get_contact_server_handle(contact_id)
        .map_err(UnkaiError::from)?
        .ok_or_else(|| {
            UnkaiError::Other(format!(
                "contact '{contact_id}' is not in the local cache — refresh and try again"
            ))
        })
}

#[cfg(test)]
pub mod vcard_key_decode_tests {
    use super::{
        Cache, ContactRow, decode_vcard_key_value, decode_vcard_smime_cert_value, get_contacts,
    };
    use unkai_carddav::unescape_text;

    #[test]
    fn unescape_round_trips_armored_newlines() {
        // The vCard writer turns real newlines into `\n` literals.
        // Unescape must turn them back so rpgp sees a clean
        // PEM-style block.
        let escaped = "-----BEGIN PGP PUBLIC KEY BLOCK-----\\n\\nABCD\\n-----END PGP PUBLIC KEY BLOCK-----\\n";
        let got = unescape_text(escaped);
        assert_eq!(
            got,
            "-----BEGIN PGP PUBLIC KEY BLOCK-----\n\nABCD\n-----END PGP PUBLIC KEY BLOCK-----\n"
        );
    }

    #[test]
    fn unescape_preserves_double_backslash_n() {
        // A literal backslash followed by `n` must NOT collapse to a
        // newline — that's `\\` + `n`, two characters, which the
        // writer emits as `\\\\n` (four chars: backslash, backslash,
        // backslash, n).  After one unescape pass we get the
        // original literal `\n` (backslash + n).
        assert_eq!(unescape_text("\\\\n"), "\\n");
    }

    #[test]
    fn unescape_handles_data_uri_separators() {
        // `data:application/pgp-keys;base64,…` writes with `\;` and
        // `\,` escapes; unescape restores the raw URI form.
        let escaped = "data:application/pgp-keys\\;base64\\,AAAA";
        assert_eq!(
            unescape_text(escaped),
            "data:application/pgp-keys;base64,AAAA"
        );
    }

    #[test]
    fn unescape_lone_trailing_backslash_is_preserved() {
        assert_eq!(unescape_text("abc\\"), "abc\\");
    }

    #[test]
    fn unescape_unknown_escape_is_preserved() {
        // `\?` isn't a recognised escape; emit both characters
        // verbatim rather than swallowing the `?`.
        assert_eq!(unescape_text("a\\?b"), "a\\?b");
    }

    #[test]
    fn decode_armored_with_escapes_yields_clean_bytes() {
        // End-to-end: the value the carddav layer hands us has
        // escaped newlines, but the bytes we return to
        // `unkai_crypto::parse_public_key` must have real `\n`s.
        let escaped = "-----BEGIN PGP PUBLIC KEY BLOCK-----\\n\\nABCD\\n-----END PGP PUBLIC KEY BLOCK-----\\n";
        let bytes = decode_vcard_key_value(escaped).expect("must decode");
        let s = std::str::from_utf8(&bytes).unwrap();
        assert!(
            s.contains("\n\n"),
            "armored body must contain real newlines, got: {s:?}"
        );
    }

    #[test]
    fn decode_data_uri_with_escaped_separators_decodes_base64() {
        // Same `data:` shape Nextcloud Contacts writes, escaped
        // through the vCard layer.  Base64 of `hello` is `aGVsbG8=`.
        let escaped = "data:application/pgp-keys\\;base64\\,aGVsbG8=";
        let bytes = decode_vcard_key_value(escaped).expect("must decode");
        assert_eq!(bytes, b"hello");
    }

    // --- S/MIME (X.509) routing (#338) -----------------------------------

    #[test]
    fn smime_decoder_takes_x509_user_cert_data_uri() {
        // `application/x-x509-user-cert` is the media type CardDAV
        // servers emit for an S/MIME cert.  Base64 of `cert!` is
        // `Y2VydCE=`.
        let escaped = "data:application/x-x509-user-cert\\;base64\\,Y2VydCE=";
        let bytes = decode_vcard_smime_cert_value(escaped).expect("must decode as S/MIME");
        assert_eq!(bytes, b"cert!");
    }

    #[test]
    fn smime_decoder_takes_pkcs7_and_pkix_cert_data_uris() {
        // The other two X.509 media types we accept.  Base64 of `x` is
        // `eA==`.
        for header in ["application/pkcs7-mime", "application/pkix-cert"] {
            let uri = format!("data:{header};base64,eA==");
            let bytes = decode_vcard_smime_cert_value(&uri)
                .unwrap_or_else(|| panic!("{header} must route to S/MIME"));
            assert_eq!(bytes, b"x");
        }
    }

    #[test]
    fn smime_decoder_takes_inline_certificate_pem() {
        // Inline PEM cert routes to the S/MIME decoder, not the PGP one.
        let pem = "-----BEGIN CERTIFICATE-----\\nQUJDRA==\\n-----END CERTIFICATE-----\\n";
        let bytes = decode_vcard_smime_cert_value(pem).expect("must decode inline PEM cert");
        let s = std::str::from_utf8(&bytes).unwrap();
        assert!(s.starts_with("-----BEGIN CERTIFICATE-----"));
        assert!(s.contains('\n'), "escaped newlines must be restored");
    }

    #[test]
    fn the_two_decoders_are_mutually_exclusive() {
        // A PGP key value yields PGP bytes but NOT S/MIME bytes, and an
        // X.509 cert value yields S/MIME bytes but NOT PGP bytes — so
        // the two auto-import passes never double-process one `KEY:`.
        let pgp = "data:application/pgp-keys;base64,aGVsbG8=";
        assert!(decode_vcard_key_value(pgp).is_some());
        assert!(decode_vcard_smime_cert_value(pgp).is_none());

        let smime = "data:application/x-x509-user-cert;base64,Y2VydCE=";
        assert!(decode_vcard_smime_cert_value(smime).is_some());
        assert!(decode_vcard_key_value(smime).is_none());
    }

    #[test]
    fn untyped_data_uri_stays_pgp_for_backcompat() {
        // An untyped `data:;base64,…` predates X.509 support and must
        // keep routing to PGP (the #57 default) — not silently divert
        // existing recipient keys into the cert cache.
        let untyped = "data:;base64,aGVsbG8=";
        assert!(decode_vcard_key_value(untyped).is_some());
        assert!(decode_vcard_smime_cert_value(untyped).is_none());
    }

    // --- Extended-field hydration (#523) ---------------------------------

    #[test]
    fn get_contacts_recovers_extended_vcard_fields_from_the_cache() {
        // Regression for #523: the contacts list is what repopulates
        // the edit form, so gender / languages / nickname etc. must
        // survive the cache round-trip — a stripped list made the
        // form look unsaved and the next save cleared the fields on
        // the server.
        let cache = Cache::open_in_memory().expect("in-memory cache");
        let vcard_raw = concat!(
            "BEGIN:VCARD\r\n",
            "VERSION:4.0\r\n",
            "UID:u-ext\r\n",
            "FN:Alex Morgan\r\n",
            "NICKNAME:Alex\r\n",
            "GENDER:F\r\n",
            "LANG:de\r\n",
            "LANG:en\r\n",
            "END:VCARD\r\n"
        );
        cache
            .apply_contact_delta(
                "nc1",
                "contacts",
                None,
                &[ContactRow {
                    href: "/dav/u-ext.vcf".into(),
                    etag: "etag-1".into(),
                    vcard_uid: "u-ext".into(),
                    display_name: "Alex Morgan".into(),
                    emails: Vec::new(),
                    phones: Vec::new(),
                    organization: None,
                    photo_mime: None,
                    photo_data: None,
                    title: None,
                    birthday: None,
                    note: None,
                    addresses: Vec::new(),
                    urls: Vec::new(),
                    vcard_raw: vcard_raw.into(),
                    kind: String::new(),
                    member_uids: Vec::new(),
                    categories: Vec::new(),
                }],
                &[],
                Some("t1"),
                None,
            )
            .expect("apply delta");

        let contacts = get_contacts(Some("nc1".into()), &cache).expect("list contacts");
        assert_eq!(contacts.len(), 1);
        let c = &contacts[0];
        assert_eq!(c.nickname.as_deref(), Some("Alex"));
        assert_eq!(c.gender.as_deref(), Some("F"));
        assert_eq!(c.languages, vec!["de".to_string(), "en".to_string()]);
    }
}
