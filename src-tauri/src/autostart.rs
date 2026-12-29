//! "Launch on login": the setting and the entry of the operating system.

use tauri::{AppHandle, State};
use tauri_plugin_autostart::ManagerExt as _;
use unkai_core::UnkaiError;

use crate::flatpak;
use crate::registry::{ProfileRegistry, profile_ctx};

/// "Launch on login" toggle (#131 follow-up, #577).
///
/// The autostart plugin registers *whichever executable is currently
/// running* — `current_exe()` at plugin init — as the OS login item.
/// Flipping the switch from a `cargo tauri dev` session therefore
/// used to point the HKCU `Run` value / XDG entry / LaunchAgent at
/// `target/debug/unkai-app.exe`, a console-subsystem binary that
/// greets the user with a terminal full of debug logs at every login
/// (#577).  Debug builds now never touch the OS entry: the switch only
/// records the preference, and [`reconcile_autostart_entry`] removes
/// any entry a debug build finds on boot.  Release builds register
/// for real, exactly as before.
///
/// A Flatpak goes through the Background portal instead (#604): the
/// plugin would write its entry inside the sandbox, where no session
/// ever looks.  Async because the portal may wait for the user.
#[tauri::command]
pub async fn set_autostart(app: AppHandle, enabled: bool) -> Result<(), UnkaiError> {
    if cfg!(debug_assertions) {
        tracing::info!(
            "autostart: debug build — recording enabled={enabled} without              touching the OS login item (#577)"
        );
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    if flatpak::is_flatpak() {
        let granted = flatpak::set_autostart(enabled).await?;
        if enabled && !granted {
            return Err(UnkaiError::Other(
                "the desktop did not allow Unkai Mail to start at login".into(),
            ));
        }
        return Ok(());
    }
    let launcher = app.autolaunch();
    let result = if enabled {
        launcher.enable()
    } else {
        launcher.disable()
    };
    result.map_err(|e| UnkaiError::Other(format!("autostart toggle failed: {e}")))
}

/// Whether the OS currently has a login item for Unkai.  In debug
/// builds there never is one (see [`set_autostart`]), so the answer is
/// simply the stored preference — that keeps the settings page's
/// mount-time reconcile from unchecking the box under a developer.
/// Same in a Flatpak (#604): the portal has no "is it on?" query.
#[tauri::command]
pub async fn is_autostart_enabled(
    app: AppHandle,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<bool, UnkaiError> {
    if cfg!(debug_assertions) || flatpak::is_flatpak() {
        let h = profile_ctx(&window, &reg)?;
        return Ok(h.ctx.settings.read().await.autostart_enabled);
    }
    app.autolaunch()
        .is_enabled()
        .map_err(|e| UnkaiError::Other(format!("autostart query failed: {e}")))
}

/// Boot-time self-heal for the OS login item (#577).
///
/// * Release builds re-register the entry whenever the preference is
///   on.  The plugin writes the *current* executable path, so this
///   repairs an entry left behind by a dev session (pointing at a
///   console build) and follows the binary if the install location
///   ever moves (e.g. the per-user → per-machine install change in
///   #564).  `enable()` is idempotent, so this is one cheap registry
///   / plist / .desktop write per launch.
/// * Debug builds do the opposite: if an entry exists at all, remove
///   it, so a developer's machine never autostarts a console binary.
///   The stored preference is left alone — it's honoured again by the
///   next release build.
/// * A Flatpak re-sends the request to the portal in the background
///   (#604), so boot never waits for it.
pub fn reconcile_autostart_entry(app: &AppHandle, autostart_enabled: bool) {
    let launcher = app.autolaunch();
    if cfg!(debug_assertions) {
        match launcher.is_enabled() {
            Ok(true) => match launcher.disable() {
                Ok(()) => tracing::info!(
                    "autostart: removed OS login item — debug builds never autostart (#577)"
                ),
                Err(e) => tracing::warn!("autostart: could not remove OS login item: {e}"),
            },
            Ok(false) => {}
            Err(e) => tracing::debug!("autostart: query failed: {e}"),
        }
        return;
    }
    if !autostart_enabled {
        return;
    }
    #[cfg(target_os = "linux")]
    if flatpak::is_flatpak() {
        tauri::async_runtime::spawn(async {
            match flatpak::set_autostart(true).await {
                Ok(true) => tracing::debug!("autostart: login item refreshed via the portal"),
                Ok(false) => tracing::warn!("autostart: the desktop declined the login item"),
                Err(e) => tracing::warn!("autostart: could not refresh login item: {e}"),
            }
        });
        return;
    }
    match launcher.enable() {
        Ok(()) => tracing::debug!("autostart: login item refreshed to the current executable"),
        Err(e) => tracing::warn!("autostart: could not refresh OS login item: {e}"),
    }
}
