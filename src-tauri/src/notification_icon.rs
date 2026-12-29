//! The app icon as a file, for notifications that need a path to it.

use unkai_core::UnkaiError;

/// Absolute filesystem path to a PNG of our app icon, written at
/// startup. Returned to the frontend via `get_notification_icon_path`
/// so `sendNotification` calls can pass it through to libnotify /
/// the Windows toast / NSUserNotification on macOS, ensuring our
/// own icon shows up in the toast instead of a generic placeholder
/// (especially in dev builds where no .desktop / Start-Menu shortcut
/// exists yet to lend the OS a registered icon).
pub struct NotificationIconPath(pub std::path::PathBuf);

/// Bytes of `icons/icon.png`, baked in at compile time so we can
/// drop them onto disk on first launch without having to resolve a
/// runtime resource path that differs between `cargo tauri dev` and
/// bundled builds.
const NOTIFICATION_ICON_PNG: &[u8] = include_bytes!("../icons/icon.png");

/// Write the embedded icon to a stable temp-dir path and return it.
/// Idempotent — overwriting on every launch is cheap (~10 KB) and
/// keeps the file in sync with whatever's currently bundled.
pub fn install_notification_icon() -> Result<std::path::PathBuf, UnkaiError> {
    // The file is the bundled app icon (a static asset, identical
    // for all installs).  Predictable name in the per-user temp
    // dir is intentional — Windows' notification API needs a
    // stable on-disk path to reference.  No secret data here.
    // nosemgrep: rust.lang.security.temp-dir.temp-dir
    let dir = std::env::temp_dir().join("unkai-mail");
    std::fs::create_dir_all(&dir)
        .map_err(|e| UnkaiError::Other(format!("notification icon mkdir failed: {e}")))?;
    let path = dir.join("unkai-mail-icon.png");
    std::fs::write(&path, NOTIFICATION_ICON_PNG)
        .map_err(|e| UnkaiError::Other(format!("notification icon write failed: {e}")))?;
    Ok(path)
}
