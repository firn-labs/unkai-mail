//! The tray icon, its menu and assets, and the base-bitmap state the badge renderer
//! composites onto (#476: split out of `main.rs`).
//!
//! Purely desktop chrome — nothing here is reachable from
//! `unkai-commands`, which reaches the tray through
//! [`UiNotifier`](unkai_commands::UiNotifier) instead.

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{App, Emitter, Manager};
use unkai_core::UnkaiError;

use crate::registry::ProfileRegistry;
use crate::{farewell, windows};

/// The *current* tray icon in raw RGBA, onto which the badge renderer
/// overlays the unread count.  Wrapped in a `Mutex` so `set_logo_style`
/// can hot-swap the bitmaps when the user picks a different style without
/// restarting the app.
pub struct TrayBaseIcon(pub std::sync::Mutex<TrayIcons>);

/// One logo style: quiet, and lit while there is unread mail.
#[derive(Clone)]
pub struct TrayIcons {
    pub quiet: TrayBaseIconBitmap,
    pub lit: TrayBaseIconBitmap,
}

impl TrayIcons {
    pub fn for_style(style: &str) -> Result<Self, UnkaiError> {
        Ok(Self {
            quiet: decode_logo_png(logo_bytes_for(style))?,
            lit: decode_logo_png(lit_logo_bytes_for(style))?,
        })
    }
}

#[derive(Clone)]
pub struct TrayBaseIconBitmap {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Bytes of every per-style logo PNG, baked into the binary at
/// compile time so the picker doesn't depend on runtime resources.
/// 256 px is the right pick: large enough that downscales for the
/// 32 px tray and the 16/32 px Windows window icon stay sharp,
/// small enough that all styles together stay far below 1 MB.
pub mod logo_assets {
    /// The current set: a cloud rising out of an envelope, quiet and lit.
    macro_rules! cloud {
        ($quiet:ident, $lit:ident, $folder:literal) => {
            pub const $quiet: &[u8] = include_bytes!(concat!(
                "../../logos/unkai-logo-v3/png/",
                $folder,
                "/unkai-256.png"
            ));
            pub const $lit: &[u8] = include_bytes!(concat!(
                "../../logos/unkai-logo-v3/png/",
                $folder,
                "/unkai-lit-256.png"
            ));
        };
    }
    cloud!(CLOUD, CLOUD_LIT, "unkai");
    cloud!(CLOUD_COPPER, CLOUD_COPPER_LIT, "copper");
    cloud!(CLOUD_FOREST, CLOUD_FOREST_LIT, "forest");
    cloud!(CLOUD_OCEAN, CLOUD_OCEAN_LIT, "ocean");
    cloud!(CLOUD_ROSE, CLOUD_ROSE_LIT, "rose");
    cloud!(CLOUD_SLATE, CLOUD_SLATE_LIT, "slate");

    // ── The sets of earlier versions, for whoever picked one ─────
    pub const STORM: &[u8] = include_bytes!("../../logos/unkai-logo/png/storm/unkai-256.png");
    pub const DAWN: &[u8] = include_bytes!("../../logos/unkai-logo/png/dawn/unkai-256.png");
    pub const MINT: &[u8] = include_bytes!("../../logos/unkai-logo/png/mint/unkai-256.png");
    pub const SKY: &[u8] = include_bytes!("../../logos/unkai-logo/png/sky/unkai-256.png");
    pub const TWILIGHT: &[u8] = include_bytes!("../../logos/unkai-logo/png/twilight/unkai-256.png");
    pub const MONO_BLACK: &[u8] =
        include_bytes!("../../logos/unkai-logo/png/monochrome/unkai-mono-black.png");
    pub const MONO_WHITE: &[u8] =
        include_bytes!("../../logos/unkai-logo/png/monochrome/unkai-mono-white.png");

