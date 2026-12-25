//! One entry in the OS keychain.
//!
//! The Windows Credential Manager takes 1280 characters per entry, but
//! an RSA key or a PKCS#12 file is several times that long.  A value the
//! keychain refuses as too long is therefore split over several entries,
//! and the main entry says where they are.

use tracing::{debug, info, warn};
use unkai_core::UnkaiError;

/// In UTF-16 units, which is what Windows counts.
const PART_LEN: usize = 1200;

/// Starts the main entry of a split value: `unkai-parts:<set>:<count>`.
const PARTS_MARKER: &str = "unkai-parts:";

/// A place for one secret.
pub(crate) trait SecretSlot {
    /// `Ok(None)` if there is no entry.
    fn read(&self) -> Result<Option<String>, UnkaiError>;
    fn write(&self, value: &str) -> Result<(), UnkaiError>;
    /// Fine if there is no entry.
    fn delete(&self) -> Result<(), UnkaiError>;
}

/// The part of the OS keychain we use, so tests can do without it.
pub(crate) trait Keychain {
    fn get(&self, service: &str, user: &str) -> keyring::Result<Option<String>>;
    fn set(&self, service: &str, user: &str, value: &str) -> keyring::Result<()>;
    fn remove(&self, service: &str, user: &str) -> keyring::Result<()>;
}

pub(crate) struct OsKeychain;

impl Keychain for OsKeychain {
    fn get(&self, service: &str, user: &str) -> keyring::Result<Option<String>> {
        match keyring::Entry::new(service, user)?.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn set(&self, service: &str, user: &str, value: &str) -> keyring::Result<()> {
        keyring::Entry::new(service, user)?.set_password(value)
    }

    fn remove(&self, service: &str, user: &str) -> keyring::Result<()> {
        match keyring::Entry::new(service, user)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e),
        }
    }
}

pub(crate) struct Secret<K = OsKeychain> {
    keychain: K,
    service: &'static str,
    user: String,
    /// For log and error messages, e.g. "PGP passphrase".
    what: &'static str,
}

impl Secret {
    pub(crate) fn new(service: &'static str, user: impl Into<String>, what: &'static str) -> Self {
        Self {
            keychain: OsKeychain,
            service,
            user: user.into(),
            what,
        }
    }
}

impl<K: Keychain> Secret<K> {
    /// Like [`SecretSlot::read`], but a missing entry is an error, so
    /// the UI can ask the user for it.
    pub(crate) fn require(&self) -> Result<String, UnkaiError> {
        self.read()?
            .ok_or_else(|| UnkaiError::Auth(format!("no {} found for '{}'", self.what, self.user)))
    }

    fn failed(&self, action: &str, e: impl std::fmt::Display) -> UnkaiError {
        UnkaiError::Storage(format!("failed to {action} the {}: {e}", self.what))
    }

    fn main_entry(&self) -> Result<Option<String>, UnkaiError> {
        self.keychain
            .get(self.service, &self.user)
            .map_err(|e| self.failed("read", e))
    }

    fn part(&self, set: &str, number: usize) -> String {
        format!("{}#{set}#{number}", self.user)
    }

    /// Best effort: without the main entry the parts are useless.
    fn remove_parts(&self, main: Option<&str>) {
        let Some((set, count)) = main.and_then(parts_of) else {
            return;
        };
        for number in 0..count {
            if let Err(e) = self.keychain.remove(self.service, &self.part(set, number)) {
                warn!("a part of the old {} is left over: {e}", self.what);
            }
        }
    }
}

impl<K: Keychain> SecretSlot for Secret<K> {
    fn read(&self) -> Result<Option<String>, UnkaiError> {
        let Some(main) = self.main_entry()? else {
            return Ok(None);
        };
        let Some((set, count)) = parts_of(&main) else {
            return Ok(Some(main));
        };
        let mut value = String::new();
        for number in 0..count {
            let part = self
                .keychain
                .get(self.service, &self.part(set, number))
                .map_err(|e| self.failed("read", e))?
                .ok_or_else(|| self.failed("read", "a part of it is missing"))?;
            value.push_str(&part);
        }
        Ok(Some(value))
    }

