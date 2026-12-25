//! Credential storage via the OS keychain.
//!
//! Passwords are never written to `accounts.json` — they live in:
//!   - **Windows**: Credential Manager
//!   - **macOS**: Keychain
//!   - **Linux**: Secret Service (GNOME Keyring, KWallet, ...)
//!
//! We key each secret by `(service, account_id)` where `service` is a
//! constant string and `account_id` is the account's UUID. Using the UUID
//! means the keychain entry is stable even if the user changes their email
//! address, and avoids collisions when two accounts share an email.

use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use unkai_core::UnkaiError;

use crate::secret::{Secret, SecretSlot, migrate_slot};

/// Keychain service name for IMAP passwords.
/// Shown to the user in Credential Manager / Keychain Access as the "service".
const IMAP_SERVICE: &str = "unkai-mail-imap";

/// Keychain service name for Nextcloud app passwords.
/// Separate from IMAP so revoking one can't touch the other — removing
/// a mail account should not log the user out of their Nextcloud, and
/// vice versa.
const NEXTCLOUD_SERVICE: &str = "unkai-mail-nextcloud";

/// Keychain service name for the armored OpenPGP private key (#57).
/// Kept on its own service so revoking a PGP key doesn't touch the
/// IMAP password and vice versa — losing one shouldn't lock the user
/// out of the other.
const PGP_KEY_SERVICE: &str = "unkai-mail-pgp-private-key";

/// Keychain service name for the passphrase that unlocks the OpenPGP
/// private key (#57).  Stored separately from the key itself so the
/// key can be exported/backed up without leaking the passphrase, and
/// so a future "remember passphrase for session" flow can flip a
/// single keychain entry without touching the key blob.
const PGP_PASSPHRASE_SERVICE: &str = "unkai-mail-pgp-passphrase";

/// Keychain service name for the user's own S/MIME identity (#338) —
/// the PKCS#12 (`.p12`) bundle carrying the leaf certificate, private
/// key, and any intermediate CA chain.  X.509 counterpart to
/// `PGP_KEY_SERVICE`; kept on its own service so revoking an S/MIME
/// identity can't touch the OpenPGP key or the IMAP password.
///
/// The `.p12` is binary, but the keychain backends store strings, so we
/// base64-encode the bytes on the way in and decode them on the way out
/// — the encoding is an implementation detail of these helpers and
/// never leaks to callers, which deal in raw `&[u8]` / `Vec<u8>`.
const SMIME_CERT_SERVICE: &str = "unkai-mail-smime-private-cert";

/// Keychain service name for the passphrase that unlocks the S/MIME
/// `.p12` (#338).  X.509 counterpart to `PGP_PASSPHRASE_SERVICE`,
/// stored separately from the bundle for the same reasons: the `.p12`
/// can be backed up without leaking the passphrase, and the
/// per-account "Unlock automatically" toggle can flip this single
/// entry without touching the cert blob.
const SMIME_PASSPHRASE_SERVICE: &str = "unkai-mail-smime-passphrase";

/// Keychain service name for the MCP server's bearer token (#438).
/// Own service so revoking the AI integration can't touch mail or
/// Nextcloud credentials and vice versa.  One MCP server runs per
/// *profile* (#533), so entries are keyed `bearer-token:<profile-id>`
/// — one token per profile, otherwise a single token would unlock
/// every profile's data and defeat the isolation.
///
/// The token is the only secret in the MCP surface and the
/// keychain is the only place it ever persists: it is never
/// written into `AppSettings` and therefore never enters the
/// Nextcloud settings-sync bundle.
const MCP_TOKEN_SERVICE: &str = "unkai-mail-mcp";

/// Keychain "user" prefix for the per-profile MCP bearer token.
/// The pre-profile singleton lived under the bare prefix; see
/// [`migrate_legacy_mcp_token`].
const MCP_TOKEN_USER: &str = "bearer-token";

/// Keychain service name for the abuse.ch Auth-Key that unlocks the
/// URLhaus export (#165).
const URLHAUS_KEY_SERVICE: &str = "unkai-mail-urlhaus";