    // ── v2 logo set (added in #197 follow-up) ────────────────────
    // Same 256 px naming convention as v1; lives under the
    // separate `unkai-logo-v2` folder so the original art and
    // the new pack stay independently swappable.
    pub const COPPER: &[u8] = include_bytes!("../../logos/unkai-logo-v2/png/copper/unkai-256.png");
    pub const FOREST: &[u8] = include_bytes!("../../logos/unkai-logo-v2/png/forest/unkai-256.png");
    pub const MIDNIGHT: &[u8] =
        include_bytes!("../../logos/unkai-logo-v2/png/midnight/unkai-256.png");
    pub const OCEAN: &[u8] = include_bytes!("../../logos/unkai-logo-v2/png/ocean/unkai-256.png");
    pub const ROSE: &[u8] = include_bytes!("../../logos/unkai-logo-v2/png/rose/unkai-256.png");
    pub const SLATE: &[u8] = include_bytes!("../../logos/unkai-logo-v2/png/slate/unkai-256.png");
    pub const SUNSET: &[u8] = include_bytes!("../../logos/unkai-logo-v2/png/sunset/unkai-256.png");
}

/// Map a style slug to the embedded PNG bytes.  Unknown slug →
/// fall back to the default so a stray value (mistyped settings file,
/// future-renamed style) can never leave the tray with no icon.
pub fn logo_bytes_for(style: &str) -> &'static [u8] {
    match style {
        "cloud-copper" => logo_assets::CLOUD_COPPER,
        "cloud-forest" => logo_assets::CLOUD_FOREST,
        "cloud-ocean" => logo_assets::CLOUD_OCEAN,
        "cloud-rose" => logo_assets::CLOUD_ROSE,
        "cloud-slate" => logo_assets::CLOUD_SLATE,
        // v1 styles (atmospheric set)
        "storm" => logo_assets::STORM,
        "dawn" => logo_assets::DAWN,
        "mint" => logo_assets::MINT,
        "sky" => logo_assets::SKY,
        "twilight" => logo_assets::TWILIGHT,
        "monochrome-black" => logo_assets::MONO_BLACK,
        "monochrome-white" => logo_assets::MONO_WHITE,
        // v2 styles (elemental set)
        "copper" => logo_assets::COPPER,
        "forest" => logo_assets::FOREST,
        "midnight" => logo_assets::MIDNIGHT,
        "ocean" => logo_assets::OCEAN,
        "rose" => logo_assets::ROSE,
        "slate" => logo_assets::SLATE,
        "sunset" => logo_assets::SUNSET,
        _ => logo_assets::CLOUD,
    }
}

/// The same while there is unread mail: the cloud lights up.  The styles
/// of earlier versions have only one picture.
pub fn lit_logo_bytes_for(style: &str) -> &'static [u8] {
    match style {
        "cloud" => logo_assets::CLOUD_LIT,
        "cloud-copper" => logo_assets::CLOUD_COPPER_LIT,
        "cloud-forest" => logo_assets::CLOUD_FOREST_LIT,
        "cloud-ocean" => logo_assets::CLOUD_OCEAN_LIT,
        "cloud-rose" => logo_assets::CLOUD_ROSE_LIT,
        "cloud-slate" => logo_assets::CLOUD_SLATE_LIT,
        other => logo_bytes_for(other),
    }
}

/// Decode a PNG into the raw RGBA + dims that Tauri's
/// `tauri::image::Image::new` and our badge compositor both want.
/// Reuses Tauri's bundled PNG decoder so we don't pull a separate
/// `image` crate just for this.
pub fn decode_logo_png(bytes: &[u8]) -> Result<TrayBaseIconBitmap, UnkaiError> {
    let img = tauri::image::Image::from_bytes(bytes)
        .map_err(|e| UnkaiError::Other(format!("failed to decode logo PNG: {e}")))?;
    Ok(TrayBaseIconBitmap {
        rgba: img.rgba().to_vec(),
        width: img.width(),
        height: img.height(),
    })
}

