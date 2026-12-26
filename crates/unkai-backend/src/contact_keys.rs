//! OpenPGP keys and S/MIME certificates that are stored on contacts.

/// A key from a contact, ready to use.
pub enum ContactKey {
    Pgp(Box<unkai_crypto::PublicKey>),
    Smime(unkai_crypto::Certificate),
}

impl ContactKey {
    /// Read a vCard `KEY:` value.  `None` if it is a link or unreadable.
    pub fn from_vcard(value: &str) -> Option<Self> {
        let key = match classify_vcard_key_value(value)? {
            VcardKeyMaterial::Pgp(bytes) => {
                unkai_crypto::parse_public_key(&bytes).map(|key| Self::Pgp(Box::new(key)))
            }
            VcardKeyMaterial::Smime(bytes) => unkai_crypto::parse_der_cert(&bytes)
                .or_else(|_| unkai_crypto::parse_pem_cert(&bytes))
                .map(Self::Smime),
        };
        key.map_err(|e| tracing::warn!("Skipping the unreadable key of a contact: {e}"))
            .ok()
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
enum VcardKeyMaterial {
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
fn classify_vcard_key_value(value: &str) -> Option<VcardKeyMaterial> {
    use base64::Engine;

    let unescaped = unkai_core::content_line::unescape(value);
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

#[cfg(test)]
mod tests {
    use super::*;
    use unkai_core::content_line::unescape as unescape_text;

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

    fn decode_vcard_key_value(value: &str) -> Option<Vec<u8>> {
        match classify_vcard_key_value(value)? {
            VcardKeyMaterial::Pgp(bytes) => Some(bytes),
            VcardKeyMaterial::Smime(_) => None,
        }
    }

    fn decode_vcard_smime_cert_value(value: &str) -> Option<Vec<u8>> {
        match classify_vcard_key_value(value)? {
            VcardKeyMaterial::Smime(bytes) => Some(bytes),
            VcardKeyMaterial::Pgp(_) => None,
        }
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
}
