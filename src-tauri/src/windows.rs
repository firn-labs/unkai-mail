//! Profile-window management (#535).
//!
//! One process, one *primary* window per profile: the statically
//! declared `"main"` window hosts the startup profile, and every
//! additional profile lives in a dynamically created `profile-*`
//! window.  This module is the only place that creates, finds, or
//! raises those windows — every "bring the app to the front"
//! surface (tray, single-instance second launch, mailto deep
//! links, notification clicks, the `show_main_window` IPC command)
//! funnels through [`show_primary_window`] instead of hardcoding
//! `get_webview_window("main")`.
//!
//! Popout windows (compose-*, mail-*, …) are created by the
//! frontend's shared popout helper; they register their label →
//! profile mapping via the `register_popout_window` command before
//! creation and are never treated as a profile's home window.

use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use unkai_core::UnkaiError;
use unkai_store::ProfilePaths;

use crate::registry::{self, ProfileRegistry};
use crate::tray::logo_bytes_for;

/// True for labels that host the full app shell for a profile —
/// the static `"main"` window or a dynamically created
/// `profile-*` window.  Popouts also map to a profile in the
/// registry but are never a profile's "home" window.
pub fn is_primary_label(label: &str) -> bool {
    label == "main" || label.starts_with("profile-")
}

/// Take the system title bar off a primary window on Windows, where the
/// page draws the buttons and moves the window itself
/// (`ui/src/lib/windowFrame.ts`).  Shadow, round corners, resizing at the
/// edges and snapping stay.  Call it before the first `show()`, or the
/// title bar flashes up.
///
/// Popouts are created without the title bar in `openPopout()`; windows
/// with foreign pages keep it.
#[cfg(windows)]
pub fn use_own_frame(win: &WebviewWindow) {
    if let Err(e) = win.set_decorations(false) {
        tracing::warn!("window '{}' keeps the system title bar: {e}", win.label());
    }
}

/// macOS and Linux draw the title bar themselves.
#[cfg(not(windows))]
pub fn use_own_frame(_win: &WebviewWindow) {}

/// Let the pressed mouse button move a window without a title bar, as if
/// it were on one.  Windows does the rest: snapping, and restoring a
/// maximised window that is pulled down.
///
/// Not `start_dragging()` from Tauri: a click on a maximised window that
/// doesn't move it leaves it "dragging" there for good, and from then on
/// the window can't be moved at all.
///
/// MUST run on the UI thread, which has the mouse capture.
#[cfg(windows)]
pub fn start_drag(win: &tauri::Window) {
    use ::windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
    use ::windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, ReleaseCapture, VK_LBUTTON, VK_RBUTTON,
    };
    use ::windows::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetSystemMetrics, HTCAPTION, PostMessageW, SM_SWAPBUTTON, WM_NCLBUTTONDOWN,
    };

    let Ok(hwnd) = win.hwnd() else { return };
    let mut at = POINT::default();
    // SAFETY: plain calls without memory of ours, apart from `at`, which
    // outlives its call.  An outdated `hwnd` only makes the post fail.
    // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
    let posted = unsafe {
        // The user may have let go before the call from the page arrived,
        // and the window would stick to the pointer.
        let button = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
            VK_RBUTTON
        } else {
            VK_LBUTTON
        };
        if GetAsyncKeyState(i32::from(button.0)) >= 0 {
            return;
        }
        GetCursorPos(&mut at)
            .and_then(|()| ReleaseCapture())
            .and_then(|()| {
                PostMessageW(
                    Some(HWND(hwnd.0)),
                    WM_NCLBUTTONDOWN,
                    WPARAM(HTCAPTION as usize),
                    LPARAM(screen_point(at.x, at.y)),
                )
            })
    };
    if let Err(e) = posted {
        tracing::warn!("window '{}' can't be moved: {e}", win.label());
    }
}

/// macOS and Linux have a title bar for it.
#[cfg(not(windows))]
pub fn start_drag(_win: &tauri::Window) {}

