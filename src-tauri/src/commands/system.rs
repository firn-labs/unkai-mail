//! Shims for `unkai_commands::system`, see [`super`].

use tauri::{AppHandle, Manager, State};
use unkai_commands as cmds;
use unkai_commands::crypto_bridge::KeySource;
use unkai_commands::state::SystemFontsCache;
use unkai_commands::system::ViewerFile;
use unkai_core::UnkaiError;
use unkai_core::bytes::Bytes;
use unkai_core::file_name::safe_file_name;

use crate::dialogs::pick_save_path;
use crate::notification_icon::NotificationIconPath;
use crate::registry::{ProfileRegistry, profile_ctx};
use crate::{external_open, farewell, handoff, toast, windows};

#[tauri::command]
pub fn get_notification_icon_path(state: State<'_, NotificationIconPath>) -> String {
    state.0.to_string_lossy().into_owned()
}

/// Show a notification of the frontend (#415).  `false` where only the
/// notification plugin can do it; the frontend uses that then.
#[tauri::command]
#[allow(clippy::too_many_arguments)] // Tauri shim: params mirror the IPC payload + managed state
pub fn send_native_notification(
    app: AppHandle,
    title: String,
    body: String,
    account_id: Option<String>,
    folder: Option<String>,
    uid: Option<u32>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<bool, UnkaiError> {
    // All or nothing: a toast is about one message or about none.
    let target = match (account_id, folder, uid) {
        (Some(account_id), Some(folder), Some(uid)) => Some(toast::ClickTarget {
            account_id,
            folder,
            uid,
            profile_id: reg.profile_for_label(window.label()),
        }),
        _ => None,
    };
    toast::show(&app, &title, &body, target)
}

/// Leave something for a window that is about to open, see [`handoff`].
#[tauri::command]
pub fn put_popout_payload(
    label: String,
    payload: String,
    handoffs: State<'_, handoff::Handoffs>,
) -> Result<(), UnkaiError> {
    if windows::is_primary_label(&label) {
        return Err(UnkaiError::Other("only popouts take a payload".into()));
    }
    handoffs.put(label, payload);
    Ok(())
}

/// What another window left for this one.  Only the first call gets it.
#[tauri::command]
pub fn take_popout_payload(
    window: tauri::Window,
    handoffs: State<'_, handoff::Handoffs>,
) -> Option<String> {
    handoffs.take(window.label())
}

/// Map a popout window's label to the calling window's profile
/// BEFORE the popout is created, so its very first command already
/// resolves correctly (#535).  The shared frontend popout helper
/// awaits this ahead of `new WebviewWindow(...)`.
#[tauri::command]
pub fn register_popout_window(
    label: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    if windows::is_primary_label(&label) {
        return Err(UnkaiError::Other(
            "popout labels must not collide with profile windows".into(),
        ));
    }
    if window.app_handle().get_webview_window(&label).is_some() {
        return Err(UnkaiError::Other("this window is already open".into()));
    }
    let profile_id = reg.profile_for_label(window.label());
    reg.map_window(&label, &profile_id);
    Ok(())
}

#[tauri::command]
pub fn quit_app(app: AppHandle) {
    farewell::quit(&app);
}

/// How a window answers the `save-work` event, see [`farewell`].
#[tauri::command]
pub fn answer_farewell(
    answer: farewell::Answer,
    window: tauri::Window,
    farewells: State<'_, farewell::Farewells>,
) {
    farewells.answer(window.label(), answer);
}

/// Restart Unkai in place (#190 follow-up).
///
/// Used by the language-change confirmation popup: paraglide
/// resolves the active locale once, at boot, by walking its
/// strategy chain (`localStorage` → `preferredLanguage` →
/// `baseLocale`), so a runtime language switch can't take full
/// effect without a fresh process.  Tauri's `restart()` calls
/// the platform's "exec same binary" primitive, which is a
/// lot smoother than asking the user to close and reopen
/// manually.
#[tauri::command]
pub async fn restart_app(app: AppHandle) {
    if farewell::save_all(&app).await {
        app.request_restart();
    }
}

// ── In-app updater (#229) ───────────────────────────────────────
//
// Bodies live in `updater.rs`; these shims only resolve the
// machine-global `PendingUpdate` state.  Deliberately NOT
// profile-scoped — an update applies to the install, so there's no
// `profile_ctx` here.

/// The running app's version (from `tauri.conf.json`, kept in sync
/// with the workspace version).  The Settings page and the rail's
/// version label read this instead of baking the version into the
/// frontend bundle a second time.
#[tauri::command]
pub fn get_app_version(app: AppHandle) -> String {
    app.package_info().version.to_string()
}

// ── External-open handlers (#254 / #294 / #536) ─────────────────
//
// `bundle.fileAssociations` registers Unkai as an "Open with…"
// candidate for `.ics` / `.eml`, and the deep-link plugin makes us
// the OS `mailto:` handler.  Capture, buffering, and the "which
// profile window gets this?" routing all live in
// `external_open.rs` — these shims are just the frontend's
// cold-start drains plus the profile-identity stamp.

/// Frontend hook: drains the cold-start `mailto:` URL buffer
/// (#294) — a refresh of the window won't re-open them.  Live URLs
/// arriving after this point ride the `unkai://mailto` event.
#[tauri::command]
pub fn take_pending_mailto_urls() -> Vec<String> {
    external_open::take_pending_mailto_urls()
}

/// Frontend hook: drains the cold-start `.eml` / `.ics` file-open
/// buffer (#254).  Live paths (a second launch while we're
/// running) ride the `unkai://open-file` event instead (#536).
#[tauri::command]
pub fn take_pending_files_to_open() -> Vec<String> {
    external_open::take_pending_files_to_open()
}

/// Stamp the calling primary window with its profile's visual
/// identity (#536): the composited window/taskbar icon (PNG bytes
/// rendered by the frontend — the webview rasterizes emoji, Rust
/// doesn't) and the "Unkai Mail — Work" title.  On Windows this
/// also assigns the window's AppUserModelID so profiles can form
/// their own taskbar groups — see `windows::set_window_identity`.
#[tauri::command]
pub fn set_window_identity(
    window: tauri::WebviewWindow,
    reg: State<'_, ProfileRegistry>,
    title: String,
    icon_png: Option<Bytes>,
) -> Result<(), UnkaiError> {
    windows::set_window_identity(
        &window,
        &reg,
        &title,
        icon_png.as_ref().map(|png| png.0.as_slice()),
    )
}

/// Move the calling window with the pressed mouse button, on Windows,
/// where the app has no system title bar.  Synchronous on purpose, as it
/// has to run on the main thread.
#[tauri::command]
pub fn start_window_drag(window: tauri::Window) {
    windows::start_drag(&window);
}

/// Cross-platform "open the OS Default Apps panel" — used by the
/// settings page button so users can mark Unkai as the default
/// handler for `.ics` / `.eml` (which OS APIs don't let us do
/// programmatically without a COM dance on Windows).
///
/// - Windows: `start ms-settings:defaultapps` opens the modern
///   Settings panel directly on the Default-Apps page.
/// - macOS: no settings deep-link for default apps; we open the
///   user's home directory in Finder so they can right-click an
///   `.ics` / `.eml` → Get Info → "Open with" → "Change All".
/// - Linux: `xdg-mime default` is the canonical CLI; opening a
///   GUI panel varies wildly across desktops, so we fall back to
///   doing nothing and let the user run the CLI themselves.
#[tauri::command]
pub fn open_default_apps_settings() -> Result<(), UnkaiError> {
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("cmd")
            .args(["/C", "start", "", "ms-settings:defaultapps"])
            .spawn()
            .map_err(|e| UnkaiError::Other(format!("open defaults panel: {e}")))?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(std::env::var("HOME").unwrap_or_else(|_| "/".into()))
            .spawn()
            .map_err(|e| UnkaiError::Other(format!("open defaults panel: {e}")))?;
        return Ok(());
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        Err(UnkaiError::Other(
            "Default-app registration on Linux is per-desktop; \
             use `xdg-mime default unkai-mail.desktop text/calendar message/rfc822` \
             from a terminal to mark Unkai as the default handler."
                .into(),
        ))
    }
}

