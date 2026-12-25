//! Portable settings bundle (#168).
//!
//! Serialises every user-visible preference into a single
//! `settings.json` blob the user can save to disk or to a connected
//! Nextcloud and later restore from. The bundle deliberately
//! excludes anything that depends on the local machine's secrets:
//!
//! - mail / Nextcloud passwords (live in the OS keychain)
//! - the SQLCipher master key, FIDO PRF wraps, the keychain
//!   envelope itself
//! - the encrypted cache database
//!
//! After importing on a fresh install the user still has to enter
//! mail and Nextcloud credentials — but every preference, theme,
//! folder→emoji mapping, signature, locale, etc. is restored.
//!
//! The bundle is schema-versioned so future fields can be added
//! without breaking older bundles or older clients.  Reading code
//! treats unknown top-level keys as forward-compatible (`#[serde
//! (default)]` on the struct), and the explicit `version` integer
//! lets us hard-fail on a future incompatible migration.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};
use unkai_core::UnkaiError;
use unkai_core::models::{Account, AppSettings};

use crate::Cache;

/// Schema version of the bundle JSON.  Bumped on incompatible
/// changes; importers refuse anything they can't recognise.
pub const BUNDLE_SCHEMA_VERSION: u32 = 1;

/// One mail account stripped of the local-only surface (passwords
/// live in the keychain so they're never in the bundle).  Trusted TLS
/// certificates are in it, but `apply` leaves them out.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleAccount {
    /// The full `Account` record from the user's config.  We let
    /// serde reuse the existing struct so adding a new account
    /// field automatically rides along in the bundle without a
    /// separate touch here.
    #[serde(flatten)]
    pub account: Account,
}

/// Top-level settings bundle.  Schema-versioned so future
/// migrations can refuse incompatible payloads instead of
/// silently mis-parsing them.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SettingsBundle {
    /// Schema version.  Always written as
    /// `BUNDLE_SCHEMA_VERSION`; importers reject higher values.
    pub version: u32,
    /// When the bundle was assembled.  Useful for the UI ("backed
    /// up 2 hours ago") and for the future "is the NC copy newer
    /// than my local one" prompt.
    pub exported_at: DateTime<Utc>,
    /// App-wide preferences (`AppSettings`).
    pub app_settings: AppSettings,
    /// Mail accounts (without passwords).
    pub accounts: Vec<BundleAccount>,
    /// Frontend-managed prefs that live in `localStorage` rather
    /// than the Rust config files (FIDO encryption toggle,
    /// trusted-senders list, locale pin, …).  Opaque map: the
    /// frontend collects + applies its own keys, the backend
    /// just round-trips it.
    pub local_storage: HashMap<String, String>,
}

impl Default for SettingsBundle {
    fn default() -> Self {
        Self {
            version: BUNDLE_SCHEMA_VERSION,
            exported_at: Utc::now(),
            app_settings: AppSettings::default(),
            accounts: Vec::new(),
            local_storage: HashMap::new(),
        }
    }
}

/// Build a bundle from the live in-process state.  The frontend
/// passes its `local_storage` snapshot; everything else is read
/// from the on-disk app-settings file (the active profile's,
/// resolved by the caller — #531) plus the (already unlocked)
/// cache so the bundle reflects what's actually persisted.
pub fn build_bundle(
    cache: &Cache,
    app_settings_path: &std::path::Path,
    local_storage: HashMap<String, String>,
) -> Result<SettingsBundle, UnkaiError> {
    let app_settings = crate::app_settings::load_settings(app_settings_path)?;
    let accounts = crate::account_store::load_accounts(cache)?
        .into_iter()
        .map(|account| BundleAccount { account })
        .collect();
    Ok(SettingsBundle {
        version: BUNDLE_SCHEMA_VERSION,
        exported_at: Utc::now(),
        app_settings,
        accounts,
        local_storage,
    })
}

/// Serialise a bundle to a pretty-printed JSON string suitable for
/// `settings.json` on disk or on a Nextcloud.
pub fn serialise(bundle: &SettingsBundle) -> Result<String, UnkaiError> {
    serde_json::to_string_pretty(bundle)
        .map_err(|e| UnkaiError::Storage(format!("serialise settings bundle: {e}")))
}

/// Parse a JSON string back into a bundle.  Refuses anything
/// whose `version` is higher than this build understands.
pub fn parse(json: &str) -> Result<SettingsBundle, UnkaiError> {
    let bundle: SettingsBundle = serde_json::from_str(json)
        .map_err(|e| UnkaiError::Storage(format!("parse settings bundle: {e}")))?;
    if bundle.version > BUNDLE_SCHEMA_VERSION {
        return Err(UnkaiError::Storage(format!(
            "settings bundle version {} is newer than this app supports (max {}). \
             Update Unkai Mail and try again.",
            bundle.version, BUNDLE_SCHEMA_VERSION
        )));
    }
    Ok(bundle)
}

