//! Application state, free of any Tauri `State<T>` wrapper (#476).
//!
//! Since #533 the per-profile pieces ([`AppContext`] and the types it
//! bundles) live inside the desktop shell's `ProfileRegistry`, one
//! set per profile, resolved per window — only genuinely
//! machine-global state (the system-font cache) is still handed to
//! `Builder::manage` directly.  Nothing here knows either way.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use chrono::{DateTime, Utc};
use tokio::sync::RwLock;
use unkai_core::models::AppSettings;
use unkai_core::{UnkaiError, archive_id};
use unkai_store::{ArchiveStore, Cache, SharedCache};

use crate::archives::ImportJobs;
use crate::notify::UiNotifier;

/// Everything a long-running background task needs.
///
/// Commands mostly take `&Cache` directly — threading a whole context
/// through 156 cache-only functions would be noise.  The loops and the
/// handful of commands that both read state *and* talk back to the UI
/// take this instead.
///
/// One `AppContext` exists per **profile** (#533): the cache, the
/// settings, the reminder bookkeeping, and the notifier are all
/// scoped to `profile`, so two profiles hosted by the same process
/// never share any of it.
#[derive(Clone)]
pub struct AppContext {
    pub cache: Cache,
    /// The profile's local mail archives (#658), each with a database
    /// of its own.
    pub archives: ArchiveStore,
    pub imports: Arc<ImportJobs>,
    /// The machine-level shared cache (#532).  The one deliberately
    /// profile-crossing member: every profile context carries a
    /// clone of the same process-wide handle, because the data
    /// behind it (the URLhaus snapshot) is machine-scoped by
    /// definition.  Threaded explicitly like everything else — no
    /// globals.
    pub shared: SharedCache,
    pub settings: SharedSettings,
    /// Fire-once bookkeeping for due event reminders.
    pub reminders: Arc<EventReminderState>,
    pub ui: Arc<dyn UiNotifier>,
    /// Which profile this context belongs to (id + storage layout).
    pub profile: Arc<ProfileInfo>,
}

impl AppContext {
    /// The database that holds an account's mail: the main cache, or an
    /// archive's own.  Use it for every command that works on the mail
    /// of one account; only then does it work for archives too.
    pub fn cache_for(&self, account_id: &str) -> Result<Cache, UnkaiError> {
        if archive_id::is_archive(account_id) {
            self.archives.open(account_id)
        } else {
            Ok(self.cache.clone())
        }
    }
}

/// Shared, mutable app preferences. Held as Tauri managed state so the
/// background loop can snapshot under a read lock on every tick while
/// `update_app_settings` swaps in a new value under the write lock.
pub type SharedSettings = Arc<RwLock<AppSettings>>;

/// A profile's identity plus its storage layout (#531/#533): the
/// id that keys the keychain entries and the [`ProfilePaths`]
/// resolver for its on-disk files.  Carried inside [`AppContext`]
/// so every command and loop knows which profile it acts on
/// without reaching for process globals.
pub struct ProfileInfo {
    pub id: String,
    pub paths: unkai_store::ProfilePaths,
}

impl ProfileInfo {
    /// This profile's `app_settings.json`.
    pub fn app_settings_file(&self) -> std::path::PathBuf {
        self.paths.app_settings(&self.id)
    }

    /// This profile's `settings_sync.json`.
    pub fn settings_sync_file(&self) -> std::path::PathBuf {
        self.paths.settings_sync(&self.id)
    }

    /// This profile's user-imported themes directory.
    pub fn themes_dir(&self) -> std::path::PathBuf {
        self.paths.themes_dir(&self.id)
    }
}

/// What the user and the scanner decided about event reminders.
///
/// The keys name one occurrence of an event, see `occurrence_key`.  Lives
/// in memory only: after a restart a reminder can come again, but only
/// within the short time around its moment.
#[derive(Default)]
pub struct EventReminderState(Mutex<HashMap<String, OccurrenceState>>);

#[derive(Default)]
struct OccurrenceState {
    /// Lead times in minutes that have already fired.
    fired: HashSet<i32>,
    /// No more reminders, for example because the user joined early.
    dismissed: bool,
    /// Nothing until then, then one reminder.
    snoozed_until: Option<DateTime<Utc>>,
}

