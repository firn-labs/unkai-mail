//! The `CryptoBridge` implementation wired into the protocol crates
//! (#57 / #338, extracted in #476).
//!
//! `unkai-core` declares the trait so `unkai-imap` / `unkai-smtp` can
//! ask "decrypt this" or "sign that" without depending on a crypto
//! stack.  This is the concrete implementation that reaches into
//! `unkai-crypto` and the keychain.
//!
//! It was called `AppCryptoBridge` when it lived in `main.rs`.  It
//! never touched a Tauri type — the name only ever meant "the bridge
//! the Tauri layer installs" — so moving it out of that layer renames
//! it to `AppCryptoBridge`.

use unkai_core::UnkaiError;
use unkai_core::models::{Account, OutgoingEmail};
use unkai_smtp::Protection;
use unkai_store::Cache;
use unkai_store::cache::PgpKeySource;
use unkai_store::cache::PgpPublicKeyRow;
use unkai_store::cache::SmimeCertRow;
use unkai_store::cache::SmimeCertSource;
use unkai_store::credentials;

use crate::contacts::{decode_vcard_key_value, decode_vcard_smime_cert_value};

/// Pick the passphrase that should unlock this account's PGP key
/// for one operation (#341).
///
/// The rule:
///   - Non-empty caller-supplied value wins.  This is the case
///     where the user typed a passphrase into the MailView Decrypt
///     input or Compose's encryption ribbon — they explicitly
///     overrode whatever the keychain holds, so we trust the
///     freshly-typed value.
///   - Empty / missing caller value falls back to the keychain
///     entry written when the user enabled "Unlock automatically"
///     in Encryption Settings.  No keychain entry means no opt-in
///     for this account, which surfaces as a clean `Auth` error
///     the IPC layer can map to the right re-prompt UI.
///
/// Centralising the rule here (rather than copy-pasting the
/// `if empty { keychain } else { typed }` pattern across every
/// passphrase-consuming command) keeps the precedence consistent —
/// any future operation that takes a passphrase should call this
/// helper instead of inventing its own resolution.
pub fn resolve_pgp_passphrase(account_id: &str, supplied: &str) -> Result<String, UnkaiError> {
    if !supplied.is_empty() {
        return Ok(supplied.to_string());
    }
    credentials::get_pgp_passphrase(account_id)
}

/// S/MIME counterpart to [`resolve_pgp_passphrase`] (#338).  Same
/// precedence: a non-empty caller-supplied value (what the user typed
/// into the Decrypt prompt) wins; otherwise fall back to the keychain
/// entry written by the per-account "Unlock automatically" opt-in.  A
/// missing entry surfaces as `UnkaiError::Auth` so the receive bridge's
/// best-effort loader treats it as "no S/MIME passphrase available" and
/// leaves the identity unloaded.
pub fn resolve_smime_passphrase(account_id: &str, supplied: &str) -> Result<String, UnkaiError> {
    if !supplied.is_empty() {
        return Ok(supplied.to_string());
    }
    credentials::get_smime_passphrase(account_id)
}

/// The keys to read an account's mail with.
///
/// An archive has none of its own: its mail may have been sent to any of
/// the user's addresses.  So it gets the keys of all accounts in the
/// profile, and the profile's main cache with the senders' public keys
/// instead of the archive's own database (#658).
pub struct KeySource {
    cache: Cache,
    account_ids: Vec<String>,
}

impl KeySource {
    /// `cache` is always the profile's main cache.
    pub fn new(account_id: &str, cache: &Cache) -> Result<Self, UnkaiError> {
        let account_ids = if unkai_core::archive_id::is_archive(account_id) {
            unkai_store::account_store::load_accounts(cache)?
                .into_iter()
                .map(|a| a.id)
                .collect()
        } else {
            vec![account_id.to_string()]
        };
        Ok(Self {
            cache: cache.clone(),
            account_ids,
        })
    }