    fn write(&self, value: &str) -> Result<(), UnkaiError> {
        let old = self.main_entry()?;
        match self.keychain.set(self.service, &self.user, value) {
            Err(keyring::Error::TooLong(..)) => {
                // New names for the parts, so the old value stays intact
                // until the main entry points to the new ones.
                let set = uuid::Uuid::new_v4().simple().to_string();
                let parts = split(value);
                let main = format!("{PARTS_MARKER}{set}:{}", parts.len());
                let written = parts
                    .iter()
                    .enumerate()
                    .try_for_each(|(number, part)| {
                        self.keychain
                            .set(self.service, &self.part(&set, number), part)
                    })
                    .and_then(|()| self.keychain.set(self.service, &self.user, &main));
                if let Err(e) = written {
                    self.remove_parts(Some(&main));
                    return Err(self.failed("store", e));
                }
            }
            result => result.map_err(|e| self.failed("store", e))?,
        }
        self.remove_parts(old.as_deref());
        info!(
            "Stored the {} for '{}' in the OS keychain",
            self.what, self.user
        );
        Ok(())
    }

    fn delete(&self) -> Result<(), UnkaiError> {
        let old = self.main_entry()?;
        self.keychain
            .remove(self.service, &self.user)
            .map_err(|e| self.failed("delete", e))?;
        self.remove_parts(old.as_deref());
        debug!(
            "No {} for '{}' in the OS keychain anymore",
            self.what, self.user
        );
        Ok(())
    }
}

/// The set and number of parts, if the main entry points to some.
fn parts_of(main: &str) -> Option<(&str, usize)> {
    let (set, count) = main.strip_prefix(PARTS_MARKER)?.split_once(':')?;
    Some((set, count.parse().ok()?))
}

fn split(value: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut len = 0;
    for c in value.chars() {
        if len + c.len_utf16() > PART_LEN {
            parts.push(String::new());
            len = 0;
        }
        len += c.len_utf16();
        parts.last_mut().expect("never empty").push(c);
    }
    parts
}

