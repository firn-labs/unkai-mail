//! Persistent app-wide preferences backed by a JSON file.
//!
//! Unlike `account_store`, which holds a list, this holds a single
//! `AppSettings` object. The file lives inside the active profile's
//! directory (`ProfilePaths::app_settings`, #531) — which is why
//! both functions take the file path as an argument instead of
//! computing one: the loader is a pure path-in/data-out function,
//! trivially testable against a temp dir, and the *choice* of
//! profile stays with the caller.
//!
//! The `#[serde(default)]` on `AppSettings` means missing fields fall
//! back to `Default::default()` — adding a new setting in a future
//! version doesn't invalidate anyone's saved file.

use std::path::Path;

use unkai_core::UnkaiError;
use unkai_core::models::AppSettings;

use crate::json_file;

/// Load the saved preferences, or `AppSettings::default()` on first run.
///
/// A missing file is the normal first-launch case — we return defaults
/// without writing anything. Callers that want the file to exist after
/// first launch can call `save_settings(path, &load_settings(path)?)`
/// themselves; we don't write implicitly here so tests don't
/// accidentally touch a real config dir.
pub fn load_settings(path: &Path) -> Result<AppSettings, UnkaiError> {
    let mut settings: AppSettings = json_file::load(path)?.unwrap_or_default();
    settings.adopt_new_look();
    Ok(settings)
}

/// Like [`load_settings`], for opening a profile.  A file that can't be
/// read is renamed, so that the next save doesn't replace it with
/// defaults for good.
pub fn load_or_set_aside(path: &Path) -> AppSettings {
    load_settings(path).unwrap_or_else(|e| {
        let aside = crate::set_aside::name_for(path);
        tracing::error!("the settings can't be read, starting with defaults: {e}");
        if let Err(e) = std::fs::rename(path, &aside) {
            tracing::error!("the unreadable settings can't be kept: {e}");
        }
        AppSettings::default()
    })
}

/// Write the current preferences to disk, creating the parent dir
/// if needed.
pub fn save_settings(path: &Path, settings: &AppSettings) -> Result<(), UnkaiError> {
    json_file::save(path, settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_old_default_moves_to_the_new_look() {
        let read = |json: &str| {
            let mut settings: AppSettings = serde_json::from_str(json).expect("deserialize");
            settings.adopt_new_look();
            (settings.theme_name, settings.logo_style)
        };
        let is = |theme: &str, logo: &str| (theme.to_string(), logo.to_string());
        assert_eq!(
            read(r#"{"theme_name":"cerberus","logo_style":"storm"}"#),
            is("unkai", "storm")
        );
        assert_eq!(
            read(r#"{"theme_name":"pine","logo_style":"mint"}"#),
            is("pine", "mint")
        );
        // Picked again after the move
        assert_eq!(
            read(r#"{"theme_name":"cerberus","logo_style":"storm","look_version":1}"#),
            is("cerberus", "storm")
        );
    }

    #[test]
    fn missing_file_yields_defaults() {
        // Test-only scratch path; uuid-suffixed and never created,
        // the test only needs a path that does not exist.
        // nosemgrep: rust.lang.security.temp-dir.temp-dir
        let path = std::env::temp_dir()
            .join("unkai-app-settings-test")
            .join(format!("{}.json", uuid::Uuid::new_v4()));
        let settings = load_settings(&path).expect("load from missing file");
        assert_eq!(settings.background_sync_interval_secs, 60);
    }

    #[test]
    fn unreadable_settings_are_kept() {
        // Test-only scratch space, unpredictable and without secrets.
        // nosemgrep: rust.lang.security.temp-dir.temp-dir
        let dir = std::env::temp_dir().join(format!("unkai-settings-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("app_settings.json");
        std::fs::write(&path, "{ \"theme_name\": ").unwrap();
        assert!(load_or_set_aside(&path).minimize_to_tray);
        assert!(!path.exists());
        assert_eq!(crate::set_aside::copies(&path).len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn default_settings_roundtrip() {
        let s = AppSettings::default();
        let json = serde_json::to_string(&s).expect("serialize");
        let parsed: AppSettings = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(parsed.background_sync_interval_secs, 60);
        assert!(parsed.minimize_to_tray);
    }

    #[test]
    fn the_day_is_at_the_bottom_unless_the_user_moved_it() {
        use unkai_core::models::DayHorizonPosition::{Bottom, Right};
        let read = |json: &str| {
            let settings: AppSettings = serde_json::from_str(json).expect("deserialize");
            settings.day_horizon_position
        };
        // A file from before the setting
        assert_eq!(read(r#"{"day_horizon_enabled":true}"#), Bottom);
        assert_eq!(read(r#"{"day_horizon_position":"right"}"#), Right);
        // One from a version that knows more places
        assert_eq!(read(r#"{"day_horizon_position":"left"}"#), Bottom);

        for (position, saved) in [(Bottom, "bottom"), (Right, "right")] {
            let settings = AppSettings {
                day_horizon_position: position,
                ..AppSettings::default()
            };
            let json = serde_json::to_value(&settings).expect("serialize");
            assert_eq!(json["day_horizon_position"], saved);
            let again: AppSettings = serde_json::from_value(json).expect("deserialize");
            assert_eq!(again.day_horizon_position, position);
        }
    }

    #[test]
    fn missing_fields_fall_back_to_default() {
        // A forward-compat check: an older settings file that
        // predates a new field should still parse.
        let partial = r#"{ "minimize_to_tray": false }"#;
        let parsed: AppSettings = serde_json::from_str(partial).expect("deserialize");
        assert!(!parsed.minimize_to_tray);
        // The unspecified fields come from Default.
        assert!(parsed.background_sync_enabled);
        assert_eq!(parsed.background_sync_interval_secs, 60);
    }
}