    /// Is a passphrase saved ("Unlock automatically"), so mail may open
    /// without asking for one?
    pub fn unlocks_automatically(&self) -> Result<bool, UnkaiError> {
        for id in &self.account_ids {
            if credentials::has_pgp_passphrase(id)? || credentials::has_smime_passphrase(id)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// Concrete `CryptoBridge` implementation used at the Tauri-command
/// boundary.  Holds the account's signing key (the user just unlocked
/// it via the passphrase prompt) plus a `Cache` handle for recipient
/// public-key lookups.  Short-lived: rebuilt per send / per fetch
/// because the passphrase shouldn't outlive one operation.
pub struct AppCryptoBridge {
    /// Pre-parsed and (logically) unlocked OpenPGP private key.  rpgp
    /// doesn't actually unlock until it needs the secret material, so
    /// this wrapper carries the passphrase too.  Empty on the receive
    /// path when the account has no PGP key configured (e.g. an
    /// S/MIME-only account) — the PGP trait methods then surface a clean
    /// `Auth` error rather than the bridge refusing to build.
    ///
    /// Sending uses exactly one key.  Receiving may hold several, see
    /// [`KeySource`], and tries them in turn.
    pub private_keys: Vec<unkai_crypto::PrivateKey>,
    /// The account's S/MIME identity (leaf cert + private key), parsed
    /// from the stored `.p12` (#338).  Empty for the PGP-only send path
    /// and whenever the account hasn't imported an S/MIME cert; the
    /// `decrypt_smime` method errors cleanly when it's missing.
    pub smime_identities: Vec<unkai_crypto::CertificateWithKey>,
    /// There is an S/MIME certificate that the passphrase didn't open.
    pub smime_locked: bool,
    /// Used to look up recipient public keys by email at encrypt
    /// time and trusted-signer keys at verify time.  Cheap to clone
    /// because `Cache` is an `Arc` internally.
    pub cache: Cache,
    /// The address the keys above belong to.  Only set for sending, so
    /// that mail to ourselves can use them.
    own_address: Option<String>,
    /// Our own S/MIME certificate for drafts, which needs no passphrase.
    own_smime_cert: Option<unkai_crypto::Certificate>,
}

/// Keep our own certificate, so that drafts can be encrypted later
/// without the passphrase that the `.p12` needs.
pub fn remember_own_certificate(
    cache: &Cache,
    account_id: &str,
    identity: &unkai_crypto::CertificateWithKey,
) {
    let store = || -> Result<(), UnkaiError> {
        let cert = identity.leaf_certificate();
        let account = crate::support::load_account(cache, account_id)?;
        Ok(cache.upsert_smime_cert(&SmimeCertRow {
            fingerprint: cert.fingerprint(),
            email: Some(account.email),
            der_cert: cert.to_der()?,
            source: SmimeCertSource::Manual,
            added_at: chrono::Utc::now().timestamp(),
        })?)
    };
    if let Err(e) = store() {
        tracing::warn!("could not store the own certificate of '{account_id}': {e}");
    }
}

impl AppCryptoBridge {
    /// Build a PGP bridge from the account's stored armored key plus a
    /// freshly-prompted passphrase.  The caller is responsible for
    /// asking the user — we never read the passphrase from the
    /// keychain (the "re-prompt per operation" decision in #57).
    /// Returns `UnkaiError::Auth` when the keychain has no key entry
    /// for this account, so the IPC layer routes the user to the
    /// "set up encryption" flow rather than surfacing a raw error.
    ///
    /// This is the **send-side** constructor — it requires a PGP key
    /// because the only caller (the SMTP send path) is already gated on
    /// `encryption_mode == "pgp"`.  The receive path uses
    /// [`Self::for_receive`] instead, which loads whichever
    /// stacks the account has and tolerates either being absent.
    pub fn for_account(
        account: &Account,
        passphrase: &str,
        cache: Cache,
    ) -> Result<Self, UnkaiError> {
        let armored = credentials::get_pgp_private_key(&account.id)?;
        let private_key = unkai_crypto::parse_private_key(armored.as_bytes(), Some(passphrase))
            .map_err(|e| UnkaiError::Crypto(format!("Stored PGP key won't parse: {e}")))?;
        Ok(Self {
            private_keys: vec![private_key],
            smime_identities: Vec::new(),
            smime_locked: false,
            cache,
            own_address: Some(account.email.clone()),
            own_smime_cert: None,
        })
    }

    /// Build an **S/MIME send-side** bridge (#338).  Sibling of
    /// [`Self::for_account`] for the S/MIME stack.
    ///
    /// `passphrase` is `Some` only when the send mode needs our own
    /// private identity (the `multipart/signed` sign-only path, and a
    /// future nested sign-then-encrypt): the `.p12` is loaded from the
    /// keychain and unlocked, with a wrong/missing passphrase surfacing
    /// as the usual `parse_pkcs12` error so the IPC layer can re-prompt.
    /// `None` is the **encrypt-only** case (`encryption_mode == "smime"`),
    /// which needs only the recipients' public certs.  Our own identity is
    /// then only used for the Sent copy and may be missing, so an account
    /// can encrypt to others before it has imported its own cert.
    pub fn for_account_smime_send(
        account: &Account,
        passphrase: Option<&str>,
        cache: Cache,
    ) -> Result<Self, UnkaiError> {
        let load = |supplied: &str| {
            let p12 = credentials::get_smime_private_cert(&account.id)?;
            let resolved = resolve_smime_passphrase(&account.id, supplied)?;
            unkai_crypto::parse_pkcs12(&p12, &resolved)
        };
        let smime_identity = match passphrase {
            Some(supplied) => Some(load(supplied)?),
            None => load("").ok(),
        };
        if let Some(identity) = &smime_identity {
            remember_own_certificate(&cache, &account.id, identity);
        }
        Ok(Self {
            private_keys: Vec::new(),
            smime_identities: smime_identity.into_iter().collect(),
            smime_locked: false,
            cache,
            own_address: Some(account.email.clone()),
            own_smime_cert: None,
        })
    }

    /// The key to encrypt a draft with, `None` for a draft that is stored
    /// as plain text.  Only the public half is needed, so nobody has to
    /// type a passphrase to save a draft.
    pub fn for_draft(
        account: &Account,
        email: &OutgoingEmail,
        cache: &Cache,
    ) -> Result<Option<Self>, UnkaiError> {
        let mut bridge = Self::verify_only(cache.clone());
        // The draft is read with this account's keys, also if another
        // sender is selected.
        bridge.own_address = Some(extract_bare_address(&email.from));
        let found = match Protection::of(email)? {
            Protection::None | Protection::PgpSigned | Protection::SmimeSigned => return Ok(None),
            Protection::PgpEncrypted => {
                if let Ok(armored) = credentials::get_pgp_private_key(&account.id) {
                    let key = unkai_crypto::parse_private_key(armored.as_bytes(), None)?;
                    bridge.private_keys.push(key);
                }
                !bridge.private_keys.is_empty()
            }
            Protection::SmimeEncrypted => {
                bridge.own_smime_cert = own_certificate(account, cache)?;
                bridge.own_smime_cert.is_some()
            }
        };
        if found {
            return Ok(Some(bridge));
        }
        Err(UnkaiError::Crypto(
            if account.smime_cert_fingerprint.is_some()
                && Protection::of(email)? == Protection::SmimeEncrypted
            {
                "The draft can't be encrypted yet. Turn on \"Unlock automatically\" for your \
                 S/MIME certificate once, or turn off encryption to save it as plain text."
            } else {
                "The draft can't be encrypted because this account has no key of its own. \
                 Import one, or turn off encryption to save it as plain text."
            }
            .into(),
        ))
    }

    /// Build a bridge for the **receive** path, loading every encryption
    /// stack the account has configured (#338).  Unlike
    /// [`Self::for_account`] this never fails on a missing identity — the
    /// receive path can't know whether an inbound message is PGP or
    /// S/MIME until it parses the envelope, so we load both best-effort
    /// and let the per-stack decrypt method surface a clean error if the
    /// message turns out to need a stack we couldn't load.
    ///
    /// `supplied_passphrase` is whatever the user typed into the Decrypt
    /// prompt (empty on the background-decrypt path).  It's tried against
    /// *both* stacks of every account in `keys`:
    /// - PGP: rpgp defers passphrase checking, so a wrong/empty value
    ///   parses fine here and only fails if a PGP message actually needs
    ///   decrypting with it.
    /// - S/MIME: PKCS#12 verifies the passphrase at parse time (MAC), so
    ///   a value that doesn't match the `.p12` simply leaves
    ///   that identity out; that's correct, because a non-matching
    ///   passphrase means this typed value was for another key.
    ///
    /// Each stack falls back to its keychain "Unlock automatically"
    /// passphrase when `supplied_passphrase` is empty, via
    /// [`resolve_pgp_passphrase`] / [`resolve_smime_passphrase`].
    pub fn for_receive(keys: &KeySource, supplied_passphrase: &str) -> Self {
        let mut bridge = Self::verify_only(keys.cache.clone());
        for account_id in &keys.account_ids {
            if let Ok(armored) = credentials::get_pgp_private_key(account_id)
                && let Ok(passphrase) = resolve_pgp_passphrase(account_id, supplied_passphrase)
            {
                match unkai_crypto::parse_private_key(armored.as_bytes(), Some(&passphrase)) {
                    Ok(k) => bridge.private_keys.push(k),
                    Err(e) => tracing::debug!(
                        "receive bridge: stored PGP key won't parse for '{account_id}': {e}"
                    ),
                }
            }
            if let Ok(p12) = credentials::get_smime_private_cert(account_id)
                && let Ok(passphrase) = resolve_smime_passphrase(account_id, supplied_passphrase)
            {
                match unkai_crypto::parse_pkcs12(&p12, &passphrase) {
                    Ok(id) => bridge.smime_identities.push(id),
                    Err(e) => {
                        bridge.smime_locked = true;
                        tracing::debug!(
                            "receive bridge: stored S/MIME cert won't unlock for '{account_id}': {e}"
                        );
                    }
                }
            }
        }
        bridge
    }

    /// Build a bridge that can only **verify** signatures (#644).
    ///
    /// Checking a signature needs the *sender's* public key (OpenPGP)
    /// or certificate (S/MIME), both of which come from the cache, plus
    /// the bundled CA roots.  It never needs the user's own private key,
    /// so this constructor skips the keychain entirely: no passphrase
    /// lookup, no key parse, and it works for accounts that have no
    /// encryption set up at all.  That keeps verification cheap enough
    /// to run on every open of a signed message.
    ///
    /// The decrypt / sign methods on a bridge built this way return the
    /// usual clean "no key configured" `Auth` error.
    pub fn verify_only(cache: Cache) -> Self {
        Self {
            private_keys: Vec::new(),
            smime_identities: Vec::new(),
            smime_locked: false,
            cache,
            own_address: None,
            own_smime_cert: None,
        }
    }

    fn is_own_address(&self, email: &str) -> bool {
        self.own_address
            .as_deref()
            .is_some_and(|own| own.eq_ignore_ascii_case(email.trim()))
    }

    /// `true` when at least one encryption stack loaded — used by the
    /// background-decrypt path to skip the per-message fetch loop
    /// entirely when neither a PGP key nor an S/MIME identity is
    /// available (e.g. the user hasn't enabled "Unlock automatically"
    /// for either stack), exactly as the old PGP-only path bailed when
    /// the keychain passphrase didn't resolve.
    pub fn can_decrypt(&self) -> bool {
        !self.private_keys.is_empty() || !self.smime_identities.is_empty()
    }

    /// The unlocked PGP key, or a clean `Auth` error when the account
    /// has none configured.  Centralised so the four PGP trait methods
    /// don't each repeat the `Option` unwrap, and so the error the IPC
    /// layer sees ("no PGP key") routes to the same "set up encryption"
    /// prompt as the missing-keychain-entry case.
    pub fn pgp_key(&self) -> Result<&unkai_crypto::PrivateKey, UnkaiError> {
        self.private_keys
            .first()
            .ok_or_else(|| UnkaiError::Auth("No PGP key is configured for this account".into()))
    }

    /// Like [`Self::pgp_key`], for the S/MIME identity.
    fn smime_identity(&self) -> Result<&unkai_crypto::CertificateWithKey, UnkaiError> {
        self.smime_identities.first().ok_or_else(|| {
            if self.smime_locked {
                UnkaiError::Crypto("Wrong encryption passphrase".into())
            } else {
                UnkaiError::Auth("No S/MIME certificate is configured for this account".into())
            }
        })
    }

    /// Resolve `recipient_emails` to the cached public keys we hold for
    /// each address.  Two-stage lookup:
    ///   1. The dedicated `pgp_public_keys` cache (fast path — hit on
    ///      any address whose key was imported via the AccountSettings
    ///      panel, the Compose paste flow, or the auto-import from a
    ///      vCard `KEY:` property on the last CardDAV sync).
    ///   2. Fallback: scan the `contacts` table for a vCard that has
    ///      this recipient as one of its emails *and* carries a
    ///      `KEY:` value.  Covers the case where the user added a
    ///      key directly via the contact form's Encryption section
    ///      but the post-save push into `pgp_public_keys` failed
    ///      silently (#57 follow-up — was the symptom that made this
    ///      fallback necessary in the first place).  On success the
    ///      key is best-effort upserted into `pgp_public_keys` so
    ///      the next send hits the fast path.
    ///
    /// Returns `CryptoKeyNotFound` only when *both* stages come up
    /// empty so the Compose layer can prompt the user to paste a key.
    pub fn collect_recipient_keys(
        &self,
        recipient_emails: &[String],
    ) -> Result<Vec<unkai_crypto::PublicKey>, UnkaiError> {
        let mut out = Vec::with_capacity(recipient_emails.len());
        for email in recipient_emails {
            if self.is_own_address(email)
                && let Some(key) = self.private_keys.first()
            {
                out.push(key.public_key());
                continue;
            }
            // Stage 1 — fast path against pgp_public_keys.
            let rows = self
                .cache
                .get_pgp_public_keys_for_email(email)
                .map_err(UnkaiError::from)?;
            if let Some(row) = rows.into_iter().next() {
                let key = unkai_crypto::parse_public_key(row.armored_key.as_bytes())?;
                out.push(key);
                continue;
            }

            // Stage 2 — scan vCards.  `find_contact_vcards_with_email`
            // already filters down to vCards whose email list
            // contains the recipient, so this loop is bounded by
            // however many contacts share this address (typically 1).
            let vcards = self
                .cache
                .find_contact_vcards_with_email(email)
                .map_err(UnkaiError::from)?;
            let mut found: Option<unkai_crypto::PublicKey> = None;
            for vcard_raw in vcards {
                let parsed = match unkai_carddav::parse_vcard(&vcard_raw) {
                    Ok(p) => p,
                    Err(_) => continue,
                };
                for raw_key in parsed.keys {
                    let armored = match decode_vcard_key_value(&raw_key) {
                        Some(b) => b,
                        None => continue,
                    };
                    let key = match unkai_crypto::parse_public_key(&armored) {
                        Ok(k) => k,
                        Err(e) => {
                            tracing::warn!(
                                "Skipping unparseable PGP key on vCard for {email}: {e}"
                            );
                            continue;
                        }
                    };
                    // Best-effort warm the dedicated cache so the
                    // next send for this recipient hits stage 1.
                    let armored_string =
                        String::from_utf8(armored.clone()).unwrap_or_else(|_| String::new());
                    if !armored_string.is_empty() {
                        let _ = self.cache.upsert_pgp_public_key(&PgpPublicKeyRow {
                            fingerprint: key.fingerprint(),
                            email: Some(email.clone()),
                            armored_key: armored_string,
                            source: PgpKeySource::Vcard,
                            added_at: chrono::Utc::now().timestamp(),
                        });
                    }
                    found = Some(key);
                    break;
                }
                if found.is_some() {
                    break;
                }
            }
            match found {
                Some(key) => out.push(key),
                None => return Err(UnkaiError::CryptoKeyNotFound(email.clone())),
            }
        }
        Ok(out)
    }

    /// Resolve `recipient_emails` to the cached X.509 certificates we
    /// hold for each address (S/MIME counterpart to
    /// [`Self::collect_recipient_keys`], #338).  Two-stage lookup that
    /// mirrors the PGP path:
    ///
    ///   1. **Fast path** — the dedicated `smime_certs` cache (populated
    ///      by the `smime_import_public_cert` paste/file flow from
    ///      Chunk 2 and the vCard auto-import from Chunk 8).  The most
    ///      recently added cert for the address wins, matching how the
    ///      PGP fast path takes the first cached key.
    ///   2. **Fallback** — scan the `contacts` table for a vCard that
    ///      lists this recipient *and* carries an X.509 `KEY:` value.
    ///      Covers the window between adding a contact and the next
    ///      CardDAV sync's auto-import, and the case where that import
    ///      upsert failed silently.  On success the cert is best-effort
    ///      warmed into `smime_certs` so the next send hits stage 1.
    ///
    /// Returns `CryptoKeyNotFound` only when *both* stages come up empty,
    /// so Compose can prompt the user to import a cert.
    pub fn collect_recipient_smime_certs(
        &self,
        recipient_emails: &[String],
    ) -> Result<Vec<unkai_crypto::Certificate>, UnkaiError> {
        let mut out = Vec::with_capacity(recipient_emails.len());
        for email in recipient_emails {
            if self.is_own_address(email) {
                if let Some(identity) = self.smime_identities.first() {
                    out.push(identity.leaf_certificate());
                    continue;
                }
                if let Some(cert) = &self.own_smime_cert {
                    out.push(cert.clone());
                    continue;
                }
            }
            // Stage 1 — fast path against smime_certs.
            let rows = self
                .cache
                .get_smime_certs_for_email(email)
                .map_err(UnkaiError::from)?;
            if let Some(row) = rows.into_iter().next() {
                out.push(unkai_crypto::parse_der_cert(&row.der_cert)?);
                continue;
            }

            // Stage 2 — scan vCards whose email list contains this
            // recipient for an X.509 `KEY:` value.
            let vcards = self
                .cache
                .find_contact_vcards_with_email(email)
                .map_err(UnkaiError::from)?;
            let mut found: Option<unkai_crypto::Certificate> = None;
            'vcards: for vcard_raw in vcards {
                let parsed = match unkai_carddav::parse_vcard(&vcard_raw) {
                    Ok(p) => p,
                    Err(_) => continue,
                };
                for raw_key in parsed.keys {
                    let der_or_pem = match decode_vcard_smime_cert_value(&raw_key) {
                        Some(b) => b,
                        None => continue,
                    };
                    let cert = match unkai_crypto::parse_der_cert(&der_or_pem)
                        .or_else(|_| unkai_crypto::parse_pem_cert(&der_or_pem))
                    {
                        Ok(c) => c,
                        Err(e) => {
                            tracing::warn!(
                                "Skipping unparseable S/MIME cert on vCard for {email}: {e}"
                            );
                            continue;
                        }
                    };
                    // Best-effort warm the dedicated cache so the next
                    // send for this recipient hits stage 1.  Bind under
                    // the address we were asked for so the lookup keys
                    // line up even if the cert's SAN differs.
                    if let Ok(der_cert) = cert.to_der() {
                        let _ = self.cache.upsert_smime_cert(&SmimeCertRow {
                            fingerprint: cert.fingerprint(),
                            email: Some(email.clone()),
                            der_cert,
                            source: SmimeCertSource::Vcard,
                            added_at: chrono::Utc::now().timestamp(),
                        });
                    }
                    found = Some(cert);
                    break 'vcards;
                }
            }
            match found {
                Some(cert) => out.push(cert),
                None => return Err(UnkaiError::CryptoKeyNotFound(email.clone())),
            }
        }
        Ok(out)
    }

    /// Gather the X.509 certs we already hold for an inbound message's
    /// sender — the TOFU candidate set for [`unkai_crypto::smime_verify`]
    /// (#338 trust model).  `sender_from` is the raw `From` value
    /// (`"Name <addr>"` or a bare address); we extract the address and
    /// look it up in the `smime_certs` cache.
    ///
    /// Unlike [`Self::collect_recipient_smime_certs`], a sender with no
    /// cached cert is **not** an error — it just means we can't establish
    /// TOFU trust, and the verifier falls back to CA-chain or amber
    /// "untrusted issuer".  Unparseable cached rows are skipped rather
    /// than failing the whole verify.
    pub fn collect_sender_smime_certs(
        &self,
        sender_from: &str,
    ) -> Result<Vec<unkai_crypto::Certificate>, UnkaiError> {
        let address = extract_bare_address(sender_from);
        let rows = self
            .cache
            .get_smime_certs_for_email(&address)
            .map_err(UnkaiError::from)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            match unkai_crypto::parse_der_cert(&row.der_cert) {
                Ok(cert) => out.push(cert),
                Err(e) => tracing::warn!(
                    "Skipping unparseable cached S/MIME cert fp={} for sender verify: {e}",
                    row.fingerprint
                ),
            }
        }
        Ok(out)
    }

    /// Materialise every cached public key as a trust set for
    /// `decrypt_and_verify`.  Cheap because the cache returns plain
    /// armored strings — rpgp does the parse work.  Errors on
    /// individual rows are logged and skipped rather than failing
    /// the whole decrypt: a malformed cached key shouldn't block
    /// the user from reading the message.
    pub fn collect_all_trusted_keys(&self) -> Result<Vec<unkai_crypto::PublicKey>, UnkaiError> {
        let rows = self
            .cache
            .list_pgp_public_keys()
            .map_err(UnkaiError::from)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            match unkai_crypto::parse_public_key(row.armored_key.as_bytes()) {
                Ok(k) => out.push(k),
                Err(e) => tracing::warn!(
                    "Skipping cached public key fp={} (parse failed): {e}",
                    row.fingerprint
                ),
            }
        }
        Ok(out)
    }
}