/// Keychain "user" for the abuse.ch Auth-Key.  Deliberately *not*
/// suffixed with a profile id: the snapshot the key downloads is
/// machine-scoped (`shared.db`, fetched by one process-wide worker),
/// so the key has the same scope.
const URLHAUS_KEY_USER: &str = "auth-key";

fn imap_password(account_id: &str) -> Secret {
    Secret::new(IMAP_SERVICE, account_id, "mail password")
}

fn nextcloud_password(nc_id: &str) -> Secret {
    Secret::new(NEXTCLOUD_SERVICE, nc_id, "Nextcloud app password")
}

fn pgp_private_key(account_id: &str) -> Secret {
    Secret::new(PGP_KEY_SERVICE, account_id, "PGP private key")
}

fn pgp_passphrase(account_id: &str) -> Secret {
    Secret::new(PGP_PASSPHRASE_SERVICE, account_id, "PGP passphrase")
}

fn smime_private_cert(account_id: &str) -> Secret {
    Secret::new(SMIME_CERT_SERVICE, account_id, "S/MIME identity")
}

fn smime_passphrase(account_id: &str) -> Secret {
    Secret::new(SMIME_PASSPHRASE_SERVICE, account_id, "S/MIME passphrase")
}

fn mcp_token(profile_id: &str) -> Secret {
    Secret::new(
        MCP_TOKEN_SERVICE,
        format!("{MCP_TOKEN_USER}:{profile_id}"),
        "MCP bearer token",
    )
}

fn urlhaus_auth_key() -> Secret {
    Secret::new(URLHAUS_KEY_SERVICE, URLHAUS_KEY_USER, "abuse.ch Auth-Key")
}

/// Every secret of a mail account.  A new kind belongs in here, or it
/// stays in the keychain when the account is removed.
fn mail_account_secrets(account_id: &str) -> [Secret; 5] {
    [
        imap_password(account_id),
        pgp_private_key(account_id),
        pgp_passphrase(account_id),
        smime_private_cert(account_id),
        smime_passphrase(account_id),
    ]
}

/// Delete every secret of a mail account.  Tries all of them and returns
/// the first error.
pub fn delete_mail_account_secrets(account_id: &str) -> Result<(), UnkaiError> {
    mail_account_secrets(account_id)
        .iter()
        .map(Secret::delete)
        .reduce(Result::and)
        .unwrap_or(Ok(()))
}

// Storing overwrites, deleting a missing entry is fine.  A getter that
// returns the plain value fails with `UnkaiError::Auth` if there is none,
// so the UI can ask for it.

/// The password for IMAP, SMTP and JMAP.
pub fn store_imap_password(account_id: &str, password: &str) -> Result<(), UnkaiError> {
    imap_password(account_id).write(password)
}

pub fn get_imap_password(account_id: &str) -> Result<String, UnkaiError> {
    imap_password(account_id).require()
}

pub fn store_nextcloud_password(nc_id: &str, app_password: &str) -> Result<(), UnkaiError> {
    nextcloud_password(nc_id).write(app_password)
}

pub fn get_nextcloud_password(nc_id: &str) -> Result<String, UnkaiError> {
    nextcloud_password(nc_id).require()
}

pub fn delete_nextcloud_password(nc_id: &str) -> Result<(), UnkaiError> {
    nextcloud_password(nc_id).delete()
}

/// Generating a new token invalidates the old one: there is exactly one
/// per profile (#533).
pub fn store_mcp_token(profile_id: &str, token: &str) -> Result<(), UnkaiError> {
    mcp_token(profile_id).write(token)
}

/// `Ok(None)` if the user never generated a token or revoked it.  The
/// server then answers every request with 401.
pub fn get_mcp_token(profile_id: &str) -> Result<Option<String>, UnkaiError> {
    mcp_token(profile_id).read()
}

