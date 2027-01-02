//! Profile registry + one-time legacy-layout migration (#531).
//!
//! Profiles are a **filesystem dimension, not a schema dimension**:
//! each profile owns a full `cache.db` (existing schema, its own
//! SQLCipher master key) plus its settings files under
//! `profiles/<id>/` — see [`crate::paths`] for the layout.  The
//! registry file `profiles.json` is the only machine-global piece:
//! it lists the profiles, remembers usage order, and records how
//! startup should pick a profile.
//!
//! # Migration
//!
//! Installs that predate profiles keep everything flat under the
//! config root.  [`ensure_registry`] converges any such install to
//! the profile layout, and is deliberately built out of steps that
//! are each independently idempotent so a crash at *any* point
//! resumes cleanly on the next boot:
//!
//! 1. `profiles.json` is written **first** (minting the default
//!    profile's UUID).  The persisted id is what makes a re-run
//!    after a crash target the *same* profile directory instead of
//!    minting a fresh UUID and stranding half-moved files.
//! 2. Legacy files are moved with `fs::rename` (atomic on the same
//!    volume; the profile dir is inside the config root, so it
//!    always is).  Each move is "skip if the source is gone" —
//!    re-runs pick up whatever a crash left behind, including
//!    SQLite `-wal` / `-shm` sidecars.
//! 3. Stored absolute theme paths inside the moved
//!    `app_settings.json` are rewritten to the new themes dir.
//! 4. The keychain master key moves from the singleton `master-key`
//!    account to `master-key:<id>` — write-new, verify, delete-old,
//!    never delete-first (see [`crate::cache::key`]).
//!
//! Everything runs strictly **before** the DB is opened: SQLCipher
//! files must never be renamed while a pool holds them open.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tracing::{info, warn};
use unkai_core::UnkaiError;

use crate::cache::key;
use crate::json_file;
use crate::paths::ProfilePaths;

/// Schema version of `profiles.json`.  Bumped on incompatible
/// changes so a future build can migrate (or refuse) explicitly.
pub const PROFILES_SCHEMA_VERSION: u32 = 1;

/// A profile's picker icon: either a user-chosen emoji or the name
/// of one of the frontend's predefined icons (an `IconName` from
/// `ui/src/lib/Icon.svelte`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum ProfileIcon {
    Emoji(String),
    Named(String),
}

impl Default for ProfileIcon {
    fn default() -> Self {
        // "contacts" is a registered IconName today; the management
        // UI (chunk 3, #534) lets the user change it.
        ProfileIcon::Named("contacts".into())
    }
}

/// How the user tells a profile from the others: everything the
/// dialog for creating and changing one asks for.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileIdentity {
    pub name: String,
    pub icon: ProfileIcon,
    /// See [`ProfileMeta::color`].
    #[serde(default)]
    pub color: Option<String>,
}

/// One profile's registry entry.  Everything else about a profile
/// lives inside its own directory — this is only what the picker
/// and the window chrome need before the profile's DB is open.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileMeta {
    /// UUID string; doubles as the directory name under
    /// `profiles/` and the keychain suffix `master-key:<id>`.
    pub id: String,
    pub name: String,
    pub icon: ProfileIcon,
    /// What the user picked for the badge of the window icon, as
    /// `#rrggbb`.  `None` follows the accent of the theme.
    pub color: Option<String>,
    pub created_at: DateTime<Utc>,
    pub last_used_at: DateTime<Utc>,
}

impl Default for ProfileMeta {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            icon: ProfileIcon::default(),
            color: None,
            created_at: Utc::now(),
            last_used_at: Utc::now(),
        }
    }
}

impl ProfileMeta {
    /// Mint a fresh profile with a new UUID.  The management
    /// commands (#534) call this for user-created profiles.
    pub fn new(name: String, icon: ProfileIcon) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name,
            icon,
            ..Default::default()
        }
    }

    /// Take over what the user entered.  The ID and the times stay.
    pub fn set_identity(&mut self, identity: ProfileIdentity) {
        self.name = identity.name;
        self.icon = identity.icon;
        self.color = identity.color;
    }

    /// Mint the profile every install starts with — both fresh
    /// installs and migrated legacy ones.
    pub fn new_default() -> Self {
        Self::new("Default".into(), ProfileIcon::default())
    }
}

