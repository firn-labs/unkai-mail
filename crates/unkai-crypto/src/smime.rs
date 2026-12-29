//! S/MIME (RFC 8551 / RFC 5652 CMS) sign / verify / encrypt / decrypt
//! operations on X.509 certificate chains.
//!
//! This module is the X.509-based counterpart to [`crate::ops`]'s
//! OpenPGP primitives.  Public surface, error shape, and signature-
//! status semantics mirror that module deliberately — the cache layer
//! and the Tauri IPC boundary should be able to handle either stack
//! through the same enum (`Protection`, `SignatureStatus`) and the
//! same general "armored bytes in, status enum out" calling
//! convention.
//!
//! ## What this module does NOT do
//!
//! - **MIME wrapping.** RFC 8551 says "wrap the CMS bytes in
//!   `application/pkcs7-mime; smime-type=enveloped-data`" (or the
//!   `multipart/signed` shape for sign-only).  Building that MIME
//!   wrapper belongs with the SMTP send path and the IMAP receive
//!   parser, which already own MIME assembly.  This module hands
//!   back **raw DER CMS bytes**; the protocol crates wrap them.
//! - **MIME canonicalisation.**  The receive path hands [`smime_verify`]
//!   the exact on-the-wire bytes of the signed part and we verify them
//!   with the `BINARY` flag (no OpenSSL re-canonicalisation), so this
//!   module never reasons about CRLF normalisation — that's the protocol
//!   crates' concern on both the send and receive sides.
//! - **`.p7s` vs `.p7m` distinction at this layer.**  Detached vs
//!   opaque signing is the MIME wrapper's concern.  We always emit
//!   detached signatures from [`smime_sign`] (matching the
//!   `multipart/signed` shape RFC 8551 §3.4 prefers) and always
//!   produce `EnvelopedData` from [`smime_encrypt`] (the
//!   `pkcs7-mime; smime-type=enveloped-data` shape).
//!
//! ## Algorithm choices (RFC 8551 §2.7)
//!
//! - Content encryption: **AES-256-CBC**.  RFC 8551 §2.7.1 mandates
//!   AES-128-CBC at minimum and recommends AES-256-CBC; we pick the
//!   stronger one to match the PGP layer's AES-256.
//! - Key transport: **RSA** (via the recipient's RSA public key in
//!   their X.509 cert).  RFC 8551 §2.7 mandates RSA at minimum.
//! - Digest: **SHA-256**.  RFC 8551 §2.7.2 mandates SHA-256 at
//!   minimum, matches our PGP layer's choice.
//!
//! When EC certs become more common in the wild we can extend the
//! cert wrapper to dispatch on key algorithm; for now we lean on
//! OpenSSL's internal cipher selection (it picks the right key
//! transport for the recipient cert's algorithm automatically).
//!
//! See [issue #338](https://github.com/firn-labs/unkai-mail/issues/338).

use std::sync::OnceLock;

use openssl::asn1::Asn1Time;
use openssl::cms::{CMSOptions, CmsContentInfo};
use openssl::hash::MessageDigest;
use openssl::nid::Nid;
use openssl::pkcs7::Pkcs7;
use openssl::pkey::{PKey, Private};
use openssl::stack::{Stack, StackRef};
use openssl::symm::Cipher;
use openssl::x509::store::{X509Store, X509StoreBuilder, X509StoreRef};
use openssl::x509::{X509, X509NameRef};
use unkai_core::UnkaiError;

use crate::pkcs12;
use crate::types::SignatureStatus;

/// A recipient's (or our own) X.509 certificate.
///
/// Wraps OpenSSL's [`X509`] to keep the rest of the workspace from
/// depending on the `openssl` crate directly — every other crate
/// touches certificates through this façade so we can swap the
/// implementation later without churning callers.
#[derive(Debug, Clone)]
pub struct Certificate {
    inner: X509,
}

impl Certificate {
    /// SHA-256 fingerprint of the DER-encoded certificate, uppercase
    /// hex with colons (the form `openssl x509 -fingerprint -sha256`
    /// emits and most OS keychains display).  Used as the cache key
    /// in the future `smime_certs` table and as the human-readable
    /// identifier shown under each contact.
    pub fn fingerprint(&self) -> String {
        // `digest` on an X509 hashes the DER encoding — exactly the
        // semantics every X.509 tool uses for the displayed fingerprint.
        match self.inner.digest(MessageDigest::sha256()) {
            Ok(bytes) => bytes
                .iter()
                .map(|b| format!("{b:02X}"))
                .collect::<Vec<_>>()
                .join(":"),
            // OpenSSL refusing to digest a parsed X509 is so unusual
            // (the bytes already round-tripped through ASN.1) that
            // we don't propagate it through this accessor — the worst
            // case is the UI showing "unknown" rather than crashing.
            Err(_) => "unknown".to_string(),
        }
    }

    /// Subject distinguished name as a single human-readable string,
    /// e.g. `"/CN=Alice Example/O=Example Corp"`.  Used in MailView's
    /// "signed by …" chip for S/MIME messages where the subject is
    /// what identifies the signer.
    pub fn subject_dn(&self) -> String {
        x509_name_to_string(self.inner.subject_name())
    }

    /// Issuer distinguished name in the same shape as [`Self::subject_dn`].
    /// Useful for the trust-model UI later (showing which CA issued the
    /// cert) and for the SignatureStatus chip's "issued by …" tooltip.
    pub fn issuer_dn(&self) -> String {
        x509_name_to_string(self.inner.issuer_name())
    }

    /// Primary email address from the Subject Alternative Name extension
    /// (`rfc822Name`).  RFC 8551 §3 mandates that an S/MIME signing /
    /// encrypting cert bind its email through SAN rather than the
    /// historical CN-as-email trick, so we read SAN.
    ///
    /// Returns the first SAN email entry; certs with multiple SAN emails
    /// (rare in practice) will need the wiring layer to fetch all of them
    /// via a future accessor.
    pub fn email(&self) -> Option<String> {
        self.inner
            .subject_alt_names()?
            .iter()
            .find_map(|name| name.email().map(|s| s.to_string()))
    }

    /// Is the certificate made out to this address?  It may name several.
    pub fn names_address(&self, address: &str) -> bool {
        // Old certificates have it in the subject instead.
        let subject = self
            .inner
            .subject_name()
            .entries_by_nid(Nid::PKCS9_EMAILADDRESS);
        let alternatives = self.inner.subject_alt_names();
        subject
            .filter_map(|entry| entry.data().to_string().ok())
            .chain(
                alternatives
                    .iter()
                    .flatten()
                    .filter_map(|name| name.email().map(str::to_string)),
            )
            .any(|email| unkai_core::address::addresses_match(&email, address))
    }