/// A place on the screen as mouse messages carry it: x in the lower and y
/// in the upper 16 bits, both signed, as screens can be left of or above
/// the main one.
#[cfg(windows)]
fn screen_point(x: i32, y: i32) -> isize {
    (((y as u32 & 0xffff) << 16) | (x as u32 & 0xffff)) as i32 as isize
}

/// Show + unminimize + focus, with the #470 Linux decoration
/// repair every un-hide needs.
pub fn raise(win: &WebviewWindow) {
    // show() may be a no-op if the window is already visible, but
    // unminimize() + set_focus() still make sense in that case.
    let _ = win.show();
    let _ = win.unminimize();
    let _ = win.set_focus();
    rebuild_decoration_input_region(win);
}

/// The profile's currently live primary window, if it has one.
fn primary_window_for_profile(app: &AppHandle, profile_id: &str) -> Option<WebviewWindow> {
    let reg = app.state::<ProfileRegistry>();
    reg.labels_for_profile(profile_id)
        .into_iter()
        .filter(|label| is_primary_label(label))
        .find_map(|label| app.get_webview_window(&label))
}

/// Make sure the profile's runtime context is open, building and
/// inserting one when it isn't (a profile whose windows were all
/// closed keeps its context — this only rebuilds after a
/// `delete_profile`-style shutdown or for a never-opened profile).
pub fn ensure_profile_context(app: &AppHandle, profile_id: &str) -> Result<(), UnkaiError> {
    let reg = app.state::<ProfileRegistry>();
    let _building = reg.building.lock().unwrap_or_else(|e| e.into_inner());
    if reg.context_for(profile_id).is_some() {
        return Ok(());
    }
    // Validate against the registry file before opening caches —
    // building a handle creates the profile's directory tree, and
    // doing that for a typo'd id would fabricate a ghost profile.
    let known = unkai_store::profiles::load_profiles(&reg.paths().profiles_json())?;
    if !known.profiles.iter().any(|p| p.id == profile_id) {
        return Err(UnkaiError::Other(format!(
            "no profile with id '{profile_id}'"
        )));
    }
    let handle = registry::build_profile_handle(app, profile_id, reg.paths(), reg.shared())?;
    reg.insert_profile(profile_id, handle);
    Ok(())
}

/// A `profile-*` label that is not currently in use.  Normally
/// `profile-<id>`; the suffixed fallback covers the corner where a
/// switch-in-place left a window *labelled* after this profile but
/// *showing* another one — labels are immutable, mappings aren't.
fn free_profile_label(app: &AppHandle, profile_id: &str) -> String {
    let base = format!("profile-{profile_id}");
    if app.get_webview_window(&base).is_none() {
        return base;
    }
    let mut n = 2u32;
    loop {
        let candidate = format!("{base}-{n}");
        if app.get_webview_window(&candidate).is_none() {
            return candidate;
        }
        n += 1;
    }
}

/// Create a primary window for the profile.  The label is mapped
/// in the registry BEFORE the webview exists so its very first IPC
/// command already resolves to the right profile.  Mirrors the
/// static `"main"` window's shape from `tauri.conf.json`,
/// including the created-hidden dance: the icon goes on first so
/// the taskbar never paints a frame with the wrong logo style.
///
/// `focus` steals the foreground via [`raise`] — required for
/// user-initiated raises (a plain `show()` on a created-hidden
/// window never runs the platform foreground-lock workarounds, so
/// the window would come up BEHIND the app the user was in on
/// Windows/Linux).  The startup fan-out passes `false` so N boot
/// windows don't fight over focus.
pub fn create_profile_window(
    app: &AppHandle,
    profile_id: &str,
    show: bool,
    focus: bool,
) -> Result<WebviewWindow, UnkaiError> {
    let reg = app.state::<ProfileRegistry>();
    let label = free_profile_label(app, profile_id);
    reg.map_window(&label, profile_id);

    let url = format!("index.html?profile={profile_id}");
    let built = WebviewWindowBuilder::new(app, &label, WebviewUrl::App(url.into()))
        .title("Unkai Mail")
        .inner_size(1200.0, 800.0)
        .resizable(true)
        .visible(false)
        .disable_drag_drop_handler()
        .build();
    let win = match built {
        Ok(win) => win,
        Err(e) => {
            // Never leave a mapping for a window that won't exist.
            reg.unmap_window(&label);
            return Err(UnkaiError::Other(format!(
                "could not create window for profile '{profile_id}': {e}"
            )));
        }
    };

    use_own_frame(&win);

    // The window icon follows the profile's own logo style.
    // `try_read` instead of a blocking read: this runs from async
    // commands and the setup hook alike, and an (unlikely)
    // contended lock only costs us the default style for this
    // window's lifetime.
    let style = reg
        .context_for(profile_id)
        .and_then(|h| h.ctx.settings.try_read().map(|s| s.logo_style.clone()).ok())
        .unwrap_or_else(|| "storm".to_string());
    if let Ok(img) = tauri::image::Image::from_bytes(logo_bytes_for(&style))
        && let Err(e) = win.set_icon(img)
    {
        tracing::warn!("failed to apply window icon on profile window: {e}");
    }

    if show {
        if focus {
            // show + unminimize + set_focus + the #470 repair.
            raise(&win);
        } else {
            let _ = win.show();
            // #470 — the `visible: false` → `show()` transition is
            // where the Linux titlebar loses its buttons.
            rebuild_decoration_input_region(&win);
        }
    }
    Ok(win)
}