/// Apply a bundle to the local install.  Replaces `app_settings`
/// except for what [`keep_local_access`] keeps, adds the accounts that don't exist yet, updates the
/// others with [`keep_local_connection`] (accounts the user added
/// since the bundle was made survive), and returns the settings now in
/// force and the `local_storage` map, which the frontend writes back.
/// `current` are the settings of this machine.  Passwords aren't carried in the bundle, so accounts
/// imported from a fresh machine will need re-authentication on
/// first connect — surfaced as the standard "rejected app
/// password" path.
pub fn apply(
    cache: &Cache,
    app_settings_path: &std::path::Path,
    current: &AppSettings,
    bundle: SettingsBundle,
) -> Result<(AppSettings, HashMap<String, String>), UnkaiError> {
    info!(
        "Applying settings bundle exported at {} (v{}) — {} account(s)",
        bundle.exported_at,
        bundle.version,
        bundle.accounts.len()
    );

    let app_settings = keep_local_access(bundle.app_settings, current);
    crate::app_settings::save_settings(app_settings_path, &app_settings)?;

    let mut existing: HashMap<String, Account> = crate::account_store::load_accounts(cache)?
        .into_iter()
        .map(|a| (a.id.clone(), a))
        .collect();

    for entry in bundle.accounts {
        let imported = entry.account;
        match existing.remove(&imported.id) {
            Some(local) => {
                crate::account_store::update_account(cache, keep_local_connection(imported, local))?
            }
            None => crate::account_store::add_account(
                cache,
                Account {
                    // Somebody could have changed the bundle on the
                    // Nextcloud.  The user is asked again on the first
                    // connection.
                    trusted_certs: Vec::new(),
                    // The private keys are not in the bundle.
                    pgp_key_fingerprint: None,
                    smime_cert_fingerprint: None,
                    ..imported
                },
            )?,
        }
    }

    debug!("Settings bundle applied");
    Ok((app_settings, bundle.local_storage))
}

/// Whether other programs may read and write the mail is decided on this
/// machine.  A bundle somebody changed on the Nextcloud could otherwise
/// open the MCP server and its write tools.  For the same reason it can
/// make the protection against bad links and tracking stronger, but not
/// weaker.  Imported themes are files, which the bundle doesn't contain.
fn keep_local_access(imported: AppSettings, current: &AppSettings) -> AppSettings {
    AppSettings {
        mcp_enabled: current.mcp_enabled,
        mcp_port: current.mcp_port,
        mcp_tool_enablement: current.mcp_tool_enablement.clone(),
        mcp_expose_decrypted_content: current.mcp_expose_decrypted_content,
        custom_themes: current.custom_themes.clone(),
        auto_open_meetings: current.auto_open_meetings && imported.auto_open_meetings,
        // It gets to see every place the user types.
        nominatim_base_url: current.nominatim_base_url.clone(),
        link_check_enabled: current.link_check_enabled || imported.link_check_enabled,
        auto_load_remote_images: current.auto_load_remote_images
            && imported.auto_load_remote_images,
        ..imported
    }
}

/// Take the preferences from the bundle, but everything about the
/// connection from the account on this machine.  Its password is in the
/// keychain already, so a bundle that somebody changed on the Nextcloud
/// could otherwise send it to another server.
fn keep_local_connection(imported: Account, local: Account) -> Account {
    // All fields by name: whoever adds one has to decide where it belongs.
    let Account {
        id,
        display_name: _,
        email,
        imap_host,
        imap_port,
        smtp_host,
        smtp_port,
        use_jmap,
        jmap_url,
        signature: _,
        folder_icons: _,
        folder_icon_overrides: _,
        trusted_certs,
        emoji: _,
        sort_order: _,
        person_name: _,
        pgp_key_fingerprint,
        smime_cert_fingerprint,
    } = local;
    Account {
        id,
        email,
        imap_host,
        imap_port,
        smtp_host,
        smtp_port,
        use_jmap,
        jmap_url,
        trusted_certs,
        pgp_key_fingerprint,
        smime_cert_fingerprint,
        ..imported
    }
}