    /// Fails if nobody should encrypt to this certificate any more.
    pub fn check_encryption(&self) -> Result<(), UnkaiError> {
        if self.is_expired() {
            return Err(UnkaiError::Crypto(format!(
                "The certificate {} has expired. Ask the recipient for a new one.",
                self.subject_dn()
            )));
        }
        Ok(())
    }

    /// DER-encoded certificate bytes.  Used by the storage layer when
    /// persisting a cert into the future `smime_certs` table — we keep
    /// the canonical wire form so round-tripping through the database
    /// can't drift the fingerprint.
    pub fn to_der(&self) -> Result<Vec<u8>, UnkaiError> {
        self.inner
            .to_der()
            .map_err(|e| UnkaiError::Crypto(format!("Failed to serialize cert to DER: {e}")))
    }

    /// `true` when the cert is outside its validity window — expired
    /// (`notAfter` in the past) *or* not yet valid (`notBefore` in the
    /// future).  Used by [`smime_verify`]'s trust model to downgrade an
    /// otherwise-sound signature to [`SignatureStatus::ValidExpiredCert`]
    /// (amber) — anchor 1 keeps the OpenSSL `X509` behind this façade so
    /// the protocol crates never reach for `not_after()` themselves.
    ///
    /// A clock we can't read (OpenSSL failing to produce "now", which
    /// should never happen) conservatively reports *not* expired — we'd
    /// rather not flag a good signature on a transient error.
    pub fn is_expired(&self) -> bool {
        let now = match Asn1Time::days_from_now(0) {
            Ok(t) => t,
            Err(_) => return false,
        };
        let expired = matches!(
            self.inner.not_after().compare(&now),
            Ok(std::cmp::Ordering::Less)
        );
        let not_yet_valid = matches!(
            self.inner.not_before().compare(&now),
            Ok(std::cmp::Ordering::Greater)
        );
        expired || not_yet_valid
    }
}

/// Our own certificate paired with its private key — what `smime_sign`
/// and `smime_decrypt` need to perform private-key operations.
///
/// `chain` carries any intermediate CA certs that came alongside the
/// leaf in a `.p12` import.  We include them in the emitted CMS
/// `SignedData` so recipients can chain-validate without having to
/// fetch our issuer's cert out-of-band.
pub struct CertificateWithKey {
    leaf: X509,
    private_key: PKey<Private>,
    chain: Vec<X509>,
}

impl std::fmt::Debug for CertificateWithKey {
    /// Manual `Debug` impl that elides the private key.  Auto-derive
    /// would risk leaking key material through `tracing::debug!`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CertificateWithKey")
            .field("leaf_fingerprint", &self.leaf_certificate().fingerprint())
            .field("chain_len", &self.chain.len())
            .field("private_key", &"<redacted>")
            .finish()
    }
}

impl CertificateWithKey {
    /// A read-only view of the leaf cert — used wherever a caller has
    /// a `CertificateWithKey` and needs the public-side accessors
    /// (fingerprint, subject, email) without re-implementing them.
    pub fn leaf_certificate(&self) -> Certificate {
        Certificate {
            inner: self.leaf.clone(),
        }
    }

    /// SHA-256 fingerprint of the leaf cert.  Pairs with stored
    /// metadata in the UI exactly like [`crate::keys::PrivateKey::fingerprint`].
    pub fn fingerprint(&self) -> String {
        self.leaf_certificate().fingerprint()
    }
}

/// Parse a PEM-encoded X.509 certificate (the `-----BEGIN CERTIFICATE-----`
/// form most CAs hand out and most mail clients copy/paste).
pub fn parse_pem_cert(bytes: &[u8]) -> Result<Certificate, UnkaiError> {
    let inner = X509::from_pem(bytes)
        .map_err(|e| UnkaiError::Crypto(format!("Failed to parse PEM certificate: {e}")))?;
    Ok(Certificate { inner })
}

/// Parse a DER-encoded X.509 certificate (the binary form stored in
/// `.cer` / `.crt` files and embedded in CMS messages).
pub fn parse_der_cert(bytes: &[u8]) -> Result<Certificate, UnkaiError> {
    let inner = X509::from_der(bytes)
        .map_err(|e| UnkaiError::Crypto(format!("Failed to parse DER certificate: {e}")))?;
    Ok(Certificate { inner })
}

/// Parse a PKCS#12 (`.p12` / `.pfx`) envelope: the canonical bundle
/// that ships an S/MIME identity (leaf cert + private key + optional
/// CA chain), passphrase-encrypted.
///
/// Wrong-passphrase errors are mapped to a single user-friendly
/// `"Wrong PKCS#12 passphrase"` sentence so the UI can branch on it
/// without scraping OpenSSL's underlying message.  Any other parse
/// failure passes the OpenSSL error through verbatim in the
/// `UnkaiError::Crypto` body so logs stay useful.
///
/// Old exports with 40-bit RC2 are accepted too, see [`crate::pkcs12`].
pub fn parse_pkcs12(bytes: &[u8], passphrase: &str) -> Result<CertificateWithKey, UnkaiError> {
    let contents = pkcs12::open(bytes, passphrase).map_err(|e| {
        // OpenSSL surfaces a wrong PKCS#12 passphrase as one of several
        // related errors depending on the encryption mode the file uses
        // ("mac verify failure", "decrypt error", "wrong final block
        // length", …).  Collapse the common ones into a single sentence
        // the user can act on; anything else falls through with the
        // raw message so logs stay diagnostic.
        let raw = format!("{e}").to_lowercase();
        if raw.contains("mac verify") || raw.contains("decrypt") {
            UnkaiError::Crypto("Wrong PKCS#12 passphrase".into())
        } else {
            UnkaiError::Crypto(format!("Failed to parse PKCS#12 envelope: {e}"))
        }
    })?;

    let leaf = contents.leaf.ok_or_else(|| {
        UnkaiError::Crypto("PKCS#12 envelope is missing the leaf certificate".into())
    })?;
    let private_key = contents
        .private_key
        .ok_or_else(|| UnkaiError::Crypto("PKCS#12 envelope is missing the private key".into()))?;
    Ok(CertificateWithKey {
        leaf,
        private_key,
        chain: contents.chain,
    })
}