/// The certificate of the account's S/MIME identity.  `None` if there is
/// none, or if it was never unlocked since we keep it.
fn own_certificate(
    account: &Account,
    cache: &Cache,
) -> Result<Option<unkai_crypto::Certificate>, UnkaiError> {
    if let Some(fingerprint) = &account.smime_cert_fingerprint
        && let Some(row) = cache.get_smime_cert_by_fingerprint(fingerprint)?
    {
        return unkai_crypto::parse_der_cert(&row.der_cert).map(Some);
    }
    let bridge = AppCryptoBridge::for_account_smime_send(account, None, cache.clone())?;
    Ok(bridge
        .smime_identities
        .first()
        .map(unkai_crypto::CertificateWithKey::leaf_certificate))
}

impl unkai_core::crypto::CryptoBridge for AppCryptoBridge {
    fn decrypt(
        &self,
        ciphertext_armor: &[u8],
    ) -> Result<unkai_core::crypto::DecryptedPayload, UnkaiError> {
        let trusted = self.collect_all_trusted_keys()?;
        let trusted_refs: Vec<&unkai_crypto::PublicKey> = trusted.iter().collect();
        self.pgp_key()?;
        let result = try_each(&self.private_keys, |key| {
            unkai_crypto::decrypt_and_verify(ciphertext_armor, key, &trusted_refs)
        })?;
        Ok(unkai_core::crypto::DecryptedPayload {
            plaintext: result.plaintext,
            signature_status: result.signature_status.map(serialize_signature_status),
            signer_fingerprint: result.signer_fingerprint,
        })
    }