/// Focus the profile's primary window, creating one (and its
/// runtime context) when none exists.
pub fn focus_or_create_profile_window(app: &AppHandle, profile_id: &str) -> Result<(), UnkaiError> {
    if let Some(win) = primary_window_for_profile(app, profile_id) {
        raise(&win);
        return Ok(());
    }
    ensure_profile_context(app, profile_id)?;
    create_profile_window(app, profile_id, true, true).map(|_| ())
}

/// The primary window [`show_primary_window`] raised, and whether
/// it had to be created fresh — a fresh webview has no event
/// listeners yet, so callers wanting to hand it an event must use
/// the cold-start buffers instead of emitting.
pub struct RaisedWindow {
    pub window: WebviewWindow,
    pub created: bool,
}

/// Bring "the app" to the front when the caller has no profile of
/// its own: the most recently focused primary window, else any
/// live primary window, else a (re)created window for the startup
/// profile.  Returns the raised window so callers can target
/// events at it (tray Compose, mailto forwarding).
pub fn show_primary_window(app: &AppHandle) -> Result<RaisedWindow, UnkaiError> {
    let reg = app.state::<ProfileRegistry>();
    if let Some(label) = reg.last_focused_label()
        && let Some(win) = app.get_webview_window(&label)
    {
        raise(&win);
        return Ok(RaisedWindow {
            window: win,
            created: false,
        });
    }
    // No focus bookmark (e.g. booted straight into the tray with
    // start_minimized) — fall back to any live primary window,
    // preferring the startup profile's.
    let startup = reg.startup_profile_id().to_string();
    if let Some(win) = primary_window_for_profile(app, &startup) {
        raise(&win);
        return Ok(RaisedWindow {
            window: win,
            created: false,
        });
    }
    for id in reg.profiles_with_windows(|_| true) {
        if let Some(win) = primary_window_for_profile(app, &id) {
            raise(&win);
            return Ok(RaisedWindow {
                window: win,
                created: false,
            });
        }
    }
    ensure_profile_context(app, &startup)?;
    create_profile_window(app, &startup, true, true).map(|window| RaisedWindow {
        window,
        created: true,
    })
}