/// Move a secret to another entry.  Write, read back, then delete, so
/// there is always at least one copy.
pub(crate) fn migrate_slot(
    legacy: &impl SecretSlot,
    new: &impl SecretSlot,
) -> Result<(), UnkaiError> {
    let Some(value) = legacy.read()? else {
        return Ok(()); // fresh install, or already migrated
    };
    match new.read()? {
        None => {
            new.write(&value)?;
            if new.read()?.as_deref() != Some(value.as_str()) {
                return Err(UnkaiError::Storage(
                    "keychain migration verification failed — keeping the legacy entry".into(),
                ));
            }
        }
        // The last run crashed before it deleted the old entry.
        Some(existing) if existing == value => {}
        // Should be impossible.  Either could be the only key to the
        // database, so keep both.
        Some(_) => {
            warn!("legacy and per-profile keychain entries differ, using the per-profile one");
            return Ok(());
        }
    }
    if let Err(e) = legacy.delete() {
        // Both copies match; the next start tries again.
        warn!("could not delete a legacy keychain entry: {e}");
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    /// In-memory slot; `fail_writes` simulates a keychain that
    /// accepts nothing.
    pub(crate) struct MemSlot {
        pub(crate) value: RefCell<Option<String>>,
        fail_writes: bool,
    }

    impl MemSlot {
        pub(crate) fn holding(v: Option<&str>) -> Self {
            Self {
                value: RefCell::new(v.map(String::from)),
                fail_writes: false,
            }
        }
    }

    impl SecretSlot for MemSlot {
        fn read(&self) -> Result<Option<String>, UnkaiError> {
            Ok(self.value.borrow().clone())
        }
        fn write(&self, value: &str) -> Result<(), UnkaiError> {
            if self.fail_writes {
                return Err(UnkaiError::Storage("simulated write failure".into()));
            }
            *self.value.borrow_mut() = Some(value.to_string());
            Ok(())
        }
        fn delete(&self) -> Result<(), UnkaiError> {
            *self.value.borrow_mut() = None;
            Ok(())
        }
    }

    /// Refuses long values like Windows does.
    #[derive(Default)]
    struct SmallKeychain {
        entries: RefCell<HashMap<String, String>>,
        /// Fails once this many entries exist.
        full_at: Option<usize>,
    }

    impl Keychain for &SmallKeychain {
        fn get(&self, _: &str, user: &str) -> keyring::Result<Option<String>> {
            Ok(self.entries.borrow().get(user).cloned())
        }
        fn set(&self, _: &str, user: &str, value: &str) -> keyring::Result<()> {
            if value.encode_utf16().count() > 1280 {
                return Err(keyring::Error::TooLong("password".into(), 2560));
            }
            let mut entries = self.entries.borrow_mut();
            if self.full_at.is_some_and(|max| entries.len() >= max) {
                return Err(keyring::Error::Invalid("keychain".into(), "full".into()));
            }
            entries.insert(user.into(), value.into());
            Ok(())
        }
        fn remove(&self, _: &str, user: &str) -> keyring::Result<()> {
            self.entries.borrow_mut().remove(user);
            Ok(())
        }
    }

    fn secret(keychain: &SmallKeychain) -> Secret<&SmallKeychain> {
        Secret {
            keychain,
            service: "test",
            user: "acc".into(),
            what: "PGP private key",
        }
    }

    #[test]
    fn long_values_are_split_and_joined() {
        let keychain = SmallKeychain::default();
        let secret = secret(&keychain);
        for value in ["x".repeat(6000), "ü🔑".repeat(2000), "short".into()] {
            secret.write(&value).unwrap();
            assert_eq!(secret.require().unwrap(), value);
        }
        // The parts of the replaced values are gone.
        assert_eq!(keychain.entries.borrow().len(), 1);

        secret.write(&"x".repeat(6000)).unwrap();
        secret.delete().unwrap();
        assert!(keychain.entries.borrow().is_empty());
        secret.delete().expect("deleting twice is fine");
    }

    /// `cargo test -p unkai-store -- --ignored os_keychain`
    #[test]
    #[ignore = "writes to the keychain of the logged-in user"]
    fn the_os_keychain_takes_a_long_value() {
        let user = uuid::Uuid::new_v4().to_string();
        let secret = Secret::new("unkai-mail-test", user, "test value");
        let value = "ü🔑x".repeat(2000);
        let written = secret.write(&value);
        let read = secret.read();
        secret.delete().unwrap();
        written.unwrap();
        assert_eq!(read.unwrap(), Some(value));
        assert_eq!(secret.read().unwrap(), None);
    }

    #[test]
    fn a_failed_write_keeps_the_old_value() {
        let mut keychain = SmallKeychain::default();
        let old = "a".repeat(3000);
        secret(&keychain).write(&old).unwrap();
        keychain.full_at = Some(keychain.entries.borrow().len() + 1);

        secret(&keychain).write(&"b".repeat(6000)).unwrap_err();
        assert_eq!(secret(&keychain).require().unwrap(), old);
        assert_eq!(keychain.entries.borrow().len(), 4);
    }

    #[test]
    fn a_missing_entry_asks_the_user() {
        let keychain = SmallKeychain::default();
        assert_eq!(secret(&keychain).read().unwrap(), None);
        assert!(matches!(
            secret(&keychain).require(),
            Err(UnkaiError::Auth(_))
        ));
    }

    #[test]
    fn migrates_legacy_entry_and_deletes_it_after_verify() {
        let legacy = MemSlot::holding(Some("envelope-json"));
        let new = MemSlot::holding(None);
        migrate_slot(&legacy, &new).expect("migrate");
        assert_eq!(new.value.borrow().as_deref(), Some("envelope-json"));
        assert_eq!(*legacy.value.borrow(), None);
    }

    #[test]
    fn no_ops_without_a_legacy_entry() {
        let legacy = MemSlot::holding(None);
        let new = MemSlot::holding(None);
        migrate_slot(&legacy, &new).expect("migrate");
        assert_eq!(*new.value.borrow(), None);
    }

    #[test]
    fn failed_write_keeps_the_legacy_entry() {
        let legacy = MemSlot::holding(Some("envelope-json"));
        let new = MemSlot {
            value: RefCell::new(None),
            fail_writes: true,
        };
        migrate_slot(&legacy, &new).expect_err("write failure must surface");
        // The one property that may never break: the legacy copy
        // survives every failure mode.
        assert_eq!(legacy.value.borrow().as_deref(), Some("envelope-json"));
    }

    #[test]
    fn crash_leftover_with_matching_copies_finishes_the_delete() {
        let legacy = MemSlot::holding(Some("envelope-json"));
        let new = MemSlot::holding(Some("envelope-json"));
        migrate_slot(&legacy, &new).expect("migrate");
        assert_eq!(*legacy.value.borrow(), None);
        assert_eq!(new.value.borrow().as_deref(), Some("envelope-json"));
    }

    #[test]
    fn diverged_copies_are_both_kept() {
        let legacy = MemSlot::holding(Some("old"));
        let new = MemSlot::holding(Some("different"));
        migrate_slot(&legacy, &new).expect("migrate");
        assert_eq!(legacy.value.borrow().as_deref(), Some("old"));
        assert_eq!(new.value.borrow().as_deref(), Some("different"));
    }
}
