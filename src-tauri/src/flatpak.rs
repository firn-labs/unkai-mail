//! Flatpak sandbox integration (#604).
//!
//! Inside a Flatpak the app sees its own `/tmp`, its own runtime dir
//! and a throwaway `$HOME`, so three things that just work in a distro
//! package need a detour:
//!
//!   * **Files other processes read by path** must live where the host
//!     sees them too.  The launcher script
//!     (`packaging/flatpak/unkai-mail.sh`) points `TMPDIR` at such a
//!     directory, which covers everything built on
//!     `std::env::temp_dir()`: the notification icon and attachments
//!     handed to another app.  The tray icon needs its own place,
//!     [`tray_icon_dir`].
//!   * **Launch on login**: an autostart entry written to the
//!     sandbox's `~/.config/autostart` never reaches the session.  The
//!     Background portal writes the real one — [`set_autostart`].
//!   * **`mailto:` registration**: the exported desktop file is the
//!     registration; the deep-link plugin's runtime one would only
//!     write into the sandbox.
//!
//! Every entry point is a no-op or `None` outside a Flatpak, so
//! callers branch on the return value instead of on `cfg`.

use crate::updater::InstallKind;

/// Whether this process runs inside a Flatpak sandbox.
pub fn is_flatpak() -> bool {
    InstallKind::detect() == InstallKind::Flatpak
}

/// The Flatpak application id, or `None` outside a Flatpak.  Doubles
/// as the basename of the exported desktop file.
#[cfg(target_os = "linux")]
pub fn app_id() -> Option<String> {
    if !is_flatpak() {
        return None;
    }
    std::env::var("FLATPAK_ID").ok().filter(|id| !id.is_empty())
}

/// Where the tray icon goes in a Flatpak: the desktop's panel loads it
/// by path, so the path has to be valid on the host.
///
/// Not under `$XDG_RUNTIME_DIR/app/<app-id>` like `TMPDIR`: inside the
/// sandbox that is a symlink to `/run/flatpak/app/…`, and
/// libayatana-appindicator resolves symlinks before it announces the
/// path, leaving the panel with one that only exists in here.  The
/// cache dir (`~/.var/app/<app-id>/cache`) is a plain directory on
/// both sides.
#[cfg(target_os = "linux")]
pub fn tray_icon_dir() -> Option<std::path::PathBuf> {
    app_id()?;
    Some(dirs::cache_dir()?.join("tray-icon"))
}

/// Ask the Background portal to add or remove the login item.
///
/// Returns what the portal granted.  The desktop may put a consent
/// dialog in front of the answer, so this can take as long as the user
/// does — never await it on a path that blocks the UI.
#[cfg(target_os = "linux")]
pub async fn set_autostart(enabled: bool) -> Result<bool, unkai_core::UnkaiError> {
    request_background(enabled)
        .await
        .map_err(|e| unkai_core::UnkaiError::Other(format!("background portal failed: {e}")))
}

/// `org.freedesktop.portal.Background.RequestBackground`, including
/// the request / response handshake every portal call goes through: the
/// method returns immediately and the answer arrives as a `Response`
/// signal on an object path derived from our bus name and a token we
/// pick — subscribed to *before* the call, so it can't be missed.
#[cfg(target_os = "linux")]
async fn request_background(autostart: bool) -> zbus::Result<bool> {
    use futures::StreamExt;
    use std::collections::HashMap;
    use zbus::{OwnedVariant, Variant};

    const PORTAL: &str = "org.freedesktop.portal.Desktop";

    let conn = zbus::Connection::session().await?;
    let token = format!("unkai_{}", uuid::Uuid::new_v4().simple());
    let sender = conn
        .unique_name()
        .map(|n| n.as_str().to_string())
        .unwrap_or_default();

    let request = zbus::Proxy::new(
        &conn,
        PORTAL,
        request_path(&sender, &token),
        "org.freedesktop.portal.Request",
    )
    .await?;
    let mut responses = request.receive_signal("Response").await?;

    let background = zbus::Proxy::new(
        &conn,
        PORTAL,
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Background",
    )
    .await?;
    let options: HashMap<&str, Variant<'_>> = HashMap::from([
        ("handle_token", Variant::from(token.as_str())),
        (
            "reason",
            Variant::from("Check for new mail and calendar reminders after you sign in"),
        ),
        ("autostart", Variant::from(autostart)),
        // Run inside the sandbox by the portal's generated entry.
        ("commandline", Variant::from(vec!["unkai-mail"])),
    ]);
    background
        .call_method("RequestBackground", &("", options))
        .await?;

    let response = responses
        .next()
        .await
        .ok_or_else(|| zbus::Error::Failure("portal closed without an answer".into()))?;
    let (code, results): (u32, HashMap<String, OwnedVariant>) = response.body().deserialize()?;
    // 0 = granted, 1 = the user said no, 2 = ended some other way.
    Ok(code == 0
        && results
            .get("autostart")
            .and_then(|v| bool::try_from(&**v).ok())
            .unwrap_or(false))
}

/// Object path of a portal request: the caller's unique bus name with
/// the leading `:` dropped and dots turned into underscores, then the
/// token.
#[cfg(target_os = "linux")]
fn request_path(sender: &str, token: &str) -> String {
    let sender = sender.trim_start_matches(':').replace('.', "_");
    format!("/org/freedesktop/portal/desktop/request/{sender}/{token}")
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn request_path_follows_the_portal_rule() {
        assert_eq!(
            request_path(":1.42", "unkai_abc"),
            "/org/freedesktop/portal/desktop/request/1_42/unkai_abc"
        );
    }
}