/// Stamp a primary window with its profile's visual identity
/// (#536): window title ("Unkai Mail — Work"), the composited
/// window/taskbar icon, and — on Windows — the AppUserModelID
/// that decides which taskbar group the window belongs to.
///
/// The icon PNG is rendered by the *frontend* (base logo + the
/// profile's emoji / named-icon badge on a canvas): the webview
/// rasterizes colour emoji natively, Rust doesn't — that split is
/// deliberate.  `None` keeps whatever icon the window already has
/// (the plain per-style logo `create_profile_window` applies).
///
/// Platform behaviour differs — documented in README's platform
/// notes:
///   * **Windows**: the taskbar groups buttons by AppUserModelID,
///     and a grouped button's icon comes from the AUMID's
///     registered shortcut (or the shell's per-AUMID icon cache),
///     NOT from the live window icon.  So once the registry holds
///     more than one profile, EVERY primary window — the startup
///     profile's included — gets a per-profile AUMID
///     (`com.unkai.mail.profile.<id>`): each profile forms its own
///     taskbar group showing its own badged icon.  (Keeping the
///     startup window on the base AUMID was tried first; its
///     button then showed the shortcut/cached plain logo while
///     other profiles showed badges — exactly the inconsistency
///     users notice.)  The cost: with profiles in play, a pinned
///     Unkai icon is a launcher, not a merged button — clicking it
///     still raises the app via the single-instance forward.
///     Single-profile installs keep the base `com.unkai.mail`
///     AUMID and classic pin behaviour.
///   * **macOS**: one Dock icon per process — the per-window icon
///     still helps in Mission Control and window switchers, and
///     the title carries the profile everywhere.
///   * **Linux**: depends on the shell; the window icon + title
///     are honoured by the common Alt-Tab and dock
///     implementations.
pub fn set_window_identity(
    win: &WebviewWindow,
    reg: &ProfileRegistry,
    title: &str,
    icon_png: Option<&[u8]>,
) -> Result<(), UnkaiError> {
    // Popouts own their titles (compose subject, mail subject…)
    // and never form a profile's taskbar identity — refuse quietly
    // rather than let a stray call restyle them.
    if !is_primary_label(win.label()) {
        return Ok(());
    }
    win.set_title(title)
        .map_err(|e| UnkaiError::Other(format!("set window title: {e}")))?;
    if let Some(bytes) = icon_png {
        match tauri::image::Image::from_bytes(bytes) {
            // Best-effort: a bad PNG or a platform refusal costs
            // the badge, not the title.
            Ok(img) => {
                if let Err(e) = win.set_icon(img) {
                    tracing::warn!("failed to apply profile window icon: {e}");
                } else {
                    tracing::debug!(
                        "applied profile window icon on '{}' ({} bytes)",
                        win.label(),
                        bytes.len()
                    );
                }
            }
            Err(e) => tracing::warn!("profile window icon PNG did not decode: {e}"),
        }
    }
    #[cfg(windows)]
    {
        // Multi-profile ⇒ per-profile AUMIDs on every primary
        // window (see the doc comment for why the startup profile
        // is not exempt).  Registry-file read, not a cached count:
        // identity re-stamps are rare (profile switch / rename /
        // re-icon), and the answer must reflect a profile created
        // or deleted moments ago — the same `profiles-changed`
        // broadcast that re-runs the frontend effect calling us.
        let multi = unkai_store::profiles::load_profiles(&reg.paths().profiles_json())
            .map(|r| r.profiles.len() > 1)
            .unwrap_or_else(|e| {
                tracing::warn!("window AUMID: profile registry unreadable, keeping base: {e}");
                false
            });
        let aumid = if multi {
            format!(
                "com.unkai.mail.profile.{}",
                reg.profile_for_label(win.label())
            )
        } else {
            "com.unkai.mail".to_string()
        };
        // Marshal to the UI thread: Tauri commands run on async
        // worker threads with no COM apartment, and the shell's
        // window property store must not be touched from one.
        let w = win.clone();
        if let Err(e) = win.run_on_main_thread(move || set_window_app_user_model_id(&w, &aumid)) {
            tracing::warn!("window AUMID main-thread dispatch failed: {e}");
        }
    }
    #[cfg(not(windows))]
    let _ = reg;
    Ok(())
}

