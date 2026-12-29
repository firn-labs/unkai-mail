//! Steps of the start that `main` runs once.

use tauri::{AppHandle, Manager};
use unkai_commands::state::SystemFontsCache;
use unkai_commands::system::{
    FontCacheFile, compute_font_fingerprint, enumerate_system_fonts, load_font_cache_file,
    save_font_cache_file,
};
use unkai_store::profiles::{ProfilesFile, StartupMode};

use crate::registry::ProfileRegistry;
use crate::windows;

/// The profiles for [`open_windows`] (#535/#552): every
/// profile beyond the primary that gets its own window at boot.
/// The resolved startup profile owns the static "main" window;
/// `All` fans out to every other profile, a multi-id `Fixed`
/// (#552) to the rest of its pinned list (ids whose profile has
/// vanished are dropped — deletion bookkeeping normally prunes
/// them, but a hand-edited registry must not break boot).
/// `LastUsed` and a single-id `Fixed` open only the primary.
pub fn other_profiles(registry: &ProfilesFile, startup_id: &str) -> Vec<String> {
    match &registry.startup {
        StartupMode::All => registry
            .profiles
            .iter()
            .map(|p| p.id.clone())
            .filter(|id| *id != startup_id)
            .collect(),
        StartupMode::Fixed(ids) => ids
            .iter()
            .filter(|id| **id != startup_id && registry.profiles.iter().any(|p| p.id == **id))
            .cloned()
            .collect(),
        StartupMode::LastUsed => Vec::new(),
    }
}

/// Warm the system-fonts cache off the main thread so
/// the first compose-toolbar font-dropdown open is
/// instant.  Two-tier strategy:
///
///   1. Compute a cheap fingerprint of the system font
///      directories (recursive dir-mtime hash).
///   2. If a JSON cache exists at the same fingerprint,
///      load it — saves font-kit's catalogue walk
///      entirely on every launch where the user hasn't
///      installed or removed a font.
///   3. Otherwise run font-kit fresh and persist the
///      result so the next launch hits the fast path.
///
/// Runs on a plain OS thread because Tauri's setup
/// callback fires before the async runtime is mounted
/// — calling tokio here would panic with "no reactor
/// running".  We park on the tokio RwLock via
/// `blocking_write`; the lock is uncontended at startup
/// so this is effectively immediate.
pub fn warm_font_cache(fonts_cache: SystemFontsCache) {
    std::thread::spawn(move || {
        let fingerprint = compute_font_fingerprint();
        if let Some(disk) = load_font_cache_file()
            && disk.fingerprint == fingerprint
            && !disk.fonts.is_empty()
        {
            let count = disk.fonts.len();
            *fonts_cache.blocking_write() = disk.fonts;
            tracing::info!("system fonts loaded from disk cache: {count} families");
            return;
        }
        let list = enumerate_system_fonts();
        let count = list.len();
        save_font_cache_file(&FontCacheFile {
            fingerprint,
            fonts: list.clone(),
        });
        *fonts_cache.blocking_write() = list;
        tracing::info!("system fonts enumerated fresh: {count} families");
    });
}

/// One window per fanned-out profile (`All` mode, or the
/// extra ids of a multi-profile `Fixed` pin).  The
/// resolved startup profile already owns the static
/// "main" window; every listed profile gets its
/// context built and a `profile-*` window created, each
/// honouring its own `start_minimized` preference and
/// none stealing focus from the startup window.
/// Spawned so boot isn't gated on N SQLCipher key
/// derivations, and the builds run on the blocking pool
/// — they're real synchronous IO.  Failures are
/// per-profile and non-fatal: one broken profile must
/// not stop the rest of the app booting.
pub fn open_windows(app: &AppHandle, fan_out_profile_ids: Vec<String>) {
    if !fan_out_profile_ids.is_empty() {
        let fan_out_app = app.clone();
        tauri::async_runtime::spawn(async move {
            for id in fan_out_profile_ids {
                let build_app = fan_out_app.clone();
                let build_id = id.clone();
                let built = tauri::async_runtime::spawn_blocking(move || {
                    windows::ensure_profile_context(&build_app, &build_id)
                })
                .await;
                match built {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => {
                        tracing::warn!("startup fan-out: profile '{id}' failed to open: {e}");
                        continue;
                    }
                    Err(e) => {
                        tracing::warn!("startup fan-out: build task for '{id}' died: {e}");
                        continue;
                    }
                }
                let show = fan_out_app
                    .state::<ProfileRegistry>()
                    .context_for(&id)
                    .and_then(|h| h.ctx.settings.try_read().map(|s| !s.start_minimized).ok())
                    .unwrap_or(true);
                if let Err(e) = windows::create_profile_window(&fan_out_app, &id, show, false) {
                    tracing::warn!("startup fan-out: profile '{id}' window failed: {e}");
                }
            }
        });
    }
}