    fn decrypt_smime(
        &self,
        cms_der: &[u8],
    ) -> Result<unkai_core::crypto::DecryptedPayload, UnkaiError> {
        self.smime_identity()?;
        let result = try_each(&self.smime_identities, |identity| {
            unkai_crypto::smime_decrypt(cms_der, identity)
        })?;
        Ok(unkai_core::crypto::DecryptedPayload {
            plaintext: result.plaintext,
            // An inner signature is part of the plaintext; the receive
            // path opens it with `open_smime_signed` / `verify_smime`.
            signature_status: None,
            signer_fingerprint: None,
        })
    }

    fn verify(
        &self,
        signed_payload: &[u8],
        signature_armor: &[u8],
    ) -> Result<unkai_core::crypto::VerifyOutcome, UnkaiError> {
        let trusted = self.collect_all_trusted_keys()?;
        let trusted_refs: Vec<&unkai_crypto::PublicKey> = trusted.iter().collect();
        let (status, signer_fingerprint) =
            unkai_crypto::verify_detached(signed_payload, signature_armor, &trusted_refs)?;
        Ok(unkai_core::crypto::VerifyOutcome {
            status: serialize_signature_status(status),
            signer_fingerprint,
        })
    }

    fn verify_smime(
        &self,
        signed_payload: &[u8],
        signature_der: &[u8],
        sender_from: &str,
    ) -> Result<unkai_core::crypto::VerifyOutcome, UnkaiError> {
        // The bundled Mozilla roots are the chain-trust anchors.  Built
        // per call to sidestep stashing a (non-`Clone`) `X509Store` on the
        // bridge; the ~150 DER parses are cheap next to fetching the mail,
        // and verification only runs on the signed-message minority.
        let trust_store = unkai_crypto::build_mozilla_trust_store()?;
        let candidates = self.collect_sender_smime_certs(sender_from)?;
        let candidate_refs: Vec<&unkai_crypto::Certificate> = candidates.iter().collect();
        let outcome = unkai_crypto::smime_verify(
            signed_payload,
            signature_der,
            &candidate_refs,
            &trust_store,
        )?;
        Ok(unkai_core::crypto::VerifyOutcome {
            status: serialize_signature_status(outcome.status),
            signer_fingerprint: outcome.signer_fingerprint,
        })
    }

