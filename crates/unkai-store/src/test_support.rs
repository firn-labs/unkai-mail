//! Helpers for the tests of other crates.  Only built with the feature
//! `test-support`.

use std::any::Any;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, Once};

use keyring::credential::{Credential, CredentialApi, CredentialBuilderApi};

/// By service and user.
type Secrets = HashMap<(String, String), Vec<u8>>;

static SECRETS: LazyLock<Mutex<Secrets>> = LazyLock::new(Mutex::default);

/// Replace the keychain of the OS with one in memory, for the whole test
/// program.  Tests run at the same time, so each needs account IDs of
/// its own.
pub fn use_memory_keychain() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| keyring::set_default_credential_builder(Box::new(Builder)));
}

struct Builder;

impl CredentialBuilderApi for Builder {
    fn build(
        &self,
        _: Option<&str>,
        service: &str,
        user: &str,
    ) -> keyring::Result<Box<Credential>> {
        Ok(Box::new(Slot(service.into(), user.into())))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct Slot(String, String);

impl Slot {
    fn key(&self) -> (String, String) {
        (self.0.clone(), self.1.clone())
    }
}

impl CredentialApi for Slot {
    fn set_secret(&self, secret: &[u8]) -> keyring::Result<()> {
        SECRETS.lock().unwrap().insert(self.key(), secret.to_vec());
        Ok(())
    }

    fn get_secret(&self) -> keyring::Result<Vec<u8>> {
        let secrets = SECRETS.lock().unwrap();
        secrets
            .get(&self.key())
            .cloned()
            .ok_or(keyring::Error::NoEntry)
    }

    fn delete_credential(&self) -> keyring::Result<()> {
        let removed = SECRETS.lock().unwrap().remove(&self.key());
        removed.map(drop).ok_or(keyring::Error::NoEntry)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
