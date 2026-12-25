//! Opaque wrappers around `rpgp`'s transferable key types.
//!
//! We don't re-export `rpgp` types directly because:
//!
//! - It would force every downstream crate to depend on `rpgp` and inherit
//!   its ~40-crate dependency tree.
//! - It would couple our public API to `rpgp`'s 0.x versioning, which
//!   has shipped breaking changes every minor.  A future S/MIME branch
//!   (#338) might need to live behind the same façade.
//!
//! ## Passphrase handling
//!
//! [`PrivateKey`] carries the passphrase bytes alongside the key material.
//! We chose this shape (rather than "unlock once, hand back a decrypted
//! key handle") because `rpgp`'s `MessageBuilder` and `DetachedSignature`
//! APIs want a fresh [`rpgp::types::Password`] on each operation —
//! they re-derive the encryption key internally.  Carrying the password
//! in the wrapper keeps callers from threading it through every call site.
//!
//! The cleartext lives only in memory and only for the duration of the
//! wrapper.  Per the "re-prompt on every operation" decision in #57, the
//! wrapper is created immediately before a single send / decrypt call
//! and dropped when the call returns.

use rpgp::composed::{
    ArmorOptions, Deserializable, SignedKeyDetails, SignedPublicKey, SignedPublicSubKey,
    SignedSecretKey,
};
use rpgp::packet::{KeyFlags, Signature, SignatureType};
use rpgp::types::{KeyDetails, Password, Timestamp};
use unkai_core::UnkaiError;
use zeroize::Zeroizing;

/// A recipient's (or our own) public key, parsed and self-signature-verified.
///
/// The wrapped `SignedPublicKey` is `rpgp`'s "Transferable Public Key" —
/// it carries one primary key, zero or more subkeys, and the self-signatures
/// that tie them together.  `rpgp` doesn't choose between them, so
/// [`Self::encryption_key`] and [`Self::signing_keys`] do.
#[derive(Debug, Clone)]
pub struct PublicKey {
    pub(crate) inner: SignedPublicKey,
}

impl PublicKey {
    /// Hex-encoded uppercase fingerprint of the primary key, matching the
    /// form GnuPG and most mail clients show in their UI.  Used as the
    /// cache key in our `pgp_public_keys` table and as the human-readable
    /// identifier shown under each contact / account.
    pub fn fingerprint(&self) -> String {
        format!("{:X}", self.inner.fingerprint())
    }

    /// The key as text, the form we store.
    pub fn to_armored(&self) -> Result<String, UnkaiError> {
        self.inner
            .to_armored_string(ArmorOptions::default())
            .map_err(|e| UnkaiError::Crypto(format!("Failed to armor public key: {e}")))
    }

    /// Does the key itself say that it belongs to this address?  Anyone
    /// can write any address into a key, so this only counts for a key
    /// the user trusts for no particular address.
    pub fn names_address(&self, address: &str) -> bool {
        self.inner.details.users.iter().any(|user| {
            user.id
                .as_str()
                .is_some_and(|id| unkai_core::address::addresses_match(id, address))
        })
    }

    /// Fails if nobody should encrypt to this key any more.
    pub fn check_encryption(&self) -> Result<(), UnkaiError> {
        match self.encryption_key()?.1 {
            KeyState::Expired => Err(UnkaiError::Crypto(format!(
                "The public key {} has expired. Ask the recipient for a new one.",
                self.fingerprint()
            ))),
            _ => Ok(()),
        }
    }

    /// The part of the key to encrypt to: `None` is the primary key.
    ///
    /// Subkeys come first.  An RSA primary key could encrypt as well, but
    /// is usually meant for signing only, and its owner may keep it
    /// offline and be unable to read the mail.
    pub(crate) fn encryption_key(
        &self,
    ) -> Result<(Option<&SignedPublicSubKey>, KeyState), UnkaiError> {
        let details = &self.inner.details;
        let primary = &self.inner.primary_key;
        let primary_state = primary_state(primary, details);
        let subkeys = self.inner.public_subkeys.iter().map(|sk| {
            let state = subkey_state(&sk.key, &sk.signatures);
            let binding = newest(&sk.signatures, SignatureType::SubkeyBinding);
            let created = sk.key.created_at().as_secs();
            let flags = binding.map(Signature::key_flags).unwrap_or_default();
            (Some(sk), &sk.key as &dyn KeyDetails, flags, state, created)
        });
        let itself = (
            None,
            primary as &dyn KeyDetails,
            primary_flags(primary, details),
            KeyState::Good,
            0,
        );
        subkeys
            .chain([itself])
            .filter(|(_, key, flags, state, _)| {
                key.algorithm().can_encrypt()
                    && (flags.encrypt_comms() || flags.encrypt_storage() || no_usage(flags))
                    && state.max(&primary_state) != &KeyState::Revoked
            })
            .map(|(sk, _, _, state, created)| (sk, state.max(primary_state), created))
            // A good one before an expired one, then the newest.
            .min_by_key(|(_, state, created)| (*state, std::cmp::Reverse(*created)))
            .map(|(sk, state, _)| (sk, state))
            .ok_or_else(|| {
                UnkaiError::Crypto(if primary_state == KeyState::Revoked {
                    format!("The public key {} was revoked", self.fingerprint())
                } else {
                    format!(
                        "The public key {} has no part to encrypt to",
                        self.fingerprint()
                    )
                })
            })
    }