/// Which profile(s) the app opens at launch.  Chunk 1 only ever
/// resolves this to the single existing profile; the startup-mode
/// picker UI lands with the window work (chunk 4, #535).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "mode", content = "id", rename_all = "snake_case")]
pub enum StartupMode {
    /// Always open this set of profiles (#552).  The first id that
    /// still exists becomes the primary window; the rest fan out to
    /// their own windows at boot.  Never persisted empty —
    /// `set_startup_mode` rejects an empty list, and deletion
    /// bookkeeping falls the mode back to `LastUsed` when the last
    /// pinned profile goes away.
    Fixed(#[serde(deserialize_with = "one_or_many_ids")] Vec<String>),
    /// Open whatever was focused most recently.
    #[default]
    LastUsed,
    /// Open a window for every profile.
    All,
}

/// Pre-#552 registries persisted `Fixed` with a single id string
/// (`"id": "..."`); the multi-select startup UI made it a list.
/// Accept both shapes so existing `profiles.json` files keep
/// parsing — a load failure here would look like a lost registry.
fn one_or_many_ids<'de, D>(de: D) -> Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        One(String),
        Many(Vec<String>),
    }
    Ok(match OneOrMany::deserialize(de)? {
        OneOrMany::One(id) => vec![id],
        OneOrMany::Many(ids) => ids,
    })
}

/// The `profiles.json` registry.  `#[serde(default)]` keeps old
/// files parseable when fields are added, same resilience story as
/// `app_settings.rs`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfilesFile {
    pub version: u32,
    pub profiles: Vec<ProfileMeta>,
    pub startup: StartupMode,
    /// Profile ids, most recently used first.  Drives `LastUsed`
    /// startup and (later) the profile switcher's ordering.
    pub last_used: Vec<String>,
}

impl Default for ProfilesFile {
    fn default() -> Self {
        Self {
            version: PROFILES_SCHEMA_VERSION,
            profiles: Vec::new(),
            startup: StartupMode::default(),
            last_used: Vec::new(),
        }
    }
}

impl ProfilesFile {
    /// Resolve which profile a plain launch should open.  `All`
    /// mode still needs a *primary* window (tray clicks, file
    /// handlers) — that's the most recently used one, same as
    /// `LastUsed`.  Falls back to the first profile whenever the
    /// referenced id no longer exists.  `None` only for an empty
    /// registry, which [`ensure_registry`] never produces.
    pub fn startup_profile(&self) -> Option<&ProfileMeta> {
        let by_id = |id: &str| self.profiles.iter().find(|p| p.id == id);
        match &self.startup {
            StartupMode::Fixed(ids) => ids
                .iter()
                .find_map(|id| by_id(id))
                .or_else(|| self.profiles.first()),
            StartupMode::LastUsed | StartupMode::All => self
                .last_used
                .iter()
                .find_map(|id| by_id(id))
                .or_else(|| self.profiles.first()),
        }
    }
}

/// Load the registry from `path`.
pub fn load_profiles(path: &Path) -> Result<ProfilesFile, UnkaiError> {
    json_file::load(path)?.ok_or_else(|| UnkaiError::Storage("profiles.json is missing".into()))
}

/// Serialises every read-modify-write of `profiles.json` (#535).
///
/// The registry is machine-global and now has concurrent writers:
/// the profile CRUD commands, and the window-focus handler's
/// `last_used` bookkeeping.  Two overlapping load→mutate→save
/// cycles would silently lose whichever wrote first — e.g. an
/// alt-tab-driven focus write clobbering a profile the user just
/// created.  Process-wide lock, because there is exactly one
/// process (single-instance plugin).
static REGISTRY_WRITE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Run one atomic load→mutate→save cycle against the registry.
/// All writers that first read the current file MUST go through
/// this (a blind `save_profiles` of independently-held state is
/// exactly the lost-update hazard the lock exists for).
pub fn update_registry<R>(
    paths: &ProfilePaths,
    f: impl FnOnce(&mut ProfilesFile) -> Result<R, UnkaiError>,
) -> Result<R, UnkaiError> {
    let _guard = REGISTRY_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut file = load_profiles(&paths.profiles_json())?;
    let result = f(&mut file)?;
    save_profiles(&paths.profiles_json(), &file)?;
    Ok(result)
}