/// Assign a per-window AppUserModelID (#536).  Tauri doesn't
/// expose this; the property-store route is the documented way to
/// give one window of a process its own taskbar identity.  A
/// switch-in-place re-stamps the same window with the new
/// profile's AUMID — the taskbar regroups live.
///
/// MUST run on the UI thread (the `set_window_identity` caller
/// marshals via `run_on_main_thread`) — the shell's window
/// property store is apartment-bound and Tauri's async command
/// threads carry no COM apartment.
#[cfg(windows)]
fn set_window_app_user_model_id(win: &WebviewWindow, aumid: &str) {
    use ::windows::Win32::Foundation::{HWND, PROPERTYKEY};
    use ::windows::Win32::System::Com::StructuredStorage::{
        PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0, PropVariantClear,
    };
    use ::windows::Win32::System::Variant::VT_LPWSTR;
    use ::windows::Win32::UI::Shell::PropertiesSystem::{
        IPropertyStore, SHGetPropertyStoreForWindow,
    };
    use ::windows::Win32::UI::Shell::SHStrDupW;
    use ::windows::core::{GUID, PCWSTR};

    // PKEY_AppUserModel_ID — {9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}, 5.
    // Spelled out because windows-rs doesn't export the PKEY_*
    // constants for the AppUserModel property set.
    const PKEY_APP_USER_MODEL_ID: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3),
        pid: 5,
    };

    let hwnd = match win.hwnd() {
        Ok(h) => HWND(h.0),
        Err(e) => {
            tracing::warn!("window AUMID: no HWND: {e}");
            return;
        }
    };
    let wide: Vec<u16> = aumid.encode_utf16().chain(std::iter::once(0)).collect();
    // Hand-assembled VT_LPWSTR PROPVARIANT — this windows-rs
    // version ships raw bindings only (no `From<&str>`), and the
    // `InitPropVariantFromString*` helpers all build *vectors*,
    // which the AppUserModel property rejects.
    //
    // The string is duplicated into COM-allocator memory via
    // `SHStrDupW` and released with `PropVariantClear`, exactly as
    // if `InitPropVariantFromString` had built it.  Do NOT point
    // the PROPVARIANT at Rust-owned memory instead: the shell
    // frees the value with `CoTaskMemFree`, and handing it a
    // `Vec`'s pointer corrupts the process heap (0xc0000374 at
    // startup — found the hard way).
    //
    // SAFETY: `hwnd` is a live window handle owned by this
    // process; the property store is used and released inside this
    // scope; `wide` outlives the `SHStrDupW` call that copies it;
    // and the CoTaskMem string is owned by the PROPVARIANT until
    // the unconditional `PropVariantClear`.
    // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
    let result: ::windows::core::Result<()> = (|| unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(hwnd)?;
        let dup = SHStrDupW(PCWSTR(wide.as_ptr()))?;
        let mut value = PROPVARIANT {
            Anonymous: PROPVARIANT_0 {
                Anonymous: std::mem::ManuallyDrop::new(PROPVARIANT_0_0 {
                    vt: VT_LPWSTR,
                    wReserved1: 0,
                    wReserved2: 0,
                    wReserved3: 0,
                    Anonymous: PROPVARIANT_0_0_0 { pwszVal: dup },
                }),
            },
        };
        let set = store
            .SetValue(&PKEY_APP_USER_MODEL_ID, &value)
            .and_then(|()| store.Commit());
        let _ = PropVariantClear(&mut value);
        set
    })();
    if let Err(e) = result {
        // Best-effort by design (#536): grouping falls back to the
        // process AUMID; icon + title still carry the profile.
        tracing::warn!("window AUMID assignment failed: {e}");
    }
}

/// Persist the `last_used` bookkeeping for a profile off the event
/// loop — a tiny JSON rewrite, but window-focus events fire on the
/// UI thread and file IO does not belong there.  Runs through
/// `update_registry`, which serialises against the profile CRUD
/// commands — an unsynchronised save here could clobber a profile
/// the user just created in Settings.
pub fn persist_last_used(paths: ProfilePaths, profile_id: String) {
    tauri::async_runtime::spawn_blocking(move || {
        let result = unkai_store::profiles::update_registry(&paths, |registry| {
            unkai_store::profiles::touch_last_used_entry(registry, &profile_id);
            Ok(())
        });
        if let Err(e) = result {
            tracing::warn!("could not update profile last-used bookkeeping: {e}");
        }
    });
}

