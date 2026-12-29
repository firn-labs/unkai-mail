//! Desktop notifications that open a message when they are clicked
//! (#415).  The notification plugin can't do that, so Linux and Windows
//! are called directly.

use serde::Serialize;
use tauri::AppHandle;
#[cfg(any(target_os = "linux", windows))]
use tauri::Manager;
use unkai_core::UnkaiError;

#[cfg(any(target_os = "linux", windows))]
use crate::notification_icon::NotificationIconPath;

/// The message a notification is about.  Also the payload of the
/// `notification-clicked` event.  The profile says whose window opens it
/// (#535).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClickTarget {
    pub account_id: String,
    pub folder: String,
    pub uid: u32,
    pub profile_id: String,
}

/// Focus the owning profile's window and tell it which message was
/// clicked.  The focus happens here because a page in the background may
/// not take it on Windows.
#[cfg(any(target_os = "linux", windows))]
fn open_target(app: &AppHandle, target: &ClickTarget) {
    use crate::{registry::ProfileRegistry, windows};
    use tauri::Emitter;

    if let Err(e) = windows::focus_or_create_profile_window(app, &target.profile_id) {
        tracing::warn!("notification-click window raise failed: {e}");
    }
    // Only this profile's app windows.  One that was just created may
    // miss the event; then the click only opens the window.
    let reg = app.state::<ProfileRegistry>();
    for label in reg.labels_for_profile(&target.profile_id) {
        if windows::is_primary_label(&label)
            && let Err(e) = app.emit_to(label.as_str(), "notification-clicked", target)
        {
            tracing::warn!("failed to emit notification-clicked event: {e}");
        }
    }
}

/// Show a notification.  `Ok(false)` if only the plugin can do it.
#[cfg(target_os = "linux")]
pub fn show(
    app: &AppHandle,
    title: &str,
    body: &str,
    target: Option<ClickTarget>,
) -> Result<bool, UnkaiError> {
    use notify_rust::{Hint, Notification};

    // Without these hints the notification centers don't keep it.  The
    // first must name the desktop file the session knows us by, and a
    // Flatpak exports that under its own app id (#604).
    let desktop_entry = crate::flatpak::app_id().unwrap_or_else(|| "com.unkai.mail".to_string());
    // Sender and subject are in there, and most notification services
    // read the body as markup, with links and images.
    let takes_markup = notify_rust::get_capabilities()
        .is_ok_and(|all| all.iter().any(|c| c.starts_with("body-markup")));
    let body = if takes_markup {
        body.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    } else {
        body.to_string()
    };
    let mut n = Notification::new();
    n.summary(title)
        .body(&body)
        .appname("Unkai Mail")
        .hint(Hint::DesktopEntry(desktop_entry))
        .hint(Hint::Category("email".to_string()));
    let icon = app.state::<NotificationIconPath>();
    let icon_path = icon.0.to_string_lossy();
    if !icon_path.is_empty() {
        n.icon(&icon_path);
    }
    if target.is_some() {
        // The reserved id for a click on the notification itself.
        n.action("default", "Open");
    }
    let handle = n
        .show()
        .map_err(|e| UnkaiError::Other(format!("notify-rust failed: {e}")))?;
    if let Some(target) = target {
        // Waits until the notification is clicked or closed.
        let app = app.clone();
        std::thread::spawn(move || {
            handle.wait_for_action(move |action| {
                if action == "default" {
                    open_target(&app, &target);
                }
            });
        });
    }
    Ok(true)
}

/// Show a notification.  `Ok(false)` if only the plugin can do it.
#[cfg(windows)]
pub fn show(
    app: &AppHandle,
    title: &str,
    body: &str,
    target: Option<ClickTarget>,
) -> Result<bool, UnkaiError> {
    use tauri_winrt_notification::{IconCrop, Toast};

    // The same id as in `set_app_user_model_id`.
    let mut toast = Toast::new("com.unkai.mail").title(title).text1(body);
    let icon = app.state::<NotificationIconPath>();
    if !icon.0.as_os_str().is_empty() {
        toast = toast.icon(&icon.0, IconCrop::Square, "Unkai Mail");
    }
    if let Some(target) = target {
        let app = app.clone();
        toast = toast.on_activated(move |_action| {
            open_target(&app, &target);
            Ok(())
        });
    }
    match toast.show() {
        Ok(()) => Ok(true),
        Err(e) => {
            tracing::warn!("winrt toast failed, falling back to the plugin: {e}");
            Ok(false)
        }
    }
}

/// macOS: clicks would need a delegate of its own, so the plugin does it.
#[cfg(not(any(target_os = "linux", windows)))]
pub fn show(
    _app: &AppHandle,
    _title: &str,
    _body: &str,
    _target: Option<ClickTarget>,
) -> Result<bool, UnkaiError> {
    Ok(false)
}

/// Show a notification while no page is there that could do it.
pub fn show_without_window(
    app: &AppHandle,
    title: &str,
    body: &str,
    target: Option<ClickTarget>,
) -> Result<(), UnkaiError> {
    use tauri_plugin_notification::NotificationExt;

    // A thread of its own: the Linux service is called with a runtime of
    // its own, which must not start inside ours.
    let shown = std::thread::scope(|s| s.spawn(|| show(app, title, body, target)).join())
        .map_err(|_| UnkaiError::Other("the notification failed".into()))?;
    if shown? {
        return Ok(());
    }
    app.notification()
        .builder()
        .title(title)
        .body(body)
        .show()
        .map_err(|e| UnkaiError::Other(format!("notification failed: {e}")))
}