/// Persist the registry to `path`, creating the parent dir if
/// needed.
pub fn save_profiles(path: &Path, file: &ProfilesFile) -> Result<(), UnkaiError> {
    json_file::save(path, file)
}

/// Load-or-create the registry and converge the install to the
/// profile layout.  Runs on every boot, strictly before any
/// profile's DB is opened; both an already-migrated install and a
/// fresh one no-op past the migration steps.
pub fn ensure_registry(paths: &ProfilePaths) -> Result<ProfilesFile, UnkaiError> {
    let registry = ensure_registry_files(paths)?;
    // Keychain last, and fatally: if the master key can't reach its
    // per-profile entry, opening the migrated DB would mint a fresh
    // key, fail to decrypt, and trip the wipe-and-recreate path —
    // refusing to boot is strictly safer.
    key::migrate_legacy_master_key(&registry.profiles[0].id)?;
    Ok(registry)
}

/// The filesystem half of [`ensure_registry`]: registry creation
/// plus the legacy file moves, with no keychain access.  Split out
/// so the migration unit tests below can run against a temp dir
/// without ever touching the developer's real OS keychain.
fn ensure_registry_files(paths: &ProfilePaths) -> Result<ProfilesFile, UnkaiError> {
    let reg_path = paths.profiles_json();
    let mut registry = if reg_path.exists() {
        load_profiles(&reg_path)?
    } else {
        ProfilesFile::default()
    };

    let mut dirty = !reg_path.exists();
    if registry.profiles.is_empty() {
        info!("Profile registry has no profiles — creating the default profile");
        registry.profiles.push(ProfileMeta::new_default());
        dirty = true;
    }

    // Legacy files always migrate into the FIRST profile: chunk 1
    // only ever has one, and on a crash-resumed run the first
    // profile is by construction the one the aborted migration
    // was targeting.
    let target_id = registry.profiles[0].id.clone();

    // Persist before moving anything — see the module docs for why
    // the id must hit disk first.
    if dirty {
        save_profiles(&reg_path, &registry)?;
    }

    let moved = migrate_legacy_files(paths, &target_id)?;
    if moved {
        info!("Migrated legacy flat storage layout into profile {target_id}");
    }
    // Theme paths are rewritten unconditionally (not just when a
    // move happened this run): a crash between the move and the
    // rewrite would otherwise leave stale absolute paths behind
    // forever.  A no-op when nothing points at the legacy dir.
    if let Err(e) = rewrite_theme_paths(paths, &target_id) {
        // Not worth failing boot over — a stale path only means a
        // custom theme doesn't load until re-imported.
        warn!("could not rewrite custom-theme paths after migration: {e}");
    }

    Ok(registry)
}

/// The in-memory half of [`touch_last_used`]: bump `last_used_at`
/// and move the id to the front of the order, pruning ids of
/// since-deleted profiles.  Callers running against the live file
/// use this inside [`update_registry`].
pub fn touch_last_used_entry(registry: &mut ProfilesFile, profile_id: &str) {
    if let Some(p) = registry.profiles.iter_mut().find(|p| p.id == profile_id) {
        p.last_used_at = Utc::now();
    }
    let known: Vec<String> = registry.profiles.iter().map(|p| p.id.clone()).collect();
    registry
        .last_used
        .retain(|id| id != profile_id && known.contains(id));
    registry.last_used.insert(0, profile_id.to_string());
}

/// Record that `profile_id` is being used right now, persisting
/// the caller's already-loaded registry.  Only for boot, where the
/// registry was just loaded single-threadedly; runtime callers go
/// through [`update_registry`] + [`touch_last_used_entry`].
pub fn touch_last_used(
    paths: &ProfilePaths,
    registry: &mut ProfilesFile,
    profile_id: &str,
) -> Result<(), UnkaiError> {
    touch_last_used_entry(registry, profile_id);
    save_profiles(&paths.profiles_json(), registry)
}

