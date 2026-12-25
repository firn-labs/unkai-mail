//! Persistence for the "Save settings to Nextcloud" feature (#168).
//!
//! Tracks two pieces of state:
//!   - **Sync target** — the id of the connected Nextcloud account
//!     the user designated as the recovery destination, or `None`
//!     if the feature is off.  Only one NC at a time can be the
//!     target — the toggle is mutually exclusive across NC rows.
//!   - **Pending flag** — set to `true` whenever a settings change
//!     happened but the most recent push to NC failed (offline,
//!     401, server down, …).  Cleared when the next push succeeds.
//!     Persisted so a crash mid-write or a quit-before-reconnect
//!     still surfaces the retry on next launch.
//!
//! Both pieces live in one tiny JSON file alongside
//! `app_settings.json` in the active profile's directory
//! (`ProfilePaths::settings_sync`, #531).  We deliberately don't
//! put them inside `AppSettings` itself because the bundle ships
//! `AppSettings` — and the sync target is a *local* choice that
//! shouldn't ride along when the user restores their settings on a
//! new device.  Like `app_settings`, load/save take the file path
//! as an argument — pure functions, caller picks the profile.

use std::path::Path;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use unkai_core::UnkaiError;

use crate::json_file;

/// Local-only sync state.  Not part of the portable settings
/// bundle — see the module docstring for why.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SettingsSyncState {
    /// Connected NC account id chosen as the recovery destination,
    /// or `None` when the user has the feature turned off.
    pub target_nc_id: Option<String>,
    /// `true` when an earlier settings change couldn't be pushed
    /// and is waiting for the next reachable-server window.
    pub pending: bool,
}

/// Load the saved sync state, or `Default::default()` if the file
/// doesn't exist yet.  Missing file is the normal first-run path.
pub fn load_state(path: &Path) -> Result<SettingsSyncState, UnkaiError> {
    Ok(json_file::load(path)?.unwrap_or_default())
}

/// Change the sync state on disk.  The settings page and the sync worker
/// both write it, so nobody may save a copy read earlier: that would undo
/// what the other one did meanwhile.
pub fn update_state(
    path: &Path,
    change: impl FnOnce(&mut SettingsSyncState),
) -> Result<(), UnkaiError> {
    static WRITING: Mutex<()> = Mutex::new(());
    let _writing = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    let before = load_state(path)?;
    let mut state = before.clone();
    change(&mut state);
    if state == before {
        return Ok(());
    }
    json_file::save(path, &state)
}