#[tauri::command]
pub async fn list_system_fonts(
    cache: State<'_, SystemFontsCache>,
) -> Result<Vec<String>, UnkaiError> {
    cmds::system::list_system_fonts(&cache).await
}

#[tauri::command]
pub async fn viewer_close_attachment(
    nc_id: String,
    temp_path: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::system::viewer_close_attachment(nc_id, temp_path, &h.ctx.cache).await
}

#[tauri::command]
pub async fn viewer_open_attachment(
    nc_id: String,
    filename: String,
    data: Bytes,
    content_type: Option<String>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<ViewerFile, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::system::viewer_open_attachment(nc_id, filename, data.0, content_type, &h.ctx.cache).await
}

#[tauri::command]
pub async fn viewer_sweep_temp(
    nc_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<u32, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::system::viewer_sweep_temp(nc_id, &h.ctx.cache).await
}

#[tauri::command(async)]
pub fn open_url(url: String) -> Result<(), UnkaiError> {
    cmds::system::open_url(url)
}

#[tauri::command]
pub async fn print_attachment(file_name: String, bytes: Bytes) -> Result<(), UnkaiError> {
    cmds::system::print_attachment(file_name, bytes.0).await
}

#[tauri::command]
pub async fn open_nextcloud_file_in_desktop_app(
    nc_id: String,
    path: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::system::open_nextcloud_file_in_desktop_app(nc_id, path, &h.ctx.cache).await
}

/// #477 — attachment Download with the "Save As" dialog on the
/// Rust side. Dialog first, so a cancel costs no network fetch;
/// then the fetch + write happen entirely in the backend. Returns
/// the chosen path, or `None` when the user cancels.
#[allow(clippy::too_many_arguments)] // Tauri command: each arg maps to a frontend invoke parameter
#[tauri::command]
pub async fn save_attachment_as(
    account_id: String,
    folder: String,
    uid: u32,
    part_id: u32,
    file_name: String,
    pgp_passphrase: Option<String>,
    app: AppHandle,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Option<String>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let Some(path) =
        pick_save_path(&app, "Save attachment", &safe_file_name(&file_name), None).await?
    else {
        return Ok(None);
    };
    let cache = h.ctx.cache_for(&account_id)?;
    let keys = KeySource::new(&account_id, &h.ctx.cache)?;
    cmds::system::save_attachment_to_path(
        &path,
        account_id,
        folder,
        uid,
        part_id,
        pgp_passphrase,
        &cache,
        &keys,
    )
    .await?;
    Ok(Some(path.display().to_string()))
}