/// Move every legacy flat-layout file into the profile's
/// directory.  Returns whether anything was moved.  Individual
/// moves skip a missing source (already migrated / fresh install /
/// crash-resumed run) and refuse to clobber an existing target.
fn migrate_legacy_files(paths: &ProfilePaths, profile_id: &str) -> Result<bool, UnkaiError> {
    let mut pairs: Vec<(PathBuf, PathBuf)> = vec![
        (paths.legacy_cache_db(), paths.cache_db(profile_id)),
        (paths.legacy_app_settings(), paths.app_settings(profile_id)),
        (
            paths.legacy_settings_sync(),
            paths.settings_sync(profile_id),
        ),
        (paths.legacy_themes_dir(), paths.themes_dir(profile_id)),
    ];
    // SQLite sidecars a crashed previous run may have left next to
    // the DB.  Must travel with it — a WAL replayed against nothing
    // (or worse, a future different DB at the old path) loses data.
    for suffix in ["-wal", "-shm"] {
        pairs.push((
            sidecar(&paths.legacy_cache_db(), suffix),
            sidecar(&paths.cache_db(profile_id), suffix),
        ));
    }

    if !pairs.iter().any(|(src, _)| src.exists()) {
        return Ok(false);
    }

    let dir = paths.profile_dir(profile_id);
    std::fs::create_dir_all(&dir)
        .map_err(|e| UnkaiError::Storage(format!("create profile dir {}: {e}", dir.display())))?;

    let mut moved = false;
    for (src, dst) in pairs {
        if !src.exists() {
            continue;
        }
        if dst.exists() {
            // Both existing means someone re-created a legacy file
            // after migration (or hand-copied one back).  Moving
            // over migrated data would destroy it — leave the
            // legacy file where it is and make the conflict loud.
            warn!(
                "legacy file {} and migrated {} both exist — leaving the legacy copy untouched",
                src.display(),
                dst.display()
            );
            continue;
        }
        std::fs::rename(&src, &dst).map_err(|e| {
            UnkaiError::Storage(format!(
                "migrate {} -> {}: {e}",
                src.display(),
                dst.display()
            ))
        })?;
        moved = true;
    }
    Ok(moved)
}

/// `AppSettings.custom_themes[].path` stores *absolute* paths to
/// the imported CSS files.  After the themes dir moves under the
/// profile, rewrite any stored path that still points into the
/// legacy location so the frontend keeps finding the files.
fn rewrite_theme_paths(paths: &ProfilePaths, profile_id: &str) -> Result<(), UnkaiError> {
    let file = paths.app_settings(profile_id);
    if !file.exists() {
        return Ok(());
    }
    let mut settings = crate::app_settings::load_settings(&file)?;
    let legacy_dir = paths.legacy_themes_dir();
    let new_dir = paths.themes_dir(profile_id);
    let mut changed = false;
    for theme in &mut settings.custom_themes {
        let p = PathBuf::from(&theme.path);
        if let Ok(rest) = p.strip_prefix(&legacy_dir) {
            theme.path = new_dir.join(rest).to_string_lossy().into_owned();
            changed = true;
        }
    }
    if changed {
        crate::app_settings::save_settings(&file, &settings)?;
    }
    Ok(())
}