    fn open_smime_signed(
        &self,
        cms_der: &[u8],
        sender_from: &str,
    ) -> Result<unkai_core::crypto::DecryptedPayload, UnkaiError> {
        let plaintext = unkai_crypto::smime_signed_content(cms_der)?;
        let outcome = self.verify_smime(&plaintext, cms_der, sender_from)?;
        Ok(unkai_core::crypto::DecryptedPayload {
            plaintext,
            signature_status: Some(outcome.status),
            signer_fingerprint: outcome.signer_fingerprint,
        })
    }

    fn encrypt(
        &self,
        inner_mime: &[u8],
        recipient_emails: &[String],
        sign: bool,
    ) -> Result<unkai_core::crypto::EncryptedOutput, UnkaiError> {
        let recipient_keys = self.collect_recipient_keys(recipient_emails)?;
        let recipient_refs: Vec<&unkai_crypto::PublicKey> = recipient_keys.iter().collect();
        let armored = if sign {
            unkai_crypto::sign_and_encrypt(inner_mime, self.pgp_key()?, &recipient_refs)?
        } else {
            unkai_crypto::encrypt(inner_mime, &recipient_refs)?
        };
        Ok(unkai_core::crypto::EncryptedOutput {
            ciphertext_armor: armored,
        })
    }

