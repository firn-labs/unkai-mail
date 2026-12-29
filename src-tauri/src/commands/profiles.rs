//! Shims for `unkai_commands::profiles`, see [`super`].

use tauri::{AppHandle, Manager, State};
use unkai_commands as cmds;
use unkai_commands::mail::refresh_unread_badge;
use unkai_core::UnkaiError;
use unkai_store::profiles::{ProfileIcon, ProfileMeta, StartupMode};

use crate::registry::{ProfileRegistry, profile_ctx};
use crate::{registry, windows};

// ── Profile windows (#535) ──────────────────────────────────────

/// Focus the profile's primary window, creating one (plus its
/// runtime context) when none exists — the rail switcher's "Open
/// in new window".  The context build (SQLCipher key derivation,
/// boot repairs) is real blocking IO, so it runs on the blocking
/// pool before the window work happens on the runtime.
#[tauri::command]
pub async fn open_profile_window(id: String, app: AppHandle) -> Result<(), UnkaiError> {
    let build_app = app.clone();
    let build_id = id.clone();
    tauri::async_runtime::spawn_blocking(move || {
        windows::ensure_profile_context(&build_app, &build_id)
    })
    .await
    .map_err(|e| UnkaiError::Other(format!("profile open task failed: {e}")))??;
    windows::focus_or_create_profile_window(&app, &id)
}

/// Switch the calling window to another profile in place (#535).
/// Window labels are immutable in Tauri, so the switch is a
/// registry remap: every subsequent command from this window
/// resolves to the new profile.  The frontend follows up by
/// resetting its view state and reloading through the stores.
#[tauri::command]
pub async fn switch_window_profile(
    id: String,
    app: AppHandle,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    if !windows::is_primary_label(window.label()) {
        return Err(UnkaiError::Other(
            "only a profile's main window can switch profiles".into(),
        ));
    }
    let outgoing = reg.profile_for_label(window.label());
    let build_app = app.clone();
    let build_id = id.clone();
    tauri::async_runtime::spawn_blocking(move || {
        windows::ensure_profile_context(&build_app, &build_id)
    })
    .await
    .map_err(|e| UnkaiError::Other(format!("profile switch task failed: {e}")))??;
    reg.map_window(window.label(), &id);
    // Close the outgoing profile's popouts unless another primary
    // window still shows it: their `parent=` label is THIS window,
    // so a later handoff (Reply from a popped-out mail) would
    // deliver the old profile's data — decrypted body, passphrase
    // — into the new profile's shell.
    if outgoing != id {
        let labels = reg.labels_for_profile(&outgoing);
        let still_shown = labels.iter().any(|l| windows::is_primary_label(l));
        if !still_shown {
            for label in labels {
                if let Some(popout) = app.get_webview_window(&label) {
                    let _ = popout.close();
                }
            }
        }
    }
    // The switched-to profile is now the one the user is looking
    // at — bookmark it and persist the last-used order.
    if reg.note_focused(window.label(), &id) {
        windows::persist_last_used(reg.paths().clone(), id);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)] // Tauri command: invoke parameters plus the profile-routing pair
#[tauri::command]
pub fn create_profile(
    name: String,
    icon: ProfileIcon,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<ProfileMeta, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::profiles::create_profile(h.ctx.ui.as_ref(), name, icon, reg.paths())
}

#[tauri::command]
pub async fn delete_profile(
    id: String,
    window: tauri::Window,
    app: AppHandle,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let is_open = |label: &str| app.get_webview_window(label).is_some();
    // The body owns the refusal policy; the shell only knows which
    // profiles are live: the caller's own, and every profile some
    // window is currently mapped to (#535).  Pre-flight the policy
    // so a refusal never costs the context teardown below.
    cmds::profiles::ensure_deletable(
        &id,
        &h.ctx.profile.id,
        &reg.profiles_with_windows(is_open),
        reg.paths(),
    )?;
    // A window-less profile may still hold an open runtime context
    // (background sync keeps running after its last window closes)
    // — shut it down so the cache pool releases its files before
    // the secure wipe.
    registry::shutdown_profile_context(&reg, &id).await;
    // Snapshot the refusal set AFTER the await: a window opened
    // for the target profile during the shutdown must trip the
    // body's re-check, not slip past a stale vector.
    let open = reg.profiles_with_windows(is_open);
    let active = h.ctx.profile.id.clone();
    let paths = reg.paths().clone();
    let ui = h.ctx.ui.clone();
    let delete_id = id.clone();
    // The secure wipe random-overwrites the whole cache.db — real
    // blocking IO that must not pin an async runtime worker.
    let result = tauri::async_runtime::spawn_blocking(move || {
        cmds::profiles::delete_profile(ui.as_ref(), delete_id, &active, &open, &paths)
    })
    .await
    .map_err(|e| UnkaiError::Other(format!("profile delete task failed: {e}")))?;
    if result.is_err() {
        // The profile is still listed but its context is gone —
        // best-effort rebuild so its background sync resumes
        // instead of staying silently dead until a window opens.
        if let Err(e) = windows::ensure_profile_context(&app, &id) {
            tracing::warn!("could not reopen profile '{id}' after a failed delete: {e}");
        }
    }
    // Repaint the tray badge without the deleted profile's
    // contribution (`remove_profile` dropped its unread entry).
    refresh_unread_badge(&h.ctx.cache, h.ctx.ui.as_ref());
    result
}

#[tauri::command]
pub fn get_current_profile(
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<String, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    Ok(cmds::profiles::get_current_profile(&h.ctx.profile))
}

#[tauri::command]
pub fn get_startup_mode(reg: State<'_, ProfileRegistry>) -> Result<StartupMode, UnkaiError> {
    cmds::profiles::get_startup_mode(reg.paths())
}

#[tauri::command]
pub fn list_profiles(reg: State<'_, ProfileRegistry>) -> Result<Vec<ProfileMeta>, UnkaiError> {
    cmds::profiles::list_profiles(reg.paths())
}

#[tauri::command]
pub fn set_startup_mode(
    mode: StartupMode,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::profiles::set_startup_mode(h.ctx.ui.as_ref(), mode, reg.paths())
}

#[tauri::command]
pub fn update_profile(
    id: String,
    name: Option<String>,
    icon: Option<ProfileIcon>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<ProfileMeta, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::profiles::update_profile(h.ctx.ui.as_ref(), id, name, icon, reg.paths())
}