/// Produce a CMS `SignedData` *detached signature* over `payload`,
/// returned as DER bytes.  The wire shape is the inner half of
/// `multipart/signed; protocol="application/pkcs7-signature"` from
/// RFC 8551 §3.4 — the SMTP send path will base64-wrap this DER blob
/// into an `application/pkcs7-signature` MIME part.
///
/// The signer's leaf cert is embedded in the SignedData (per
/// RFC 5652 §5.1's `certificates` field convention) so a recipient
/// can identify us by the cert without having to fetch it out of
/// band.  Any intermediate CAs in `signer.chain` go along for the
/// ride.
pub fn smime_sign(payload: &[u8], signer: &CertificateWithKey) -> Result<Vec<u8>, UnkaiError> {
    let chain_stack = certs_to_stack(&signer.chain)?;
    // `DETACHED` produces the signature-only form (payload not embedded
    // in the CMS message).  `BINARY` skips OpenSSL's internal CR-LF
    // canonicalisation — the SMTP layer will own canonicalisation when
    // it wraps this signature into the outer multipart/signed envelope,
    // exactly like the PGP/MIME sign-only path does (see
    // `unkai_smtp::client::canonicalize_for_pgp_signing`).
    let cms = CmsContentInfo::sign(
        Some(&signer.leaf),
        Some(&signer.private_key),
        Some(&chain_stack),
        Some(payload),
        CMSOptions::DETACHED | CMSOptions::BINARY,
    )
    .map_err(|e| UnkaiError::Crypto(format!("CMS sign failed: {e}")))?;
    cms.to_der()
        .map_err(|e| UnkaiError::Crypto(format!("Failed to serialize CMS SignedData: {e}")))
}

/// Encrypt `plaintext` to one or more recipient certificates.  No
/// signature.  Returns CMS `EnvelopedData` DER bytes — the inner
/// half of `application/pkcs7-mime; smime-type=enveloped-data` per
/// RFC 8551 §3.2.
pub fn smime_encrypt(plaintext: &[u8], recipients: &[&Certificate]) -> Result<Vec<u8>, UnkaiError> {
    if recipients.is_empty() {
        return Err(UnkaiError::Crypto(
            "Cannot encrypt: no recipient certificates supplied".into(),
        ));
    }

    let certs: Vec<X509> = recipients.iter().map(|cert| cert.inner.clone()).collect();
    let stack = certs_to_stack(&certs)?;

    // AES-256-CBC is the RFC 8551 §2.7.1 SHOULD set — we match the
    // PGP layer's AES-256 here so both stacks use the same content
    // cipher strength.
    let cipher = Cipher::aes_256_cbc();
    let cms = CmsContentInfo::encrypt(&stack, plaintext, cipher, CMSOptions::BINARY)
        .map_err(|e| UnkaiError::Crypto(format!("CMS encrypt failed: {e}")))?;

    cms.to_der()
        .map_err(|e| UnkaiError::Crypto(format!("Failed to serialize CMS EnvelopedData: {e}")))
}

/// Decrypt a CMS `EnvelopedData` blob (DER) using the supplied
/// certificate + private key.  Signed content is one more CMS or MIME
/// layer inside the result, which the caller opens.
pub fn smime_decrypt(
    ciphertext: &[u8],
    decrypt_key: &CertificateWithKey,
) -> Result<Vec<u8>, UnkaiError> {
    let cms = CmsContentInfo::from_der(ciphertext)
        .map_err(|e| UnkaiError::Crypto(format!("Failed to parse CMS message: {e}")))?;
    cms.decrypt(&decrypt_key.private_key, &decrypt_key.leaf)
        .map_err(|e| {
            // The most common cause of CMS decrypt failing in practice
            // is "this message wasn't encrypted to my cert" — the user
            // has the cert but isn't on the recipient list (forwarded
            // mail, mis-directed envelope).  Surface a sentence the UI
            // can act on rather than dumping OpenSSL's stack.
            let raw = format!("{e}").to_lowercase();
            if raw.contains("no recipient") || raw.contains("recipient") {
                UnkaiError::Crypto(
                    "Decryption failed — this message wasn't encrypted to your certificate".into(),
                )
            } else {
                UnkaiError::Crypto(format!("CMS decrypt failed: {e}"))
            }
        })
}

/// Build an OpenSSL [`X509Store`] from the bundled Mozilla root CAs
/// (`webpki-root-certs`).  This is the trust anchor set [`smime_verify`]
/// checks a signing certificate's chain against.
///
/// We use the *bundled* Mozilla list rather than the OS trust store for
/// the same reason the TLS layer does (see the workspace `Cargo.toml`
/// note on `webpki-roots`): behaviour is then identical across
/// Win/Mac/Linux, and the vendored OpenSSL has no system trust directory
/// on Windows to fall back on anyway.
///
/// A root that fails to parse is skipped rather than aborting the whole
/// store — a single malformed entry shouldn't blind us to every other
/// CA.  Built once, as that parses about 150 certificates.
pub fn mozilla_trust_store() -> Result<&'static X509Store, UnkaiError> {
    static STORE: OnceLock<X509Store> = OnceLock::new();
    if let Some(store) = STORE.get() {
        return Ok(store);
    }
    let store = build_mozilla_trust_store()?;
    Ok(STORE.get_or_init(|| store))
}

fn build_mozilla_trust_store() -> Result<X509Store, UnkaiError> {
    let mut builder = X509StoreBuilder::new()
        .map_err(|e| UnkaiError::Crypto(format!("Failed to create X509 trust store: {e}")))?;
    for der in webpki_root_certs::TLS_SERVER_ROOT_CERTS {
        if let Ok(cert) = X509::from_der(der.as_ref()) {
            // Ignore a per-cert add failure for the same reason we skip a
            // parse failure: one bad root shouldn't sink the store.
            let _ = builder.add_cert(cert);
        }
    }
    Ok(builder.build())
}

/// Outcome of verifying an S/MIME signature: the graded status, and the
/// fingerprint of the signing certificate if we could tell which it is.
#[derive(Debug, Clone)]
pub struct SmimeVerifyOutcome {
    pub status: SignatureStatus,
    pub signer_fingerprint: Option<String>,
}

/// A sender can put any number of certificates into a signature.  Real
/// ones have the signer's and the CAs above it.
const MAX_EMBEDDED_CERTS: usize = 16;