    fn sign(&self, signed_payload: &[u8]) -> Result<Vec<u8>, UnkaiError> {
        unkai_crypto::sign_detached(signed_payload, self.pgp_key()?)
    }

    fn encrypt_smime(
        &self,
        inner_mime: &[u8],
        recipient_emails: &[String],
    ) -> Result<Vec<u8>, UnkaiError> {
        let certs = self.collect_recipient_smime_certs(recipient_emails)?;
        let cert_refs: Vec<&unkai_crypto::Certificate> = certs.iter().collect();
        unkai_crypto::smime_encrypt(inner_mime, &cert_refs)
    }

    fn sign_smime(&self, signed_payload: &[u8]) -> Result<Vec<u8>, UnkaiError> {
        unkai_crypto::smime_sign(signed_payload, self.smime_identity()?)
    }
}

/// Use the first key that works.  Fails with the last key's error.
/// `keys` must not be empty.
fn try_each<K, T>(
    keys: &[K],
    mut decrypt: impl FnMut(&K) -> Result<T, UnkaiError>,
) -> Result<T, UnkaiError> {
    let mut result = Err(UnkaiError::Auth("No key is configured".into()));
    for key in keys {
        result = decrypt(key);
        if result.is_ok() {
            break;
        }
    }
    result
}