    /// The parts of the key that may sign mail, with their state.
    /// `None` is the primary key.
    pub(crate) fn signing_keys(&self) -> Vec<(Option<&SignedPublicSubKey>, KeyState)> {
        let primary = &self.inner.primary_key;
        let details = &self.inner.details;
        let state = primary_state(primary, details);
        let flags = primary_flags(primary, details);
        let mut keys = Vec::new();
        if flags.sign() || no_usage(&flags) {
            keys.push((None, state));
        }
        for sk in &self.inner.public_subkeys {
            // The library checks for these that the subkey agreed to
            // belong to this key.  Without that anyone could claim
            // somebody else's subkey, and with it their signatures.
            if newest(&sk.signatures, SignatureType::SubkeyBinding)
                .is_some_and(|sig| sig.key_flags().sign())
            {
                keys.push((Some(sk), state.max(subkey_state(&sk.key, &sk.signatures))));
            }
        }
        keys
    }
}

/// Whether a key can still be relied on, from best to worst.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum KeyState {
    Good,
    Expired,
    Revoked,
}

fn newest(signatures: &[Signature], typ: SignatureType) -> Option<&Signature> {
    signatures
        .iter()
        .filter(|sig| sig.typ() == Some(typ))
        .max_by_key(|sig| sig.created().map(Timestamp::as_secs))
}

fn no_usage(flags: &KeyFlags) -> bool {
    // Old keys don't say what they are for.
    *flags == KeyFlags::default()
}

fn is_expired(key: &impl KeyDetails, self_signature: Option<&Signature>) -> bool {
    let valid_for = self_signature
        .and_then(Signature::key_expiration_time)
        .map_or(0, |time| time.as_secs());
    let end = u64::from(key.created_at().as_secs()) + u64::from(valid_for);
    valid_for > 0 && end <= u64::from(Timestamp::now().as_secs())
}

/// The statement of the owner that counts for the whole key.  It can be
/// about the key, or about a name on it.
fn self_signature<'a>(
    key: &impl KeyDetails,
    details: &'a SignedKeyDetails,
) -> Option<&'a Signature> {
    let users = details.users.iter().flat_map(|user| &user.signatures);
    details
        .direct_signatures
        .iter()
        .chain(users.filter(|sig| sig.typ() != Some(SignatureType::CertRevocation)))
        .filter(|sig| is_from(sig, key))
        .max_by_key(|sig| sig.created().map(Timestamp::as_secs))
}

fn primary_flags(key: &impl KeyDetails, details: &SignedKeyDetails) -> KeyFlags {
    self_signature(key, details)
        .map(Signature::key_flags)
        .unwrap_or_default()
}

fn primary_state(key: &impl KeyDetails, details: &SignedKeyDetails) -> KeyState {
    if !details.revocation_signatures.is_empty() {
        KeyState::Revoked
    } else if is_expired(key, self_signature(key, details)) {
        KeyState::Expired
    } else {
        KeyState::Good
    }
}

pub(crate) fn subkey_state(key: &impl KeyDetails, signatures: &[Signature]) -> KeyState {
    if newest(signatures, SignatureType::SubkeyRevocation).is_some() {
        KeyState::Revoked
    } else if is_expired(key, newest(signatures, SignatureType::SubkeyBinding)) {
        KeyState::Expired
    } else {
        KeyState::Good
    }
}

fn is_from(sig: &Signature, key: &impl KeyDetails) -> bool {
    let (ids, fingerprints) = (sig.issuer_key_id(), sig.issuer_fingerprint());
    (ids.is_empty() && fingerprints.is_empty())
        || ids.contains(&&key.legacy_key_id())
        || fingerprints.contains(&&key.fingerprint())
}

/// People can confirm somebody else's key by signing it.  We can't check
/// that, and the library would refuse the whole key because of it.
fn drop_foreign_signatures(key: &impl KeyDetails, details: &mut SignedKeyDetails) {
    for user in &mut details.users {
        user.signatures.retain(|sig| is_from(sig, key));
    }
    details.users.retain(|user| !user.signatures.is_empty());
    for attribute in &mut details.user_attributes {
        attribute.signatures.retain(|sig| is_from(sig, key));
    }
    details
        .user_attributes
        .retain(|attribute| !attribute.signatures.is_empty());
}