/// Verify a CMS `SignedData` signature over `payload` and grade the
/// result against our trust model.  `held_certs` are the certs we already
/// hold for the sender (their `smime_certs` rows); `sender` is the
/// address the mail claims to be from; `trust_store` is the bundled CA
/// set from [`mozilla_trust_store`].
///
/// The [`SignatureStatus`] drives the UI's chip:
/// - `Valid` — signed with a cert we already hold for the sender, or with
///   one that chains to a bundled CA root *and* is made out to the sender.
/// - `SignerMismatch` — chains to a CA root, but belongs to someone else.
///   CAs give a certificate to anyone for their own address, so the chain
///   alone says nothing about the sender.
/// - `ValidExpiredCert` — the signing cert is outside its validity window.
/// - `ValidUntrustedIssuer` — neither held nor from a trusted CA.
/// - `Invalid` — the signature does not verify.
/// - `UnknownSigner` — we can't tell which certificate signed it.
///
/// ## How we find the signer
///
/// openssl's `CmsContentInfo` has no accessor for the signer.  But with
/// `NOINTERN` it only accepts the certs we pass, so we pass them one at a
/// time: first the held ones, then those embedded in the signature.
///
/// All passes use `DETACHED | BINARY`: the caller hands us the exact
/// on-the-wire signed bytes, and `BINARY` tells OpenSSL not to
/// re-canonicalise them — we verify precisely what the signer hashed.
pub fn smime_verify(
    payload: &[u8],
    signature: &[u8],
    held_certs: &[&Certificate],
    sender: &str,
    trust_store: &X509StoreRef,
) -> Result<SmimeVerifyOutcome, UnkaiError> {
    // A malformed blob is a protocol error, not a wrong signature.
    CmsContentInfo::from_der(signature)
        .map_err(|e| UnkaiError::Crypto(format!("Failed to parse CMS signature: {e}")))?;

    let detached = CMSOptions::DETACHED | CMSOptions::BINARY;
    let signed_by = |cert: &Certificate, store: Option<&X509StoreRef>| {
        let only = certs_to_stack(std::slice::from_ref(&cert.inner))?;
        let flags = match store {
            Some(_) => detached | CMSOptions::NOINTERN,
            None => detached | CMSOptions::NOINTERN | CMSOptions::NO_SIGNER_CERT_VERIFY,
        };
        cms_verify_result(signature, payload, Some(&only), store, flags).map(|r| r.is_ok())
    };
    let outcome = |status, cert: Option<&Certificate>| SmimeVerifyOutcome {
        status,
        signer_fingerprint: cert.map(Certificate::fingerprint),
    };

    for cert in held_certs {
        if signed_by(cert, None)? {
            let status = if cert.is_expired() {
                SignatureStatus::ValidExpiredCert
            } else {
                SignatureStatus::Valid
            };
            return Ok(outcome(status, Some(cert)));
        }
    }

    for cert in &embedded_certs(signature) {
        if !signed_by(cert, None)? {
            continue;
        }
        let status = if cert.is_expired() {
            SignatureStatus::ValidExpiredCert
        } else if !signed_by(cert, Some(trust_store))? {
            SignatureStatus::ValidUntrustedIssuer
        } else if cert.names_address(sender) {
            SignatureStatus::Valid
        } else {
            SignatureStatus::SignerMismatch
        };
        return Ok(outcome(status, Some(cert)));
    }

    let math_only = detached | CMSOptions::NO_SIGNER_CERT_VERIFY;
    let status = match cms_verify_result(signature, payload, None, None, math_only)? {
        // Correct, but by several signers or one we can't name.
        Ok(()) => SignatureStatus::UnknownSigner,
        Err(msg) => {
            // OpenSSL returns an `Err` for both "data tampered" and "no
            // signer certificate present".  We match precise phrases
            // rather than a bare "signer", because a genuine digest
            // mismatch surfaces as "signerInfo … verification failure".
            let lower = msg.to_lowercase();
            let missing_signer = lower.contains("no signer")
                || lower.contains("signer certificate not found")
                || lower.contains("unable to find")
                || lower.contains("no matching signer");
            if missing_signer {
                SignatureStatus::UnknownSigner
            } else {
                SignatureStatus::Invalid
            }
        }
    };
    Ok(outcome(status, None))
}

/// The certificates inside a signature.  Empty if it names its signer in
/// a way the older PKCS#7 format doesn't know.
fn embedded_certs(signature: &[u8]) -> Vec<Certificate> {
    let Ok(pkcs7) = Pkcs7::from_der(signature) else {
        return Vec::new();
    };
    let certs = pkcs7.signed().and_then(|signed| signed.certificates());
    certs
        .iter()
        .flat_map(|certs| certs.iter())
        .take(MAX_EMBEDDED_CERTS)
        .map(|cert| Certificate {
            inner: cert.to_owned(),
        })
        .collect()
}

/// Take the content out of an opaque-signed CMS `SignedData` message.
/// Checks nothing: pass the content and the same bytes to
/// [`smime_verify`] for the signature's status.
pub fn smime_signed_content(signed: &[u8]) -> Result<Vec<u8>, UnkaiError> {
    let mut cms = CmsContentInfo::from_der(signed)
        .map_err(|e| UnkaiError::Crypto(format!("Failed to parse CMS message: {e}")))?;
    let mut content = Vec::new();
    let flags = CMSOptions::BINARY
        | CMSOptions::NO_SIGNER_CERT_VERIFY
        | CMSOptions::NO_ATTR_VERIFY
        | CMSOptions::NO_CONTENT_VERIFY;
    cms.verify(None, None, None, Some(&mut content), flags)
        .map_err(|e| UnkaiError::Crypto(format!("Failed to read the signed message: {e}")))?;
    Ok(content)
}

/// Run one CMS verify attempt.  The inner result is OpenSSL's answer.
/// Parses the signature again, so that attempts don't share state.
fn cms_verify_result(
    signature: &[u8],
    payload: &[u8],
    certs: Option<&StackRef<X509>>,
    store: Option<&X509StoreRef>,
    flags: CMSOptions,
) -> Result<Result<(), String>, UnkaiError> {
    let mut cms = CmsContentInfo::from_der(signature)
        .map_err(|e| UnkaiError::Crypto(format!("Failed to parse CMS signature: {e}")))?;
    Ok(cms
        .verify(certs, store, Some(payload), None, flags)
        .map_err(|e| e.to_string()))
}

/// Collect a slice of X.509 certificates into an OpenSSL `Stack<X509>`.
/// Used in both the sign and verify paths; factored out so the cloning
/// boilerplate (X509 doesn't impl `Copy` and `Stack::push` consumes by
/// value) lives in one place.
fn certs_to_stack(certs: &[X509]) -> Result<Stack<X509>, UnkaiError> {
    let mut stack: Stack<X509> = Stack::new()
        .map_err(|e| UnkaiError::Crypto(format!("Failed to create cert stack: {e}")))?;
    for cert in certs {
        stack
            .push(cert.clone())
            .map_err(|e| UnkaiError::Crypto(format!("Failed to push cert: {e}")))?;
    }
    Ok(stack)
}