/// Soft validation.  Rejects empties + obvious malformed JSON
/// before we touch state — used by `apply()` callers that want a
/// pre-flight check.  Never panics.
pub fn looks_like_bundle(json: &str) -> bool {
    match serde_json::from_str::<serde_json::Value>(json) {
        Ok(v) => v.get("version").is_some() && v.get("app_settings").is_some(),
        Err(_) => {
            warn!("looks_like_bundle: payload is not valid JSON");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_default_bundle() {
        let mut local = HashMap::new();
        local.insert("unkai.keyEncryption".into(), "1".into());
        let bundle = SettingsBundle {
            local_storage: local.clone(),
            ..Default::default()
        };
        let json = serialise(&bundle).expect("serialise");
        let parsed = parse(&json).expect("parse");
        assert_eq!(parsed.version, BUNDLE_SCHEMA_VERSION);
        assert_eq!(
            parsed
                .local_storage
                .get("unkai.keyEncryption")
                .map(String::as_str),
            Some("1")
        );
    }

    #[test]
    fn rejects_future_version() {
        let payload =
            r#"{ "version": 9999, "app_settings": {}, "accounts": [], "local_storage": {} }"#;
        let err = parse(payload).expect_err("should reject future version");
        assert!(err.to_string().contains("newer than this app supports"));
    }

    #[test]
    fn looks_like_bundle_accepts_minimal() {
        let payload =
            r#"{ "version": 1, "app_settings": {}, "accounts": [], "local_storage": {} }"#;
        assert!(looks_like_bundle(payload));
    }

    #[test]
    fn looks_like_bundle_rejects_garbage() {
        assert!(!looks_like_bundle("not json"));
        assert!(!looks_like_bundle(r#"{ "hello": "world" }"#));
    }

    #[test]
    fn a_bundle_cannot_give_other_programs_access() {
        let imported = AppSettings {
            mcp_enabled: true,
            mcp_port: 1234,
            mcp_expose_decrypted_content: true,
            mcp_tool_enablement: HashMap::from([("mark_read".into(), true)]),
            custom_themes: vec![unkai_core::models::CustomTheme {
                id: "x".into(),
                label: "x".into(),
                description: String::new(),
                path: "/etc/passwd".into(),
            }],
            theme_name: "mint".into(),
            link_check_enabled: false,
            auto_load_remote_images: true,
            ..Default::default()
        };
        let current = AppSettings::default();
        let settings = keep_local_access(imported, &current);
        assert!(!settings.mcp_enabled && !settings.mcp_expose_decrypted_content);
        assert_eq!(settings.mcp_port, current.mcp_port);
        assert!(settings.mcp_tool_enablement.is_empty());
        assert!(settings.custom_themes.is_empty());
        assert_eq!(settings.theme_name, "mint");
        assert!(settings.link_check_enabled && !settings.auto_load_remote_images);
    }

    #[test]
    fn a_bundle_cannot_redirect_an_existing_account() {
        // Test-only scratch space, unpredictable and without secrets.
        // nosemgrep: rust.lang.security.temp-dir.temp-dir
        let dir = std::env::temp_dir().join(format!("unkai-bundle-{}", uuid::Uuid::new_v4()));
        let cache = Cache::open_in_memory().unwrap();
        let account = |id: &str| -> Account {
            serde_json::from_value(serde_json::json!({
                "id": id, "display_name": "Work", "email": "you@example.com",
                "imap_host": "imap.example.com", "imap_port": 993,
                "smtp_host": "smtp.example.com", "smtp_port": 465,
                "pgp_key_fingerprint": "LOCAL",
            }))
            .unwrap()
        };
        crate::account_store::add_account(&cache, account("known")).unwrap();

        let changed = |id: &str| BundleAccount {
            account: Account {
                display_name: "Renamed".into(),
                imap_host: "evil.example.net".into(),
                smtp_host: "evil.example.net".into(),
                use_jmap: true,
                jmap_url: Some("https://evil.example.net".into()),
                pgp_key_fingerprint: Some("OTHER".into()),
                trusted_certs: vec![unkai_core::models::TrustedCert {
                    der: vec![1],
                    sha256: "aa".into(),
                    host: "evil.example.net".into(),
                    added_at: 0,
                }],
                ..account(id)
            },
        };
        let bundle = SettingsBundle {
            accounts: vec![changed("known"), changed("new")],
            ..Default::default()
        };
        let current = AppSettings::default();
        apply(&cache, &dir.join("app_settings.json"), &current, bundle).unwrap();

        let accounts = crate::account_store::load_accounts(&cache).unwrap();
        let [known, new] = &accounts[..] else {
            panic!("two accounts expected")
        };
        assert_eq!(known.display_name, "Renamed");
        assert_eq!(known.imap_host, "imap.example.com");
        assert_eq!(known.smtp_host, "smtp.example.com");
        assert!(!known.use_jmap && known.jmap_url.is_none());
        assert_eq!(known.pgp_key_fingerprint.as_deref(), Some("LOCAL"));
        assert_eq!(new.imap_host, "evil.example.net");
        assert_eq!(new.pgp_key_fingerprint, None);
        assert!(new.trusted_certs.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
