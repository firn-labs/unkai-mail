//! What a window gives to a new one, like a mail that moves to a window
//! of its own.  It stays in memory: the storage of the webview is too
//! small for attachments and writes to the disk unencrypted.

use std::collections::HashMap;
use std::sync::Mutex;

/// JSON for windows that haven't asked for it yet, by label.
#[derive(Default)]
pub struct Handoffs(Mutex<HashMap<String, String>>);

impl Handoffs {
    pub fn put(&self, label: String, payload: String) {
        self.0
            .lock()
            .expect("handoffs lock poisoned")
            .insert(label, payload);
    }

    /// Also for a window that closed without asking.
    pub fn take(&self, label: &str) -> Option<String> {
        self.0.lock().expect("handoffs lock poisoned").remove(label)
    }
}