/// Pull the bare address out of a `From`-style value: `"Name <a@b>"`
/// → `"a@b"`, a bare `"a@b"` unchanged.  Keyed verbatim (no case
/// folding) into the `smime_certs` lookup, matching how the recipient
/// path passes addresses straight through.
pub fn extract_bare_address(from: &str) -> String {
    match (from.rfind('<'), from.rfind('>')) {
        (Some(start), Some(end)) if start < end => from[start + 1..end].trim().to_string(),
        _ => from.trim().to_string(),
    }
}

/// Convert the typed `unkai_crypto::SignatureStatus` enum to the
/// kebab-case string the rest of the workspace (cache columns, JSON
/// IPC payload, Svelte UI) consumes.  Single source of truth so the
/// strings don't drift between Rust and TypeScript.
pub fn serialize_signature_status(status: unkai_crypto::SignatureStatus) -> String {
    match status {
        unkai_crypto::SignatureStatus::Valid => "valid".into(),
        unkai_crypto::SignatureStatus::Invalid => "invalid".into(),
        unkai_crypto::SignatureStatus::UnknownSigner => "unknown-signer".into(),
        unkai_crypto::SignatureStatus::ValidUntrustedIssuer => "valid-untrusted-issuer".into(),
        unkai_crypto::SignatureStatus::ValidExpiredCert => "valid-expired-cert".into(),
    }
}

#[cfg(test)]
mod tests {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use openssl::asn1::Asn1Time;
    use openssl::cms::{CMSOptions, CmsContentInfo};
    use openssl::hash::MessageDigest;
    use openssl::pkcs12::Pkcs12;
    use openssl::pkey::{PKey, Private};
    use openssl::rsa::Rsa;
    use openssl::stack::Stack;
    use openssl::symm::Cipher;
    use openssl::x509::{X509, X509Name};
    use unkai_store::cache::CompleteMessage;

    use super::*;
    use crate::archives::tests::Setup;

    const ALICE: &str = "alice@example.com";
    /// Signed content the way Outlook writes it, without mail headers.
    const CONTENT: &[u8] = b"MIME-Version: 1.0\r\n\
        Content-Type: multipart/mixed; boundary=m\r\n\r\n\
        --m\r\nContent-Type: text/plain\r\n\r\nthe plan\r\n\
        --m\r\nContent-Type: application/pdf; name=a.pdf\r\n\
        Content-Disposition: attachment; filename=a.pdf\r\n\r\nPDF\r\n--m--\r\n";

    struct Person {
        cert: X509,
        key: PKey<Private>,
    }

    impl Person {
        fn new(name: &str) -> Self {
            let key = PKey::from_rsa(Rsa::generate(2048).unwrap()).unwrap();
            let mut subject = X509Name::builder().unwrap();
            subject.append_entry_by_text("CN", name).unwrap();
            let subject = subject.build();
            let mut cert = X509::builder().unwrap();
            cert.set_version(2).unwrap();
            cert.set_subject_name(&subject).unwrap();
            cert.set_issuer_name(&subject).unwrap();
            cert.set_pubkey(&key).unwrap();
            let (from, to) = (Asn1Time::days_from_now(0), Asn1Time::days_from_now(9));
            cert.set_not_before(&from.unwrap()).unwrap();
            cert.set_not_after(&to.unwrap()).unwrap();
            cert.sign(&key, MessageDigest::sha256()).unwrap();
            let cert = cert.build();
            Self { cert, key }
        }

        fn identity(&self) -> unkai_crypto::CertificateWithKey {
            let mut p12 = Pkcs12::builder();
            p12.name("me").pkey(&self.key).cert(&self.cert);
            let p12 = p12.build2("pw").unwrap().to_der().unwrap();
            unkai_crypto::parse_pkcs12(&p12, "pw").unwrap()
        }

        fn sign(&self, content: &[u8]) -> Vec<u8> {
            let (cert, key) = (Some(&*self.cert), Some(&*self.key));
            CmsContentInfo::sign(cert, key, None, Some(content), CMSOptions::BINARY)
                .unwrap()
                .to_der()
                .unwrap()
        }

        fn encrypt(&self, content: &[u8]) -> Vec<u8> {
            let mut to = Stack::new().unwrap();
            to.push(self.cert.clone()).unwrap();
            CmsContentInfo::encrypt(&to, content, Cipher::aes_256_cbc(), CMSOptions::BINARY)
                .unwrap()
                .to_der()
                .unwrap()
        }

        /// Add the certificate to the ones known for `email`.
        fn known_as(&self, email: &str, cache: &Cache) {
            let der_cert = self.cert.to_der().unwrap();
            let cert = unkai_crypto::parse_der_cert(&der_cert).unwrap();
            cache
                .upsert_smime_cert(&SmimeCertRow {
                    fingerprint: cert.fingerprint(),
                    email: Some(email.into()),
                    der_cert,
                    source: SmimeCertSource::Manual,
                    added_at: 0,
                })
                .unwrap();
        }
    }

    fn pkcs7(headers: &str, cms: &[u8]) -> Vec<u8> {
        format!(
            "{headers}Content-Type: application/pkcs7-mime; name=smime.p7m\r\n\
             Content-Transfer-Encoding: base64\r\n\r\n{}\r\n",
            STANDARD.encode(cms)
        )
        .into_bytes()
    }