/// Our own private key, paired with the passphrase that unlocks it.
///
/// Only ever held in memory for the duration of one crypto operation —
/// see module docs for the lifetime story.
pub struct PrivateKey {
    pub(crate) inner: SignedSecretKey,
    /// Raw passphrase bytes.  We materialise a fresh `Password` per op
    /// via [`Self::password`] because `rpgp`'s `Password` enum doesn't
    /// implement `Clone` and several call sites consume it by value.
    ///
    /// Wrapped in [`Zeroizing`] so the cleartext is scrubbed from memory
    /// when this `PrivateKey` drops, rather than lingering in freed heap
    /// (and potentially swap) until the allocator happens to reuse it.
    pub(crate) password_bytes: Zeroizing<Vec<u8>>,
}

impl std::fmt::Debug for PrivateKey {
    /// Manual `Debug` impl that elides the passphrase.  Auto-derive
    /// would risk leaking it into log output via `tracing::debug!`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PrivateKey")
            .field("fingerprint", &format!("{:X}", self.inner.fingerprint()))
            .field("password", &"<redacted>")
            .finish()
    }
}

impl PrivateKey {
    /// The half others encrypt to.  Needs no passphrase.
    pub fn public_key(&self) -> PublicKey {
        PublicKey {
            inner: self.inner.to_public_key(),
        }
    }

    /// Hex-encoded uppercase fingerprint of the primary key.  Pairs with
    /// stored public-key metadata in the UI.
    pub fn fingerprint(&self) -> String {
        format!("{:X}", self.inner.fingerprint())
    }

    /// Build a fresh `Password` that the `rpgp` API can consume by value.
    /// Cheap allocation; the cleartext lives only inside the returned
    /// `Password` and is zeroized on drop by the `zeroize` crate that
    /// `rpgp` already wraps it in.
    pub(crate) fn password(&self) -> Password {
        Password::from(self.password_bytes.as_slice())
    }
}

/// Parse an armored (ASCII `-----BEGIN PGP PUBLIC KEY BLOCK-----`) or
/// binary OpenPGP public-key blob into a [`PublicKey`].
///
/// Auto-detects armor by sniffing for the BEGIN line; this matches what
/// every other PGP client does and lets users paste a key from anywhere
/// without picking a format.
pub fn parse_public_key(bytes: &[u8]) -> Result<PublicKey, UnkaiError> {
    let mut parsed = if looks_armored(bytes) {
        SignedPublicKey::from_armor_single(std::io::Cursor::new(bytes))
            .map_err(|e| UnkaiError::Crypto(format!("Failed to parse armored public key: {e}")))?
            .0
    } else {
        SignedPublicKey::from_bytes(std::io::Cursor::new(bytes))
            .map_err(|e| UnkaiError::Crypto(format!("Failed to parse binary public key: {e}")))?
    };

    drop_foreign_signatures(&parsed.primary_key, &mut parsed.details);
    parsed
        .verify_bindings()
        .map_err(|e| UnkaiError::Crypto(format!("Public key self-signature invalid: {e}")))?;

    Ok(PublicKey { inner: parsed })
}

/// Parse an armored or binary OpenPGP secret-key blob with the given
/// passphrase.  The passphrase is *not* checked against the key here —
/// `rpgp` defers decryption of the secret material to use time.  Pass
/// `None` for an unprotected key (rare in practice; we still allow it).
pub fn parse_private_key(bytes: &[u8], passphrase: Option<&str>) -> Result<PrivateKey, UnkaiError> {
    let mut parsed = if looks_armored(bytes) {
        SignedSecretKey::from_armor_single(std::io::Cursor::new(bytes))
            .map_err(|e| UnkaiError::Crypto(format!("Failed to parse armored secret key: {e}")))?
            .0
    } else {
        SignedSecretKey::from_bytes(std::io::Cursor::new(bytes))
            .map_err(|e| UnkaiError::Crypto(format!("Failed to parse binary secret key: {e}")))?
    };

    drop_foreign_signatures(&parsed.primary_key, &mut parsed.details);
    parsed
        .verify_bindings()
        .map_err(|e| UnkaiError::Crypto(format!("Secret key self-signature invalid: {e}")))?;

    let password_bytes = Zeroizing::new(
        passphrase
            .map(|s| s.as_bytes().to_vec())
            .unwrap_or_default(),
    );

    Ok(PrivateKey {
        inner: parsed,
        password_bytes,
    })
}

/// Cheap heuristic — does the byte slice start with `-----BEGIN ` after
/// any leading whitespace?  Binary OpenPGP packets always start with a
/// packet tag byte that has its high bit set, never with `-`, so this is
/// unambiguous.
pub(crate) fn looks_armored(bytes: &[u8]) -> bool {
    let trimmed = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .map(|i| &bytes[i..])
        .unwrap_or(bytes);
    trimmed.starts_with(b"-----BEGIN ")
}