/// Build a `/CN=…/O=…/`-style string from an X.509 name.  OpenSSL has
/// no public `oneline()` binding for X509Name in the Rust crate, so we
/// walk the entries and assemble the OID-short-name + value pairs
/// ourselves.  Non-UTF-8 entry values fall back to `?` rather than
/// failing the whole call — a malformed DN should still surface a
/// best-effort string in the UI rather than crash.
fn x509_name_to_string(name: &X509NameRef) -> String {
    let mut out = String::new();
    for entry in name.entries() {
        let short_name = entry.object().nid().short_name().unwrap_or("?");
        let value = entry.data().to_string().unwrap_or_else(|_| "?".to_string());
        out.push('/');
        out.push_str(short_name);
        out.push('=');
        out.push_str(&value);
    }
    if out.is_empty() { "/".to_string() } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openssl::asn1::Asn1Time;
    use openssl::bn::BigNum;
    use openssl::pkcs12::Pkcs12;
    use openssl::rsa::Rsa;
    use openssl::x509::extension::{BasicConstraints, SubjectAlternativeName};
    use openssl::x509::{X509Builder, X509NameBuilder};

    /// Generate a self-signed RSA-2048 cert with the supplied common name
    /// and binding email, valid for one year.  Mirrors the PGP test
    /// helper `make_test_keypair` — slow (~1s for RSA generation) but
    /// gives each test a fresh independent identity.
    ///
    /// We deliberately keep the cert self-signed rather than wiring up a
    /// test CA: this first chunk's `smime_verify` uses fingerprint-based
    /// trust (`NOINTERN`), so chain construction isn't exercised.  When
    /// the trust-model sub-chunk lands it'll bring its own test CA
    /// fixture for the chain-verify path.
    fn make_test_cert(common_name: &str, email: &str) -> CertificateWithKey {
        let rsa = Rsa::generate(2048).expect("test: generate RSA-2048");
        let pkey = PKey::from_rsa(rsa).expect("test: wrap RSA as PKey");

        let mut name_builder = X509NameBuilder::new().expect("test: name builder");
        name_builder
            .append_entry_by_text("CN", common_name)
            .expect("test: set CN");
        name_builder
            .append_entry_by_text("O", "Test")
            .expect("test: set O");
        let name = name_builder.build();

        let mut cert_builder = X509Builder::new().expect("test: cert builder");
        cert_builder.set_version(2).expect("test: set v3");

        // Serial is arbitrary for self-signed test certs; just needs to be
        // a positive integer (RFC 5280 §4.1.2.2).
        let serial = BigNum::from_u32(1)
            .expect("test: serial bn")
            .to_asn1_integer()
            .expect("test: serial asn1");
        cert_builder
            .set_serial_number(&serial)
            .expect("test: set serial");

        cert_builder.set_subject_name(&name).expect("test: subject");
        cert_builder
            .set_issuer_name(&name)
            .expect("test: issuer (self-signed)");
        cert_builder.set_pubkey(&pkey).expect("test: set pubkey");

        let not_before = Asn1Time::days_from_now(0).expect("test: not_before");
        let not_after = Asn1Time::days_from_now(365).expect("test: not_after");
        cert_builder
            .set_not_before(&not_before)
            .expect("test: set not_before");
        cert_builder
            .set_not_after(&not_after)
            .expect("test: set not_after");

        // SAN with the email — RFC 8551 §3 requires the binding email
        // to live in SAN rfc822Name, not CN.  Our `Certificate::email`
        // accessor walks SAN, so the test exercises that path.
        let san = SubjectAlternativeName::new()
            .email(email)
            .build(&cert_builder.x509v3_context(None, None))
            .expect("test: build SAN");
        cert_builder
            .append_extension(san)
            .expect("test: append SAN");

        cert_builder
            .sign(&pkey, MessageDigest::sha256())
            .expect("test: self-sign");
        let cert = cert_builder.build();

        CertificateWithKey {
            leaf: cert,
            private_key: pkey,
            chain: vec![],
        }
    }

    /// Re-derive the public-side view from a [`CertificateWithKey`] by
    /// round-tripping the leaf through DER — mirrors the PGP test
    /// helper `public_view`, exercising the same `parse_der_cert` path
    /// the real app uses when a recipient's cert arrives over CardDAV
    /// or via a `.cer` paste.
    fn public_view(private: &CertificateWithKey) -> Certificate {
        let der = private.leaf.to_der().expect("test: serialize leaf to DER");
        parse_der_cert(&der).expect("test: re-parse leaf cert")
    }

    /// Build a self-signed test CA root: an RSA-2048 cert with
    /// `basicConstraints: CA:TRUE` so OpenSSL will accept it as a chain
    /// anchor when we drop it into an `X509Store`.  Exercises the real
    /// chain-validation path in [`smime_verify`]'s Pass 2.
    fn make_test_ca(common_name: &str) -> CertificateWithKey {
        let rsa = Rsa::generate(2048).expect("test: generate CA RSA-2048");
        let pkey = PKey::from_rsa(rsa).expect("test: wrap CA RSA as PKey");

        let mut name_builder = X509NameBuilder::new().expect("test: CA name builder");
        name_builder
            .append_entry_by_text("CN", common_name)
            .expect("test: set CA CN");
        let name = name_builder.build();

        let mut cert_builder = X509Builder::new().expect("test: CA cert builder");
        cert_builder.set_version(2).expect("test: CA v3");
        let serial = BigNum::from_u32(1)
            .expect("test: CA serial bn")
            .to_asn1_integer()
            .expect("test: CA serial asn1");
        cert_builder
            .set_serial_number(&serial)
            .expect("test: set CA serial");
        cert_builder
            .set_subject_name(&name)
            .expect("test: CA subject");
        cert_builder
            .set_issuer_name(&name)
            .expect("test: CA issuer (self-signed)");
        cert_builder.set_pubkey(&pkey).expect("test: set CA pubkey");
        cert_builder
            .set_not_before(&Asn1Time::days_from_now(0).expect("test: CA not_before"))
            .expect("test: set CA not_before");
        cert_builder
            .set_not_after(&Asn1Time::days_from_now(3650).expect("test: CA not_after"))
            .expect("test: set CA not_after");
        // CA:TRUE — without basicConstraints OpenSSL won't treat this as a
        // CA and chain building against it fails.
        cert_builder
            .append_extension(
                BasicConstraints::new()
                    .critical()
                    .ca()
                    .build()
                    .expect("test: build CA basicConstraints"),
            )
            .expect("test: append CA basicConstraints");
        cert_builder
            .sign(&pkey, MessageDigest::sha256())
            .expect("test: self-sign CA");
        let cert = cert_builder.build();

        CertificateWithKey {
            leaf: cert,
            private_key: pkey,
            chain: vec![],
        }
    }

    /// Issue an end-entity leaf signed by `ca`, valid for `days_valid`
    /// days from now (pass a negative number for an already-expired
    /// cert).  The returned identity carries the CA in its `chain`, so
    /// [`smime_sign`] embeds it in the `SignedData` and a verifier can
    /// build the path leaf → CA.
    fn issue_leaf(
        ca: &CertificateWithKey,
        common_name: &str,
        email: &str,
        days_valid: i64,
    ) -> CertificateWithKey {
        let rsa = Rsa::generate(2048).expect("test: generate leaf RSA-2048");
        let pkey = PKey::from_rsa(rsa).expect("test: wrap leaf RSA as PKey");

        let mut name_builder = X509NameBuilder::new().expect("test: leaf name builder");
        name_builder
            .append_entry_by_text("CN", common_name)
            .expect("test: set leaf CN");
        let name = name_builder.build();

        let mut cert_builder = X509Builder::new().expect("test: leaf cert builder");
        cert_builder.set_version(2).expect("test: leaf v3");
        let serial = BigNum::from_u32(2)
            .expect("test: leaf serial bn")
            .to_asn1_integer()
            .expect("test: leaf serial asn1");
        cert_builder
            .set_serial_number(&serial)
            .expect("test: set leaf serial");
        cert_builder
            .set_subject_name(&name)
            .expect("test: leaf subject");
        // Issuer is the CA — this is what links the chain.
        cert_builder
            .set_issuer_name(ca.leaf.subject_name())
            .expect("test: leaf issuer = CA subject");
        cert_builder
            .set_pubkey(&pkey)
            .expect("test: set leaf pubkey");
        // `notBefore` a day in the past so a freshly-issued leaf isn't
        // tripped up by clock skew; `notAfter` per `days_valid`.
        cert_builder
            .set_not_before(&Asn1Time::days_from_now(0).expect("test: leaf not_before"))
            .expect("test: set leaf not_before");
        let not_after = if days_valid >= 0 {
            Asn1Time::days_from_now(days_valid as u32).expect("test: leaf not_after")
        } else {
            // Already expired: notAfter in the past.
            Asn1Time::from_unix(
                (std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .expect("test: now")
                    .as_secs() as i64)
                    + days_valid * 86_400,
            )
            .expect("test: expired not_after")
        };
        cert_builder
            .set_not_after(&not_after)
            .expect("test: set leaf not_after");
        let san = SubjectAlternativeName::new()
            .email(email)
            .build(&cert_builder.x509v3_context(Some(&ca.leaf), None))
            .expect("test: build leaf SAN");
        cert_builder
            .append_extension(san)
            .expect("test: append leaf SAN");
        // Signed by the CA's private key — not self-signed.
        cert_builder
            .sign(&ca.private_key, MessageDigest::sha256())
            .expect("test: CA-sign leaf");
        let cert = cert_builder.build();

        CertificateWithKey {
            leaf: cert,
            private_key: pkey,
            chain: vec![ca.leaf.clone()],
        }
    }

    /// An `X509Store` trusting exactly the given CA — stands in for the
    /// bundled Mozilla roots in chain-validation tests.
    fn trust_store_with(ca: &CertificateWithKey) -> X509Store {
        let mut b = X509StoreBuilder::new().expect("test: store builder");
        b.add_cert(ca.leaf.clone()).expect("test: add CA to store");
        b.build()
    }

    /// An empty `X509Store` — nothing is chain-trusted.
    fn empty_trust_store() -> X509Store {
        X509StoreBuilder::new()
            .expect("test: empty store builder")
            .build()
    }

    #[test]
    fn encrypt_then_decrypt_round_trip() {
        let alice = make_test_cert("Alice Example", "alice@example.com");
        let alice_cert = public_view(&alice);
        let plaintext = b"top secret memo";

        let ciphertext = smime_encrypt(plaintext, &[&alice_cert]).expect("encrypt");
        let decrypted = smime_decrypt(&ciphertext, &alice).expect("decrypt");

        assert_eq!(decrypted, plaintext);
    }

    #[test]
    fn encrypt_with_no_recipients_is_an_error() {
        let err = smime_encrypt(b"x", &[]).expect_err("must reject");
        assert!(
            matches!(err, UnkaiError::Crypto(ref m) if m.contains("no recipient")),
            "got: {err:?}"
        );
    }

    #[test]
    fn verify_tofu_fingerprint_is_valid_green() {
        // A self-signed cert we already hold (passed as a candidate)
        // verifies its own signature ⇒ trusted by TOFU, fingerprint
        // attributed.
        let alice = make_test_cert("Alice Example", "alice@example.com");
        let alice_cert = public_view(&alice);
        let payload = b"hello, world";

        let sig = smime_sign(payload, &alice).expect("sign");
        let outcome = smime_verify(
            payload,
            &sig,
            &[&alice_cert],
            "alice@example.com",
            &empty_trust_store(),
        )
        .expect("verify");

        assert_eq!(outcome.status, SignatureStatus::Valid);
        assert_eq!(
            outcome.signer_fingerprint.as_deref(),
            Some(alice_cert.fingerprint().as_str()),
            "TOFU match should attribute the signer's fingerprint"
        );
    }

    #[test]
    fn verify_chain_trusted_is_valid_green() {
        // A leaf issued by a CA we trust (in the store) ⇒ chain-trusted.
        // The signer cert is not in our candidate list, only embedded.
        let ca = make_test_ca("Test Root CA");
        let alice = issue_leaf(&ca, "Alice Example", "alice@example.com", 365);
        let payload = b"chain trusted message";

        let sig = smime_sign(payload, &alice).expect("sign");
        let outcome = smime_verify(
            payload,
            &sig,
            &[],
            "alice@example.com",
            &trust_store_with(&ca),
        )
        .expect("verify");

        assert_eq!(outcome.status, SignatureStatus::Valid);
        let fingerprint = Some(alice.fingerprint());
        assert_eq!(outcome.signer_fingerprint, fingerprint);

        // The same certificate says nothing about another sender.
        let store = trust_store_with(&ca);
        let outcome = smime_verify(payload, &sig, &[], "boss@example.com", &store).unwrap();
        assert_eq!(outcome.status, SignatureStatus::SignerMismatch);
        assert_eq!(outcome.signer_fingerprint, fingerprint);
    }

    #[test]
    fn an_expired_certificate_is_recognised_without_holding_it() {
        let ca = make_test_ca("Test Root CA");
        let alice = issue_leaf(&ca, "Alice Example", "alice@example.com", -10);
        let sig = smime_sign(b"late", &alice).unwrap();
        let store = trust_store_with(&ca);
        let outcome = smime_verify(b"late", &sig, &[], "alice@example.com", &store).unwrap();
        assert_eq!(outcome.status, SignatureStatus::ValidExpiredCert);
        assert!(alice.leaf_certificate().check_encryption().is_err());
    }

    #[test]
    fn verify_self_signed_unknown_issuer_is_amber() {
        // Self-signed, not held, empty store ⇒ math is sound but the
        // issuer is untrusted.
        let alice = make_test_cert("Alice Example", "alice@example.com");
        let payload = b"unattested but well-formed";

        let sig = smime_sign(payload, &alice).expect("sign");
        let outcome = smime_verify(
            payload,
            &sig,
            &[],
            "alice@example.com",
            &empty_trust_store(),
        )
        .expect("verify");

        assert_eq!(outcome.status, SignatureStatus::ValidUntrustedIssuer);
        assert_eq!(outcome.signer_fingerprint, Some(alice.fingerprint()));
    }

    #[test]
    fn verify_expired_signing_cert_is_amber() {
        // A cert we hold but which has since expired ⇒ the signature is
        // internally sound but the cert can no longer be relied on.
        let ca = make_test_ca("Test Root CA");
        let alice = issue_leaf(&ca, "Alice Example", "alice@example.com", -10);
        let alice_cert = public_view(&alice);
        let payload = b"signed with an expired cert";

        let sig = smime_sign(payload, &alice).expect("sign");
        // Pass the expired leaf as a held candidate: the TOFU pass matches
        // it, and the expiry check downgrades green → amber.
        let outcome = smime_verify(
            payload,
            &sig,
            &[&alice_cert],
            "alice@example.com",
            &trust_store_with(&ca),
        )
        .expect("verify");

        assert_eq!(outcome.status, SignatureStatus::ValidExpiredCert);
    }

    #[test]
    fn verify_tampered_payload_is_red() {
        let alice = make_test_cert("Alice Example", "alice@example.com");
        let alice_cert = public_view(&alice);
        let payload = b"original payload";
        let tampered = b"TAMPERED payload";

        let sig = smime_sign(payload, &alice).expect("sign");
        // The signed bytes don't match the signature ⇒ the math fails on
        // every pass ⇒ Invalid (red).
        let outcome = smime_verify(
            tampered,
            &sig,
            &[&alice_cert],
            "alice@example.com",
            &empty_trust_store(),
        )
        .expect("verify");

        assert_eq!(outcome.status, SignatureStatus::Invalid);
    }

    #[test]
    fn opaque_signed_content_is_readable_and_graded() {
        let signer = make_test_cert("Alice", "alice@example.com");
        let content = b"Content-Type: text/plain\r\n\r\nhi\r\n";
        let mut signed = CmsContentInfo::sign(
            Some(&signer.leaf),
            Some(&signer.private_key),
            None,
            Some(content),
            CMSOptions::BINARY,
        )
        .unwrap()
        .to_der()
        .unwrap();
        assert_eq!(unkai_core::smime::smime_type(&signed), Some("signed-data"));

        let cert = public_view(&signer);
        let store = X509StoreBuilder::new().unwrap().build();
        let read = smime_signed_content(&signed).unwrap();
        assert_eq!(read, content);
        let outcome = smime_verify(&read, &signed, &[&cert], "alice@example.com", &store).unwrap();
        assert_eq!(outcome.status, SignatureStatus::Valid);

        // Changed on the way: still readable, but marked.
        let at = signed.windows(2).position(|w| w == b"hi").unwrap();
        signed[at] = b'H';
        let read = smime_signed_content(&signed).unwrap();
        assert!(read.ends_with(b"Hi\r\n"));
        let outcome = smime_verify(&read, &signed, &[&cert], "alice@example.com", &store).unwrap();
        assert_eq!(outcome.status, SignatureStatus::Invalid);
    }

    /// Newer Outlook versions encrypt with AES-GCM, which CMS wraps in a
    /// type of its own.
    #[test]
    fn decrypts_aes_gcm_messages() {
        let bob = make_test_cert("Bob", "bob@example.com");
        let mut to = Stack::new().unwrap();
        to.push(bob.leaf.clone()).unwrap();
        let cms = CmsContentInfo::encrypt(&to, b"hi", Cipher::aes_256_gcm(), CMSOptions::BINARY)
            .unwrap()
            .to_der()
            .unwrap();
        assert_eq!(
            unkai_core::smime::smime_type(&cms),
            Some("authEnveloped-data")
        );
        assert_eq!(smime_decrypt(&cms, &bob).unwrap(), b"hi");
    }

    #[test]
    fn verify_wrong_held_cert_falls_through_to_untrusted() {
        // We hold Bob's cert but Alice signed.  TOFU can't match (NOINTERN
        // against Bob fails), there's no CA chain, but the embedded Alice
        // cert lets the math-only pass succeed ⇒ amber untrusted-issuer.
        let alice = make_test_cert("Alice Example", "alice@example.com");
        let bob = make_test_cert("Bob Example", "bob@example.com");
        let bob_cert = public_view(&bob);
        let payload = b"signed by alice";

        let sig = smime_sign(payload, &alice).expect("sign");
        let outcome = smime_verify(
            payload,
            &sig,
            &[&bob_cert],
            "alice@example.com",
            &empty_trust_store(),
        )
        .expect("verify");

        assert_eq!(outcome.status, SignatureStatus::ValidUntrustedIssuer);
        assert_eq!(outcome.signer_fingerprint, Some(alice.fingerprint()));
    }

    #[test]
    fn mozilla_trust_store_builds_non_empty() {
        // Smoke: the bundled root set parses into a store without error.
        // (We can't introspect the count through the OpenSSL binding, so
        // this just proves the builder path doesn't choke on the bundle.)
        build_mozilla_trust_store().expect("Mozilla trust store should build");
    }

    #[test]
    fn certificate_is_expired_accessor() {
        let ca = make_test_ca("Test Root CA");
        let fresh = issue_leaf(&ca, "Fresh", "fresh@example.com", 365);
        let stale = issue_leaf(&ca, "Stale", "stale@example.com", -5);
        assert!(!public_view(&fresh).is_expired());
        assert!(public_view(&stale).is_expired());
    }

    /// Regression guard (#370): the manual `Debug` impl on
    /// `CertificateWithKey` must never render the private key.  The leaf
    /// fingerprint (public) is fine to show; the key material must be
    /// redacted so it can't leak into a `tracing::debug!("{:?}")` call.
    #[test]
    fn certificate_with_key_debug_redacts_private_key() {
        let alice = make_test_cert("Alice Example", "alice@example.com");
        let rendered = format!("{alice:?}");
        assert!(
            rendered.contains("<redacted>"),
            "expected redaction marker in Debug output: {rendered}"
        );
        // The private key's PEM (or any PKCS#8 wrapper) must never appear.
        assert!(
            !rendered.contains("PRIVATE KEY"),
            "private key material leaked into Debug output: {rendered}"
        );
        // The public leaf fingerprint is fine — and proves we still
        // render something useful for debugging.
        assert!(
            rendered.contains(&alice.fingerprint()),
            "expected leaf fingerprint in Debug output: {rendered}"
        );
    }

    #[test]
    fn certificate_fingerprint_is_sha256_with_colons() {
        let alice = make_test_cert("Alice Example", "alice@example.com");
        let cert = public_view(&alice);
        let fp = cert.fingerprint();

        // SHA-256 = 32 bytes = 32 two-char hex groups joined by 31 colons
        // = 64 + 31 = 95 chars.  Spot-checking the shape catches the
        // common mistakes (no colons, lowercase, wrong digest).
        assert_eq!(fp.len(), 95, "fingerprint should be 95 chars, got {fp:?}");
        assert_eq!(
            fp.matches(':').count(),
            31,
            "fingerprint should have 31 colons"
        );
        assert!(
            fp.chars().all(|c| c.is_ascii_hexdigit() || c == ':'),
            "fingerprint should be uppercase hex with colons"
        );
        assert!(
            fp.chars()
                .filter(|c| c.is_ascii_alphabetic())
                .all(|c| c.is_ascii_uppercase()),
            "fingerprint hex digits should be uppercase"
        );

        // Fingerprint is stable across two derivations of the same cert
        // — important for the cache layer using it as a row key.
        let cert2 = public_view(&alice);
        assert_eq!(fp, cert2.fingerprint());
    }

    #[test]
    fn certificate_email_reads_subject_alt_name() {
        let alice = make_test_cert("Alice Example", "alice@example.com");
        let cert = public_view(&alice);
        assert_eq!(cert.email().as_deref(), Some("alice@example.com"));
    }

    #[test]
    fn certificate_subject_dn_contains_common_name_and_organisation() {
        let alice = make_test_cert("Alice Example", "alice@example.com");
        let cert = public_view(&alice);
        let dn = cert.subject_dn();
        // We don't pin the exact ordering — OpenSSL's X509Name iteration
        // order follows the DER encoding which depends on the builder's
        // append order — but both attributes have to be there.
        assert!(dn.contains("CN=Alice Example"), "got: {dn:?}");
        assert!(dn.contains("O=Test"), "got: {dn:?}");
    }

    #[test]
    fn pem_round_trip_through_parse() {
        let alice = make_test_cert("Alice Example", "alice@example.com");
        let pem = alice.leaf.to_pem().expect("test: serialize PEM");

        let parsed = parse_pem_cert(&pem).expect("parse PEM");
        // Same DER bytes → same fingerprint.
        assert_eq!(parsed.fingerprint(), alice.fingerprint());
    }

    #[test]
    fn pkcs12_round_trip_with_correct_passphrase() {
        let alice = make_test_cert("Alice Example", "alice@example.com");
        // Build a `.p12` envelope with a known passphrase, then parse
        // it back through our public API.  Exercises both the OpenSSL
        // PKCS#12 builder we'll lean on in tests and the
        // `parse_pkcs12` accessor's success path.
        let p12 = Pkcs12::builder()
            .name("Alice")
            .pkey(&alice.private_key)
            .cert(&alice.leaf)
            .build2("hunter2")
            .expect("test: build PKCS#12");
        let der = p12.to_der().expect("test: serialize PKCS#12");

        let parsed = parse_pkcs12(&der, "hunter2").expect("parse PKCS#12");
        assert_eq!(parsed.fingerprint(), alice.fingerprint());
    }

    #[test]
    fn pkcs12_wrong_passphrase_is_a_clear_error() {
        let alice = make_test_cert("Alice Example", "alice@example.com");
        let p12 = Pkcs12::builder()
            .name("Alice")
            .pkey(&alice.private_key)
            .cert(&alice.leaf)
            .build2("hunter2")
            .expect("test: build PKCS#12");
        let der = p12.to_der().expect("test: serialize PKCS#12");

        let err = parse_pkcs12(&der, "wrong").expect_err("must reject wrong passphrase");
        assert!(
            matches!(err, UnkaiError::Crypto(ref m) if m.contains("Wrong PKCS#12 passphrase")),
            "got: {err:?}"
        );
    }

    /// Mail and key files outlive an OpenSSL version, so these stay
    /// readable.  Most files were written with 3.6.3; the `3des` ones
    /// have the encryption of older programs, made with the command line
    /// tool.
    #[test]
    fn files_from_older_openssl_versions_stay_readable() {
        const TEXT: &[u8] = b"written by OpenSSL 3.6";
        macro_rules! file {
            ($name:literal) => {
                &include_bytes!(concat!("../testdata/smime-", $name))[..]
            };
        }
        let rsa = parse_pkcs12(file!("rsa.p12"), "hunter2").unwrap();
        let old = parse_pkcs12(file!("rsa-3des.p12"), "hunter2").unwrap();
        let ec = parse_pkcs12(file!("ec.p12"), "hunter2").unwrap();
        assert_eq!(old.fingerprint(), rsa.fingerprint());

        for (key, mail) in [
            (&rsa, file!("rsa-cbc.p7m")),
            (&rsa, file!("rsa-gcm.p7m")),
            (&old, file!("rsa-3des.p7m")),
            (&ec, file!("ec-cbc.p7m")),
            (&ec, file!("ec-gcm.p7m")),
        ] {
            assert_eq!(smime_decrypt(mail, key).unwrap(), TEXT);
        }
        for (key, signature) in [(&rsa, file!("rsa.p7s")), (&ec, file!("ec.p7s"))] {
            let status = |text: &[u8]| {
                let held = key.leaf_certificate();
                let store = empty_trust_store();
                smime_verify(text, signature, &[&held], "alex@example.com", &store)
                    .unwrap()
                    .status
            };
            assert_eq!(status(TEXT), SignatureStatus::Valid);
            assert_eq!(status(b"changed"), SignatureStatus::Invalid);

            // What this version writes with these keys.
            let mail = smime_encrypt(TEXT, &[&key.leaf_certificate()]).unwrap();
            assert_eq!(smime_decrypt(&mail, key).unwrap(), TEXT);
            assert!(smime_sign(TEXT, key).is_ok());
        }
    }

    /// Both files were made with the command line tool: RC2 with 40 bits,
    /// the default for certificates in old PKCS#12 exports.
    #[test]
    fn rc2_opens_key_files_but_not_mail() {
        let p12 = include_bytes!("../testdata/smime-rc2-40.p12");
        let mail = include_bytes!("../testdata/smime-rc2-40.p7m");

        let key = parse_pkcs12(p12, "hunter2").expect("RC2 in a key file");
        assert!(key.leaf_certificate().names_address("alex@example.com"));

        let err = parse_pkcs12(p12, "wrong").expect_err("must reject wrong passphrase");
        assert!(
            matches!(err, UnkaiError::Crypto(ref m) if m == "Wrong PKCS#12 passphrase"),
            "got: {err:?}"
        );

        // The key works for normal mail, but reading its file didn't make
        // weak encryption acceptable there.
        let normal = smime_encrypt(b"hello", &[&key.leaf_certificate()]).unwrap();
        assert_eq!(smime_decrypt(&normal, &key).unwrap(), b"hello");
        let err = smime_decrypt(mail, &key).expect_err("must not decrypt RC2 mail");
        assert!(err.to_string().contains("unsupported"), "got: {err:?}");
    }

    #[test]
    fn a_broken_pkcs12_file_is_an_error() {
        let p12 = include_bytes!("../testdata/smime-rc2-40.p12");
        for broken in [&b""[..], b"not a key file", &p12[..p12.len() / 2]] {
            assert!(parse_pkcs12(broken, "hunter2").is_err());
        }
    }
}