/// Tells Windows that this process should attribute its toast
/// notifications to a specific AUMID instead of inheriting the
/// launching process's (which surfaces as "PowerShell" / "cmd" /
/// "Git Bash" depending on how the dev binary was started).
///
/// The string MUST match the AUMID baked into the installer's
/// Start-Menu shortcut for the toast's display name + icon to
/// resolve correctly in installed builds; we use the same bundle
/// identifier (`com.unkai.mail`) the Tauri config sets so the two
/// stay in lockstep.
#[cfg(windows)]
pub fn set_app_user_model_id() {
    // `::windows` = the windows-rs crate — the leading `::`
    // disambiguates from our own `crate::windows` module (#535).
    use ::windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
    use ::windows::core::HSTRING;

    let aumid = HSTRING::from("com.unkai.mail");
    // SAFETY: the function takes a PCWSTR derived from a live
    // HSTRING; the call has no preconditions beyond a valid
    // null-terminated wide string, which `HSTRING` guarantees.
    if let Err(e) =
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe { SetCurrentProcessExplicitAppUserModelID(&aumid) }
    {
        tracing::warn!("SetCurrentProcessExplicitAppUserModelID failed: {e}");
    }
}

/// #470 — rebuild the GTK client-side decoration so its buttons
/// accept clicks again.
///
/// On Wayland GTK draws our titlebar itself (GTK3 doesn't implement
/// `xdg-decoration`, so KWin can't decorate us), which makes the
/// minimise / maximise / close buttons part of the app's own surface.
/// A window created with `visible: false` and shown later never gets
/// that decoration wired up properly: the titlebar swallows every
/// click while the page inside stays perfectly interactive. Reported
/// on Kubuntu/KWin, and the same shape as upstream
/// tauri-apps/tauri#11856.
///
/// Toggling resizability re-runs GTK's `update_window_buttons()`,
/// which rebuilds the button box and restores input. Measured against
/// a no-op control on the reporter's machine: without this the buttons
/// are dead on every launch, with it they work immediately.
///
/// Two details are load-bearing:
///   * **Main thread.** GTK is not thread-safe; called from the async
///     runtime the toolkit calls silently do nothing.
///   * **One step per main-loop iteration.** Setting the flag off and
///     on back-to-back is coalesced into a no-op, so the steps are
///     spread across glib idle callbacks — the same shape tao uses for
///     its own maximize (`util::WindowMaximizeProcess`).
///
/// Skipped for maximised and fullscreen windows: those states arrive
/// via a compositor configure, which rebuilds the decoration anyway,
/// and dropping resizability underneath them risks disturbing their
/// geometry.
#[cfg(target_os = "linux")]
pub fn rebuild_decoration_input_region(win: &WebviewWindow) {
    if win.is_maximized().unwrap_or(false) || win.is_fullscreen().unwrap_or(false) {
        return;
    }
    let win = win.clone();
    tauri::async_runtime::spawn(async move {
        // Let the map settle first; repairing a window that is still
        // being mapped just gets folded into the map itself.
        tokio::time::sleep(std::time::Duration::from_millis(120)).await;
        let marshalled = win.clone().run_on_main_thread(move || {
            use gtk::prelude::*;
            let Ok(gtk_win) = win.gtk_window() else {
                tracing::warn!("#470: gtk_window() unavailable, skipping decoration repair");
                return;
            };
            // Restore whatever the window was actually set to rather
            // than assuming resizable — a fixed-size window must not
            // silently become resizable.
            let was_resizable = gtk_win.is_resizable();
            let step = std::cell::Cell::new(0u8);
            gtk::glib::idle_add_local_full(gtk::glib::Priority::DEFAULT_IDLE, move || {
                match step.get() {
                    0 => {
                        gtk_win.set_resizable(!was_resizable);
                        step.set(1);
                        gtk::glib::ControlFlow::Continue
                    }
                    _ => {
                        gtk_win.set_resizable(was_resizable);
                        gtk::glib::ControlFlow::Break
                    }
                }
            });
        });
        if let Err(e) = marshalled {
            tracing::warn!("#470: could not reach the main thread for decoration repair: {e}");
        }
    });
}

/// No-op off Linux: Windows and macOS draw our titlebar in the
/// compositor, so its buttons can't be affected by anything we do.
#[cfg(not(target_os = "linux"))]
pub fn rebuild_decoration_input_region(_win: &WebviewWindow) {}