pub fn has_mcp_token(profile_id: &str) -> Result<bool, UnkaiError> {
    Ok(get_mcp_token(profile_id)?.is_some())
}

/// The running server compares with a copy in memory, which the caller
/// has to clear too.
pub fn delete_mcp_token(profile_id: &str) -> Result<(), UnkaiError> {
    mcp_token(profile_id).delete()
}

/// Move the token from before profiles existed to this profile (#533).
/// Only call it while there is exactly one profile.
pub fn migrate_legacy_mcp_token(profile_id: &str) -> Result<(), UnkaiError> {
    migrate_slot(
        &Secret::new(MCP_TOKEN_SERVICE, MCP_TOKEN_USER, "legacy MCP bearer token"),
        &mcp_token(profile_id),
    )
}

/// The abuse.ch Auth-Key, shared by all profiles like `shared.db`.
pub fn store_urlhaus_auth_key(key: &str) -> Result<(), UnkaiError> {
    urlhaus_auth_key().write(key)
}

pub fn get_urlhaus_auth_key() -> Result<Option<String>, UnkaiError> {
    urlhaus_auth_key().read()
}

pub fn delete_urlhaus_auth_key() -> Result<(), UnkaiError> {
    urlhaus_auth_key().delete()
}

/// `armored_key` is stored as it is: check first that it parses.  The
/// keychain is the only place it lives in; the database only has the
/// fingerprint.
pub fn store_pgp_private_key(account_id: &str, armored_key: &str) -> Result<(), UnkaiError> {
    pgp_private_key(account_id).write(armored_key)
}

pub fn get_pgp_private_key(account_id: &str) -> Result<String, UnkaiError> {
    pgp_private_key(account_id).require()
}

pub fn delete_pgp_private_key(account_id: &str) -> Result<(), UnkaiError> {
    pgp_private_key(account_id).delete()
}

/// Only written if the user turned on "Unlock automatically".  Empty for
/// a key without a passphrase.
pub fn store_pgp_passphrase(account_id: &str, passphrase: &str) -> Result<(), UnkaiError> {
    pgp_passphrase(account_id).write(passphrase)
}

pub fn get_pgp_passphrase(account_id: &str) -> Result<String, UnkaiError> {
    pgp_passphrase(account_id).require()
}

/// An error only if the keychain itself doesn't work.
pub fn has_pgp_passphrase(account_id: &str) -> Result<bool, UnkaiError> {
    Ok(pgp_passphrase(account_id).read()?.is_some())
}

pub fn delete_pgp_passphrase(account_id: &str) -> Result<(), UnkaiError> {
    pgp_passphrase(account_id).delete()
}

/// The PKCS#12 file (certificate, private key, chain).  Check first that
/// it parses.  Stored as Base64, as keychains only take text.
pub fn store_smime_private_cert(account_id: &str, p12_der: &[u8]) -> Result<(), UnkaiError> {
    smime_private_cert(account_id).write(&B64.encode(p12_der))
}

pub fn get_smime_private_cert(account_id: &str) -> Result<Vec<u8>, UnkaiError> {
    B64.decode(smime_private_cert(account_id).require()?)
        .map_err(|e| UnkaiError::Storage(format!("failed to decode stored S/MIME identity: {e}")))
}

pub fn delete_smime_private_cert(account_id: &str) -> Result<(), UnkaiError> {
    smime_private_cert(account_id).delete()
}

/// Like [`store_pgp_passphrase`].
pub fn store_smime_passphrase(account_id: &str, passphrase: &str) -> Result<(), UnkaiError> {
    smime_passphrase(account_id).write(passphrase)
}

pub fn get_smime_passphrase(account_id: &str) -> Result<String, UnkaiError> {
    smime_passphrase(account_id).require()
}

pub fn has_smime_passphrase(account_id: &str) -> Result<bool, UnkaiError> {
    Ok(smime_passphrase(account_id).read()?.is_some())
}

pub fn delete_smime_passphrase(account_id: &str) -> Result<(), UnkaiError> {
    smime_passphrase(account_id).delete()
}
