//! Master key management for the SQLCipher-encrypted mail cache.
//!
//! # What this solves
//!
//! The cache DB is encrypted at rest with AES-256 via SQLCipher. For that
//! to work, every connection has to be unlocked with a key before it can
//! read or write. We don't want to prompt the user for a passphrase every
//! time the app starts — so instead we generate a high-entropy random key
//! once and store it in the OS keychain, which is already protected by
//! the user's login session.
//!
//! # Threat model
//!
//! What this protects against:
//! - Another user on the same machine copying `cache.db` — the key lives
//!   in *their* keychain, not the file, so they see gibberish.
//! - A stolen laptop where the disk is readable but the account is
//!   locked — keychain entries are gated on the OS user session.
//! - Backup drives, cloud sync, malware exfiltrating files from the app
//!   data directory.
//!
//! What this does *not* protect against:
//! - Malware running as the current user — it can ask the keychain for
//!   the key just like we do. (Folder-level encryption with a separate
//!   passphrase would cover this, and is planned as a follow-up.)
//! - A forensic image of RAM while the app is running.
//!
//! # Key format
//!
//! 32 random bytes (256 bits), hex-encoded (64 chars) for keychain
//! storage and for SQLCipher's `PRAGMA key = "x'<hex>'"` syntax.
//! SQLCipher treats a hex literal of the right length as a raw key and
//! skips PBKDF2 derivation, which is both faster and — since we already
//! have cryptographic randomness — just as secure as a derived key.

use getrandom::fill;
use tracing::{debug, info};
use unkai_core::UnkaiError;

use crate::fido::{KeychainEnvelope, WrappedKey, parse_envelope, serialize_envelope};
use crate::secret::{Secret, SecretSlot, migrate_slot};

/// Keychain service name for the DB master key. Separate from the IMAP
/// service so the entry is easy to spot in Credential Manager / Keychain
/// Access, and so revoking the DB key can't touch account passwords.
const DB_SERVICE: &str = "unkai-mail-db";

/// Account name the pre-profile builds used.  There used to be
/// exactly one master key per install; profiles (#531) key the
/// account per profile instead — this name survives only so
/// [`migrate_legacy_master_key`] can find and move the old entry.
const LEGACY_DB_ACCOUNT: &str = "master-key";

/// Byte length of the raw AES-256 key. Hex-encoded this becomes 64 chars.
const KEY_LEN: usize = 32;

/// One profile's master key.  Each profile encrypts its own `cache.db`
/// with its own key, so the account carries the profile id.
fn secret(profile_id: &str) -> Secret {
    Secret::new(
        DB_SERVICE,
        format!("master-key:{profile_id}"),
        "database master key",
    )
}

/// Fetch the master key, generating and persisting a new one on first run.
///
/// Returned as a 64-character lowercase hex string, ready to be embedded
/// directly into a `PRAGMA key = "x'<hex>'"` statement.
///
/// Reads the keychain envelope (#164).  In **plain mode** (or the
/// pre-FIDO format with a bare hex string), the envelope's
/// `plain_key` is the answer.  When the envelope is in FIDO-only
/// mode (no `plain_key`), the caller must instead unwrap one of the
/// stored wraps via [`unlock_with_prf`].
///
/// An envelope with neither a key nor a wrap is what a wipe leaves
/// behind.  It gets a new key, or the profile could never be opened
/// again.
pub fn get_or_create_master_key(profile_id: &str) -> Result<String, UnkaiError> {
    get_or_create(&secret(profile_id))
}

fn get_or_create(slot: &impl SecretSlot) -> Result<String, UnkaiError> {
    let stored = slot.read()?.map(|raw| parse_envelope(&raw)).transpose()?;
    if let Some(env) = stored {
        if let Some(hex) = env.plain_key {
            if hex.len() != KEY_LEN * 2 {
                return Err(UnkaiError::Storage(format!(
                    "unexpected master key length: {} chars (expected {})",
                    hex.len(),
                    KEY_LEN * 2
                )));
            }
            debug!("Loaded existing DB master key from keychain");
            return Ok(hex);
        }
        if !env.wraps.is_empty() {
            return Err(UnkaiError::Auth(
                "Database is in FIDO-only mode — call unlock_with_prf first".into(),
            ));
        }
    }
    info!("No DB master key in keychain — generating a new one");
    let hex = generate_hex_key()?;
    slot.write(&sealed(&KeychainEnvelope::new_plain(hex.clone()))?)?;
    Ok(hex)
}

/// The envelope as it is stored, with a fresh integrity MAC.
fn sealed(env: &KeychainEnvelope) -> Result<String, UnkaiError> {
    let mut signed = env.clone();
    signed.integrity_mac = Some(crate::fido::compute_envelope_mac(env)?);
    serialize_envelope(&signed)
}

/// Read the raw keychain envelope.  Used by FIDO management
/// commands (list / remove credentials) and by the boot path that
/// decides whether to show the lock screen.
pub fn load_envelope(profile_id: &str) -> Result<KeychainEnvelope, UnkaiError> {
    match secret(profile_id).read()? {
        Some(raw) => parse_envelope(&raw),
        None => Ok(KeychainEnvelope {
            plain_key: None,
            ..KeychainEnvelope::new_plain(String::new())
        }),
    }
}