/// Window lifecycle ↔ profile registry (#533/#535).  One
/// handler for every window — primary or popout — so none
/// of this logic is re-installed per window:
///
///   * Destroyed → drop the label→profile mapping (labels
///     are reusable, and switch-in-place remaps them).
///     Closing a profile's LAST window deliberately keeps
///     its runtime context and background loops running —
///     sync continues and the tray keeps the aggregate
///     badge.  Reminders become plain toasts then (see
///     `notifier.rs`); new-mail toasts pause, because the
///     frontend raises them (#535).  Only
///     `delete_profile` and app exit tear contexts down.
///   * CloseRequested on the static "main" window →
///     minimize to tray when the window's *current* profile
///     says so.  Resolved through the registry at event
///     time, never a captured settings Arc — a
///     switch-in-place must flip the behaviour with the
///     profile.  `profile-*` windows always destroy on
///     close (see the arm below for why).
///   * CloseRequested on any primary window that really closes →
///     its page saves its work first (see `farewell.rs`).
///   * Focused on a primary window → bookmark it as the
///     window tray clicks / second launches / deep links
///     raise, and keep the profile `last_used` order fresh.
pub fn on_window_event(window: &tauri::Window, event: &tauri::WindowEvent) {
    let Some(reg) = window.app_handle().try_state::<ProfileRegistry>() else {
        return;
    };
    match event {
        tauri::WindowEvent::Destroyed => {
            reg.unmap_window(window.label());
            window
                .state::<crate::handoff::Handoffs>()
                .take(window.label());
        }
        tauri::WindowEvent::CloseRequested { api, .. } => {
            // Minimize-to-tray applies to the static
            // "main" window ONLY.  A hidden `profile-*`
            // window would keep its label→profile mapping
            // forever (Destroyed never fires), which makes
            // its profile permanently undeletable — the
            // refusal says "close its window first" about
            // a window the user already closed.  Closing a
            // profile-* window destroys it; the profile's
            // context keeps syncing and the tray raises or
            // re-creates a window on demand.
            if window.label() == "main"
                && let Ok(h) = reg.handle_for_label(window.label())
            {
                // `blocking_read` is safe here: window
                // events fire off the async runtime.
                let should_hide = h.ctx.settings.blocking_read().minimize_to_tray;
                if should_hide {
                    api.prevent_close();
                    let _ = window.hide();
                    return;
                }
            }
            if is_primary_label(window.label()) {
                api.prevent_close();
                let window = window.clone();
                tauri::async_runtime::spawn(async move {
                    if crate::farewell::save_window(window.app_handle(), window.label()).await
                        && let Err(e) = window.destroy()
                    {
                        tracing::warn!("window '{}' stays open: {e}", window.label());
                    }
                });
            }
        }
        tauri::WindowEvent::Focused(true) if is_primary_label(window.label()) => {
            let profile_id = reg.profile_for_label(window.label());
            // Persist `last_used` only when the focused
            // PROFILE changed — not on every focus flip
            // between windows of the same profile.
            if reg.note_focused(window.label(), &profile_id) {
                persist_last_used(reg.paths().clone(), profile_id);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    /// Windows with foreign pages must never get rights over the window.
    #[test]
    fn only_windows_of_the_app_have_buttons() {
        let capability: serde_json::Value =
            serde_json::from_str(include_str!("../capabilities/windows-frame.json"))
                .expect("valid JSON");
        assert_eq!(capability["platforms"], serde_json::json!(["windows"]));
        assert!(capability.get("remote").is_none());
        let labels: Vec<&str> = capability["windows"]
            .as_array()
            .expect("a list of labels")
            .iter()
            .filter_map(|label| label.as_str())
            .collect();
        assert!(labels.contains(&"main") && labels.contains(&"profile-*"));
        for foreign in ["*", "att-*", "form-*", "share-*"] {
            assert!(!labels.contains(&foreign), "{foreign}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_point_on_any_screen_fits_into_a_mouse_message() {
        assert_eq!(super::screen_point(3, 2), 0x0002_0003);
        // Left of and above the main screen
        assert_eq!(super::screen_point(-1, 5), 0x0005_ffff);
        assert_eq!(super::screen_point(7, -1), 0xffff_0007_u32 as i32 as isize);
    }
}