    fn mail(cms: &[u8]) -> Vec<u8> {
        pkcs7(
            "From: Alice <alice@example.com>\r\nSubject: Plan\r\nMIME-Version: 1.0\r\n",
            cms,
        )
    }

    /// Encrypting needs neither the `.p12` nor its passphrase, so no
    /// keychain entry exists here.
    #[test]
    fn a_draft_is_encrypted_with_our_own_certificate() {
        use unkai_core::crypto::CryptoBridge;

        let me = Person::new("me");
        let cache = Cache::open_in_memory().unwrap();
        me.known_as("me@example.com", &cache);
        let mut account: Account = serde_json::from_value(serde_json::json!({
            "id": "draft-test", "display_name": "Me", "email": "me@example.com",
            "imap_host": "imap.example.com", "imap_port": 993,
            "smtp_host": "smtp.example.com", "smtp_port": 465,
            "smime_cert_fingerprint": me.identity().fingerprint(),
        }))
        .unwrap();
        let mut email: OutgoingEmail = serde_json::from_value(serde_json::json!({
            "from": "Me <me@example.com>", "to": [], "cc": [], "bcc": [],
            "subject": "Plan", "body_text": "top secret", "attachments": [],
            "encryption_mode": "smime",
        }))
        .unwrap();

        let bridge = AppCryptoBridge::for_draft(&account, &email, &cache)
            .unwrap()
            .unwrap();
        let raw = unkai_smtp::build_draft(&email, Some(&bridge as &dyn CryptoBridge)).unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("top secret"));
        let mut reader = AppCryptoBridge::verify_only(cache.clone());
        reader.smime_identities = vec![me.identity()];
        let opened =
            unkai_imap::parse_eml_bytes_with_crypto(&raw, "D:1", "a", "D", Some(&reader)).unwrap();
        assert_eq!(opened.body_text.unwrap().trim(), "top secret");

        // Without a certificate it isn't saved at all.
        account.smime_cert_fingerprint = None;
        assert!(AppCryptoBridge::for_draft(&account, &email, &cache).is_err());
        email.encryption_mode = None;
        assert!(
            AppCryptoBridge::for_draft(&account, &email, &cache)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn mail_opens_with_the_key_of_any_account() {
        let (alice, work, home) = (Person::new("a"), Person::new("w"), Person::new("h"));
        let cache = Cache::open_in_memory().unwrap();
        alice.known_as(ALICE, &cache);
        let raw = mail(&home.encrypt(&pkcs7("", &alice.sign(CONTENT))));

        let mut bridge = AppCryptoBridge::verify_only(cache);
        bridge.smime_identities = vec![work.identity(), home.identity()];
        let open = |b: &AppCryptoBridge| {
            unkai_imap::parse_eml_bytes_with_crypto(&raw, "F:1", "a", "F", Some(b))
        };
        let email = open(&bridge).unwrap();
        assert_eq!(email.subject, "Plan");
        assert!(email.body_text.unwrap().contains("the plan"));
        assert_eq!(email.protection.as_deref(), Some("signed-and-encrypted"));
        assert_eq!(email.signature_status.as_deref(), Some("valid"));
        let (_, pdf) = unkai_imap::extract_decrypted_attachment(&raw, &bridge, 0)
            .unwrap()
            .unwrap();
        assert_eq!(pdf, b"PDF");

        bridge.smime_identities.pop();
        assert!(open(&bridge).is_err());
    }

    #[test]
    fn a_wrong_passphrase_is_not_a_missing_certificate() {
        let mut bridge = AppCryptoBridge::verify_only(Cache::open_in_memory().unwrap());
        let message = |b: &AppCryptoBridge| b.smime_identity().unwrap_err().to_string();
        assert!(message(&bridge).contains("No S/MIME certificate"));
        bridge.smime_locked = true;
        assert!(message(&bridge).contains("Wrong encryption passphrase"));
    }

    #[tokio::test]
    async fn signed_mail_in_an_archive_is_checked_with_the_main_cache() {
        let alice = Person::new("a");
        let setup = Setup::new(u32::MAX);
        alice.known_as(ALICE, &setup.main);
        let mut new = setup.archives.create().unwrap();
        let id = new.finish("Old").unwrap().id;
        let cache = new.cache().clone();
        let raw = mail(&alice.sign(CONTENT));
        let email = unkai_imap::parse_stored_message(&raw, &id, "F", 1).unwrap();
        assert_eq!(email.protection.as_deref(), Some("signed"));
        let message = CompleteMessage {
            email,
            uid: 1,
            is_answered: false,
            raw,
        };
        cache.insert_complete_messages(&[message]).unwrap();

        // The second time it comes from the cache, already opened.
        for _ in 0..2 {
            let ui = setup.ui.as_ref();
            let email =
                crate::mail::fetch_message(ui, id.clone(), "F".into(), 1, &cache, &setup.main)
                    .await
                    .unwrap();
            assert_eq!(email.from, "Alice <alice@example.com>");
            assert!(email.body_text.unwrap().contains("the plan"));
            assert_eq!(email.signature_status.as_deref(), Some("valid"));
            assert_eq!(email.attachments.len(), 1);
        }
        let pdf = crate::mail::download_email_attachment(id, "F".into(), 1, 0, &cache).await;
        assert_eq!(pdf.unwrap(), b"PDF");
    }
}
