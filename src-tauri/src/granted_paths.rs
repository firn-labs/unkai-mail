//! The files the webview may have read.
//!
//! Several flows show the user a file first and read it in a later
//! command (imports, opened `.eml` and `.ics` files), so its path goes
//! to the webview and comes back. On the way it could be exchanged for
//! any other file. Only paths that came out of a file dialog or from the
//! system are accepted, and only the Rust side puts them here.
//!
//! The list is for the whole process and lasts until it ends: a window
//! for an opened mail reads its file again whenever it reloads.

use std::collections::HashSet;
use std::path::Path;
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use unkai_core::UnkaiError;

static GRANTED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

fn granted() -> MutexGuard<'static, HashSet<String>> {
    GRANTED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Remember a file the user chose. Returns the path in the form the
/// webview gets it.
pub fn grant(path: &Path) -> String {
    let path = path.display().to_string();
    granted().insert(path.clone());
    path
}

/// Pass `path` on if the user chose that file.
pub fn check(path: String) -> Result<String, UnkaiError> {
    if granted().contains(&path) {
        Ok(path)
    } else {
        tracing::warn!("refused to read a file that wasn't chosen in a dialog");
        Err(UnkaiError::Other(
            "This file wasn't chosen in a file dialog.".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_chosen_files_are_read() {
        let path = grant(Path::new("/chosen/contacts.vcf"));
        assert!(check(path).is_ok());
        assert!(check("/chosen/other.vcf".into()).is_err());
        assert!(check("/chosen/../chosen/contacts.vcf".into()).is_err());
    }
}