/// `path` + `suffix` as one file name (`cache.db` → `cache.db-wal`).
fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unique temp dir removed on drop.  Deliberately built on
    /// `std::env::temp_dir()` instead of pulling in a tempdir
    /// crate — the workspace has no such dependency and the
    /// migration tests only need "a fresh dir that goes away".
    struct TempRoot(PathBuf);

    impl TempRoot {
        fn new() -> Self {
            // Test-only scratch space; the uuid segment makes the
            // path unpredictable, and nothing security-relevant
            // ever lives in it.
            // nosemgrep: rust.lang.security.temp-dir.temp-dir
            let dir = std::env::temp_dir()
                .join("unkai-profiles-test")
                .join(uuid::Uuid::new_v4().to_string());
            std::fs::create_dir_all(&dir).expect("create temp root");
            Self(dir)
        }
        fn paths(&self) -> ProfilePaths {
            ProfilePaths::at_root(self.0.clone())
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write(path: &Path, contents: &str) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("mkdir");
        }
        std::fs::write(path, contents).expect("write fixture");
    }

    #[test]
    fn fresh_install_creates_one_default_profile() {
        let tmp = TempRoot::new();
        let paths = tmp.paths();

        let registry = ensure_registry_files(&paths).expect("ensure");
        assert_eq!(registry.profiles.len(), 1);
        assert_eq!(registry.profiles[0].name, "Default");
        assert!(paths.profiles_json().exists());
        // Fresh install: no legacy files, so no profile dir yet —
        // the cache opener creates it lazily.
        assert!(!paths.profile_dir(&registry.profiles[0].id).exists());

        // Second boot resolves to the same profile.
        let again = ensure_registry_files(&paths).expect("ensure again");
        assert_eq!(again.profiles.len(), 1);
        assert_eq!(again.profiles[0].id, registry.profiles[0].id);
    }

    #[test]
    fn legacy_layout_migrates_into_profile_dir() {
        let tmp = TempRoot::new();
        let paths = tmp.paths();
        write(&paths.legacy_cache_db(), "db-bytes");
        write(&sidecar(&paths.legacy_cache_db(), "-wal"), "wal-bytes");
        write(&sidecar(&paths.legacy_cache_db(), "-shm"), "shm-bytes");
        write(&paths.legacy_app_settings(), "{}");
        write(&paths.legacy_settings_sync(), "{}");
        write(&paths.legacy_themes_dir().join("storm.css"), "css");

        let registry = ensure_registry_files(&paths).expect("ensure");
        let id = &registry.profiles[0].id;

        assert!(paths.cache_db(id).exists());
        assert!(sidecar(&paths.cache_db(id), "-wal").exists());
        assert!(sidecar(&paths.cache_db(id), "-shm").exists());
        assert!(paths.app_settings(id).exists());
        assert!(paths.settings_sync(id).exists());
        assert!(paths.themes_dir(id).join("storm.css").exists());

        assert!(!paths.legacy_cache_db().exists());
        assert!(!paths.legacy_app_settings().exists());
        assert!(!paths.legacy_settings_sync().exists());
        assert!(!paths.legacy_themes_dir().exists());
    }

    #[test]
    fn migration_is_idempotent() {
        let tmp = TempRoot::new();
        let paths = tmp.paths();
        write(&paths.legacy_cache_db(), "db-bytes");

        let first = ensure_registry_files(&paths).expect("first run");
        let second = ensure_registry_files(&paths).expect("second run");

        assert_eq!(first.profiles[0].id, second.profiles[0].id);
        assert_eq!(second.profiles.len(), 1);
        let db = std::fs::read_to_string(paths.cache_db(&second.profiles[0].id)).expect("read db");
        assert_eq!(db, "db-bytes");
    }

    #[test]
    fn crash_between_registry_write_and_move_resumes_same_profile() {
        let tmp = TempRoot::new();
        let paths = tmp.paths();
        // Simulate: first run wrote profiles.json, crashed before
        // moving anything.
        let seeded = ensure_registry_files(&paths).expect("seed registry");
        let id = seeded.profiles[0].id.clone();
        // Legacy files "appear" (they were there all along, the
        // crash just never moved them).
        write(&paths.legacy_cache_db(), "db-bytes");
        write(&sidecar(&paths.legacy_cache_db(), "-wal"), "wal-bytes");

        let resumed = ensure_registry_files(&paths).expect("resume");
        assert_eq!(resumed.profiles[0].id, id);
        assert!(paths.cache_db(&id).exists());
        assert!(sidecar(&paths.cache_db(&id), "-wal").exists());
        assert!(!paths.legacy_cache_db().exists());
    }

    #[test]
    fn migration_never_clobbers_existing_profile_files() {
        let tmp = TempRoot::new();
        let paths = tmp.paths();
        let seeded = ensure_registry_files(&paths).expect("seed");
        let id = seeded.profiles[0].id.clone();
        write(&paths.cache_db(&id), "migrated-db");
        write(&paths.legacy_cache_db(), "stray-legacy-db");

        ensure_registry_files(&paths).expect("re-run");
        let kept = std::fs::read_to_string(paths.cache_db(&id)).expect("read");
        assert_eq!(kept, "migrated-db");
        // The stray legacy file is left in place for the user to
        // inspect, not silently destroyed.
        assert!(paths.legacy_cache_db().exists());
    }

    #[test]
    fn theme_paths_are_rewritten_to_the_profile_dir() {
        let tmp = TempRoot::new();
        let paths = tmp.paths();
        let legacy_css = paths.legacy_themes_dir().join("storm.css");
        write(&legacy_css, "css");
        let settings_json = format!(
            r#"{{ "custom_themes": [ {{ "id": "storm", "label": "Storm",
                 "description": "Imported theme", "path": {} }} ] }}"#,
            serde_json::to_string(&legacy_css.to_string_lossy()).unwrap()
        );
        write(&paths.legacy_app_settings(), &settings_json);

        let registry = ensure_registry_files(&paths).expect("ensure");
        let id = &registry.profiles[0].id;
        let migrated =
            crate::app_settings::load_settings(&paths.app_settings(id)).expect("load settings");
        assert_eq!(migrated.custom_themes.len(), 1);
        let rewritten = PathBuf::from(&migrated.custom_themes[0].path);
        assert_eq!(rewritten, paths.themes_dir(id).join("storm.css"));
        assert!(rewritten.exists());
    }

    #[test]
    fn startup_profile_resolution() {
        let a = ProfileMeta {
            id: "a".into(),
            ..ProfileMeta::new_default()
        };
        let b = ProfileMeta {
            id: "b".into(),
            ..ProfileMeta::new_default()
        };
        let mut reg = ProfilesFile {
            profiles: vec![a, b],
            last_used: vec!["b".into(), "a".into()],
            ..Default::default()
        };
        assert_eq!(reg.startup_profile().unwrap().id, "b");

        reg.startup = StartupMode::Fixed(vec!["a".into()]);
        assert_eq!(reg.startup_profile().unwrap().id, "a");

        // Multi-id Fixed (#552): the first still-existing id is the
        // primary — dangling entries are skipped.
        reg.startup = StartupMode::Fixed(vec!["gone".into(), "b".into(), "a".into()]);
        assert_eq!(reg.startup_profile().unwrap().id, "b");

        // Only dangling fixed ids falls back to the first profile.
        reg.startup = StartupMode::Fixed(vec!["gone".into()]);
        assert_eq!(reg.startup_profile().unwrap().id, "a");

        // Dangling last-used entries are skipped.
        reg.startup = StartupMode::LastUsed;
        reg.last_used = vec!["gone".into(), "a".into()];
        assert_eq!(reg.startup_profile().unwrap().id, "a");
    }

    #[test]
    fn registry_roundtrips_and_tolerates_missing_fields() {
        let parsed: ProfilesFile =
            serde_json::from_str(r#"{ "version": 1, "profiles": [] }"#).expect("parse partial");
        assert_eq!(parsed.startup, StartupMode::LastUsed);
        assert!(parsed.last_used.is_empty());

        let full = ProfilesFile {
            profiles: vec![ProfileMeta::new_default()],
            startup: StartupMode::Fixed(vec!["x".into(), "y".into()]),
            last_used: vec!["x".into()],
            ..Default::default()
        };
        let json = serde_json::to_string(&full).expect("serialise");
        let back: ProfilesFile = serde_json::from_str(&json).expect("reparse");
        assert_eq!(
            back.startup,
            StartupMode::Fixed(vec!["x".into(), "y".into()])
        );
        assert_eq!(back.profiles.len(), 1);
    }

    #[test]
    fn startup_mode_parses_legacy_single_id_fixed() {
        // Pre-#552 files persisted `Fixed` as one id string.
        let parsed: ProfilesFile = serde_json::from_str(
            r#"{ "version": 1, "profiles": [], "startup": { "mode": "fixed", "id": "x" } }"#,
        )
        .expect("parse legacy fixed");
        assert_eq!(parsed.startup, StartupMode::Fixed(vec!["x".into()]));
    }
}