/// Put the tray icon and its menu in place, and the logo of the user on
/// the main window.  Runs in `setup`, which has the `App` it needs.
pub fn build(app: &mut App, logo_style: &str) -> Result<(), Box<dyn std::error::Error>> {
    let handle = app.handle().clone();
    let menu = Menu::with_items(
        &handle,
        &[
            &MenuItem::with_id(&handle, "open", "Open Unkai", true, None::<&str>)?,
            &MenuItem::with_id(&handle, "check", "Check Mail Now", true, None::<&str>)?,
            &MenuItem::with_id(&handle, "compose", "Compose", true, None::<&str>)?,
            &PredefinedMenuItem::separator(&handle)?,
            &MenuItem::with_id(&handle, "quit", "Quit Unkai", true, None::<&str>)?,
        ],
    )?;

    // Falls back to the default if decoding fails for any reason — keeps
    // the tray from coming up blank on a malformed settings file.
    let style_bytes = logo_bytes_for(logo_style);
    let initial_icons = TrayIcons::for_style(logo_style).unwrap_or_else(|e| {
        tracing::warn!(
            "logo style '{logo_style}' failed to decode ({e}); \
                     falling back to the default"
        );
        TrayIcons::for_style("cloud").expect("the default logo must always decode")
    });

    // Reflect the chosen style on the main window — the
    // titlebar icon and (on Windows) the taskbar entry both
    // pick up `set_icon`.
    if let Some(win) = app.get_webview_window("main")
        && let Ok(img) = tauri::image::Image::from_bytes(style_bytes)
        && let Err(e) = win.set_icon(img)
    {
        tracing::warn!("failed to apply window icon at boot: {e}");
    }

    // Tauri's `Image::from_bytes` decodes into owned RGBA
    // (`Image<'static>`), which is what `TrayIconBuilder`
    // wants.  Using `from_bytes` again here (instead of
    // `Image::new(&initial_icons.quiet.rgba, ...)`) sidesteps a
    // borrow-vs-move conflict where we want to *also*
    // hand `initial_icons` to the managed-state stash.
    let tray_icon = tauri::image::Image::from_bytes(style_bytes)
        .map_err(|e| UnkaiError::Other(format!("decode tray icon: {e}")))?;

    // Stash the base RGBA in managed state so the badge
    // renderer (and `set_logo_style`) can re-composite
    // without re-reading the PNG on every unread-count
    // change or style swap.
    app.manage(TrayBaseIcon(std::sync::Mutex::new(initial_icons)));

    let tray_builder = TrayIconBuilder::with_id("unkai-main");
    #[cfg(target_os = "linux")]
    let tray_builder = match crate::flatpak::tray_icon_dir() {
        Some(dir) => tray_builder.temp_dir_path(dir),
        None => tray_builder,
    };
    let _tray = tray_builder
        .icon(tray_icon)
        .tooltip("Unkai Mail")
        .menu(&menu)
        // Windows: without this, left-click auto-pops the menu
        // and our click-handler never fires. We want left-click
        // to show the window, right-click to show the menu.
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => {
                // #535: raises the most recently focused
                // profile window (the tray is shared
                // chrome with no profile of its own).
                if let Err(e) = windows::show_primary_window(app) {
                    tracing::warn!("tray open failed: {e}");
                }
            }
            "check" => {
                // The tray is shared chrome — "Check Mail
                // Now" fans out across every open profile.
                for h in app.state::<ProfileRegistry>().handles() {
                    let ctx = h.ctx.clone();
                    tauri::async_runtime::spawn(async move {
                        if let Err(e) = unkai_commands::mail::check_mail_now_inner(&ctx).await {
                            tracing::warn!("tray check_mail_now failed: {e}");
                        }
                    });
                }
            }
            "compose" => match windows::show_primary_window(app) {
                // Target the raised window — a broadcast
                // would open a compose in every profile's
                // shell (#535).  A freshly created window
                // has no listeners yet; the user still
                // lands in the shell and can compose from
                // there.
                Ok(raised) if !raised.created => {
                    if let Err(e) = app.emit_to(raised.window.label(), "open-compose", ()) {
                        tracing::warn!("failed to emit open-compose: {e}");
                    }
                }
                Ok(_) => {}
                Err(e) => tracing::warn!("tray compose open failed: {e}"),
            },
            "quit" => farewell::quit(app),
            other => tracing::debug!("unknown tray menu id: {other}"),
        })
        .on_tray_icon_event(|tray, event| {
            // Single left-click (button up) opens the window.
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
                && let Err(e) = windows::show_primary_window(tray.app_handle())
            {
                tracing::warn!("tray left-click show failed: {e}");
            }
        })
        .build(app)?;
    Ok(())
}