/// What the scanner should do with an occurrence.
#[derive(Debug, PartialEq, Eq)]
pub enum ReminderTurn {
    Silent,
    SnoozeOver,
    Normal,
}

impl EventReminderState {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, OccurrenceState>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn dismiss(&self, key: String) {
        self.lock().entry(key).or_default().dismissed = true;
    }

    pub fn snooze(&self, key: String, until: DateTime<Utc>) {
        self.lock().entry(key).or_default().snoozed_until = Some(until);
    }

    /// Whose turn it is.  Ends a snooze that is over.
    pub fn check(&self, key: &str, now: DateTime<Utc>) -> ReminderTurn {
        let mut all = self.lock();
        let Some(state) = all.get_mut(key) else {
            return ReminderTurn::Normal;
        };
        match state.snoozed_until {
            _ if state.dismissed => ReminderTurn::Silent,
            Some(until) if now < until => ReminderTurn::Silent,
            Some(_) => {
                state.snoozed_until = None;
                ReminderTurn::SnoozeOver
            }
            None => ReminderTurn::Normal,
        }
    }

    /// Whether the reminder with this lead time hasn't fired yet.
    /// Remembers that it has now.
    pub fn first_time(&self, key: &str, minutes_before: i32) -> bool {
        self.lock()
            .entry(key.to_string())
            .or_default()
            .fired
            .insert(minutes_before)
    }

    /// Forget all occurrences but these.
    pub fn retain(&self, keys: &HashSet<String>) {
        self.lock().retain(|key, _| keys.contains(key));
    }
}

// ── App-settings commands ──────────────────────────────────────

/// Shared cache for the user's installed font families (#142).
/// Populated once at app startup on a blocking thread so the
/// compose toolbar's font picker reads instantly — re-running
/// font-kit's catalogue walk per dropdown open was visibly
/// laggy on machines with hundreds of fonts.
pub type SystemFontsCache = Arc<RwLock<Vec<String>>>;

/// Latest `localStorage` snapshot the frontend has shared with
/// us.  The auto-sync worker reads from here so it can assemble
/// a complete bundle without an additional IPC round-trip.  `None`
/// until a window has reported one: a push without it would delete that
/// part of the backup.
pub type SharedLocalStorage = Arc<RwLock<Option<HashMap<String, String>>>>;

/// Notify channel used to wake the auto-sync worker.  Each
/// `notify_one()` call coalesces with any already-pending wakeup,
/// so a burst of settings changes still results in a single push
/// once the debounce window expires.
#[derive(Clone)]
pub struct SettingsSyncNotify(pub Arc<tokio::sync::Notify>);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_decision_counts_for_one_occurrence() {
        let state = EventReminderState::default();
        let now = Utc::now();
        state.dismiss("standup@1".into());
        assert_eq!(state.check("standup@1", now), ReminderTurn::Silent);
        assert_eq!(state.check("standup@2", now), ReminderTurn::Normal);
        assert!(state.first_time("standup@2", 15));
        assert!(!state.first_time("standup@2", 15));
        assert!(state.first_time("standup@2", 5));
    }

    #[test]
    fn a_snooze_fires_once() {
        let state = EventReminderState::default();
        let now = Utc::now();
        let later = now + chrono::Duration::minutes(5);
        state.snooze("a@1".into(), later);
        assert_eq!(state.check("a@1", now), ReminderTurn::Silent);
        assert_eq!(state.check("a@1", later), ReminderTurn::SnoozeOver);
        assert_eq!(state.check("a@1", later), ReminderTurn::Normal);
    }

    #[test]
    fn started_occurrences_are_forgotten() {
        let state = EventReminderState::default();
        state.dismiss("a@1".into());
        state.dismiss("b@1".into());
        state.retain(&HashSet::from(["b@1".to_string()]));
        assert_eq!(state.check("a@1", Utc::now()), ReminderTurn::Normal);
        assert_eq!(state.check("b@1", Utc::now()), ReminderTurn::Silent);
    }
}