/// Persist a mutated envelope back to the keychain.  Recomputes
/// the integrity MAC from the (current) field values so any
/// later in-place edit of the JSON in the keychain breaks the
/// MAC and trips `verify_envelope_mac` on next load.
pub fn save_envelope(profile_id: &str, env: &KeychainEnvelope) -> Result<(), UnkaiError> {
    secret(profile_id).write(&sealed(env)?)
}

/// Was the loaded envelope tampered with?  True only when an
/// `integrity_mac` is present *and* doesn't match.  A missing
/// MAC (legacy envelope or first save) returns `false` so we
/// don't wipe the user's data on the upgrade boundary — the
/// next `save_envelope` will write a fresh MAC.
pub fn envelope_tampered(env: &KeychainEnvelope) -> bool {
    if env.integrity_mac.is_none() {
        return false;
    }
    match crate::fido::verify_envelope_mac(env) {
        Ok(valid) => !valid,
        Err(e) => {
            tracing::warn!("envelope MAC verify errored: {e}");
            true
        }
    }
}

/// Append (or replace) a wrap in the envelope, keyed on
/// `credential_id` so re-enrolling the same authenticator just
/// updates the existing entry.
pub fn add_wrap(profile_id: &str, new: WrappedKey) -> Result<(), UnkaiError> {
    let mut env = load_envelope(profile_id)?;
    env.wraps.retain(|w| w.credential_id != new.credential_id);
    env.wraps.push(new);
    save_envelope(profile_id, &env)
}

/// Remove a wrap by credential id.  Returns whether something was
/// actually removed (caller may want to surface "no such credential"
/// to the user).
pub fn remove_wrap(profile_id: &str, credential_id_b64: &str) -> Result<bool, UnkaiError> {
    let mut env = load_envelope(profile_id)?;
    let before = env.wraps.len();
    env.wraps.retain(|w| w.credential_id != credential_id_b64);
    let removed = env.wraps.len() < before;
    if removed {
        save_envelope(profile_id, &env)?;
    }
    Ok(removed)
}

/// Remove a profile's master-key envelope from the keychain; no-op
/// if the entry doesn't exist.  Only the profile-deletion path
/// (#534) calls this, strictly AFTER the profile's `cache.db` has
/// been wiped from disk — deleting the key first would leave an
/// encrypted database nobody can ever open, while a leftover key
/// for a wiped database is merely an orphan entry the next call
/// cleans up.
pub fn delete_master_key(profile_id: &str) -> Result<(), UnkaiError> {
    secret(profile_id).delete()
}

fn generate_hex_key() -> Result<String, UnkaiError> {
    let mut buf = [0u8; KEY_LEN];
    fill(&mut buf).map_err(|e| UnkaiError::Storage(format!("RNG failed: {e}")))?;
    Ok(hex::encode(buf))
}

// ── Legacy-entry migration (#531) ─────────────────────────────
//
// Pre-profile builds stored the envelope under the singleton
// account `master-key`.  Profiles key it per profile, so the boot
// migration moves the raw envelope string — wraps, MAC and all —
// to `master-key:<id>`.  The MAC covers only the envelope's own
// JSON (see `fido::compute_envelope_mac`), not the keychain
// account name, so moving the string verbatim keeps it valid and
// a locked (FIDO-only) vault boots into the locked state exactly
// as before.

/// Move the pre-profile singleton `master-key` entry to this
/// profile's `master-key:<id>` account.  No-ops on a fresh install
/// (no legacy entry) and on an already-migrated one.  Ordering is
/// write-new → read-back-verify → delete-old, so no failure mode
/// leaves the key with zero copies.
pub fn migrate_legacy_master_key(profile_id: &str) -> Result<(), UnkaiError> {
    migrate_slot(
        &Secret::new(DB_SERVICE, LEGACY_DB_ACCOUNT, "legacy master key"),
        &secret(profile_id),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secret::tests::MemSlot;

    #[test]
    fn a_missing_key_is_created_once() {
        let slot = MemSlot::holding(None);
        let key = get_or_create(&slot).unwrap();
        assert_eq!(key.len(), KEY_LEN * 2);
        assert_eq!(get_or_create(&slot).unwrap(), key);

        let env = parse_envelope(slot.value.borrow().as_deref().unwrap()).unwrap();
        assert!(crate::fido::verify_envelope_mac(&env).unwrap());
    }

    #[test]
    fn a_wiped_envelope_gets_a_new_key() {
        let mut wiped = KeychainEnvelope::new_plain(String::new());
        wiped.plain_key = None;
        let slot = MemSlot::holding(Some(&sealed(&wiped).unwrap()));
        let key = get_or_create(&slot).unwrap();
        assert_eq!(get_or_create(&slot).unwrap(), key);
    }

    #[test]
    fn a_locked_envelope_is_never_replaced() {
        let wrap = crate::fido::wrap_master_key(
            crate::fido::WrapKind::Passphrase,
            &[7; KEY_LEN],
            &[1; KEY_LEN],
            b"id",
            &[2; KEY_LEN],
            "Recovery".into(),
        )
        .unwrap();
        let mut locked = KeychainEnvelope::new_plain(String::new());
        locked.plain_key = None;
        locked.wraps.push(wrap);
        let stored = sealed(&locked).unwrap();
        let slot = MemSlot::holding(Some(&stored));
        assert!(matches!(get_or_create(&slot), Err(UnkaiError::Auth(_))));
        assert_eq!(slot.value.borrow().as_deref(), Some(stored.as_str()));
    }
}
