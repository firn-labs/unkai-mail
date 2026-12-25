//! A profile's local mail archives (#658).
//!
//! Each archive is a database of its own in the profile's `archives`
//! directory, with the cache's schema and encrypted with the same key.
//! That way every mail query works on an archive unchanged, online
//! accounts never see its mail, and removing one means deleting a file.
//!
//! The archive's `Account` row lives inside its own database.  It is
//! written last, so a database without one is a copy that was never
//! finished.  It can be deleted, unless it holds the state of an import
//! that goes on later.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use unkai_core::models::Account;
use unkai_core::{UnkaiError, archive_id};

use crate::cache::{CacheError, wipe_cache_files};
use crate::{Cache, account_store};

/// The archives of one profile.  Cheap to clone.
#[derive(Clone)]
pub struct ArchiveStore {
    /// The profile's main cache; supplies the key once it's unlocked.
    main: Cache,
    state: Arc<Mutex<State>>,
}

#[derive(Default)]
struct State {
    /// Opened databases by archive ID.
    open: HashMap<String, Cache>,
    /// Archives being filled right now.
    importing: HashSet<String>,
}

impl ArchiveStore {
    pub fn new(main: Cache) -> Self {
        Self {
            main,
            state: Arc::default(),
        }
    }

    /// All finished archives, by name.  Deletes leftovers of copies that
    /// were interrupted.
    pub fn list(&self) -> Result<Vec<Account>, UnkaiError> {
        let mut state = self.state();
        let mut found = Vec::new();
        for id in self.ids_on_disk()? {
            if state.importing.contains(&id) {
                continue;
            }
            match self.load(&mut state, &id) {
                Ok(Some(account)) => found.push(account),
                Ok(None) => {
                    // Not open: the file is gone in the meantime.
                    let Some(cache) = state.open.get(&id) else {
                        continue;
                    };
                    if matches!(cache.import_state(), Ok(None)) {
                        tracing::info!("deleting unfinished archive '{id}'");
                        self.delete_files(&mut state, &id);
                    }
                }
                // Could still hold the user's mail: never delete it.
                Err(e) => tracing::error!("archive '{id}' can't be opened: {e}"),
            }
        }
        found.sort_by_cached_key(|a| a.display_name.to_lowercase());
        Ok(found)
    }

    /// The database of a finished archive.
    pub fn open(&self, id: &str) -> Result<Cache, UnkaiError> {
        let mut state = self.state();
        if state.importing.contains(id) || self.load(&mut state, id)?.is_none() {
            return Err(UnkaiError::Other("This archive no longer exists".into()));
        }
        Ok(state.open[id].clone())
    }

    /// Start a new, empty archive.  It shows up once it is finished.
    pub fn create(&self) -> Result<NewArchive, UnkaiError> {
        let id = archive_id::from_uuid(&uuid::Uuid::new_v4().to_string());
        let path = self.path(&id)?;
        // Before the file exists, so `list` can't take it for a leftover.
        self.state().importing.insert(id.clone());
        match Cache::open_archive(&path, self.key()?) {
            Ok(cache) => {
                self.state().open.insert(id.clone(), cache.clone());
                Ok(NewArchive {
                    store: self.clone(),
                    id,
                    cache,
                    keep: false,
                })
            }
            Err(e) => {
                self.state().importing.remove(&id);
                Err(e.into())
            }
        }
    }

    /// Archives with an import that was interrupted: ID and the state
    /// it saved.
    pub fn interrupted(&self) -> Result<Vec<(String, String)>, UnkaiError> {
        let mut state = self.state();
        let mut found = Vec::new();
        for id in self.ids_on_disk()? {
            if state.importing.contains(&id) {
                continue;
            }
            if let Err(e) = self.load(&mut state, &id) {
                tracing::error!("archive '{id}' can't be opened: {e}");
            } else if let Some(cache) = state.open.get(&id)
                && let Some(saved) = cache.import_state()?
            {
                found.push((id, saved));
            }
        }
        Ok(found)
    }

    /// Go on with an archive from [`ArchiveStore::interrupted`].
    pub fn reopen(&self, id: &str) -> Result<NewArchive, UnkaiError> {
        let mut state = self.state();
        let finished = self.load(&mut state, id)?.is_some();
        let Some(cache) = state.open.get(id).cloned() else {
            return Err(UnkaiError::Other("This archive no longer exists".into()));
        };
        if !finished {
            state.importing.insert(id.to_string());
        }
        Ok(NewArchive {
            store: self.clone(),
            id: id.to_string(),
            cache,
            keep: finished,
        })
    }

    /// Forget an interrupted import.  A finished archive stays.
    pub fn discard_import(&self, id: &str) -> Result<(), UnkaiError> {
        let archive = self.reopen(id)?;
        Ok(archive.cache.set_import_state(None)?)
    }

    pub fn rename(&self, id: &str, name: &str) -> Result<(), UnkaiError> {
        let cache = self.open(id)?;
        let account = archive_account(&cache)?
            .ok_or_else(|| UnkaiError::Other("This archive no longer exists".into()))?;
        account_store::update_account(
            &cache,
            Account {
                display_name: checked_name(name)?,
                ..account
            },
        )
    }

    /// Delete an archive and all mail in it.
    pub fn remove(&self, id: &str) -> Result<(), UnkaiError> {
        let cache = self.open(id)?;
        if cache.import_state()?.is_some() {
            return Err(UnkaiError::Other(
                "This archive is still being copied into an account. \
                 Cancel or dismiss the import first."
                    .into(),
            ));
        }
        // Without its account row it stays gone, even if a command that
        // is still reading keeps the file from being deleted right now.
        account_store::remove_account(&cache, id)?;
        self.delete_files(&mut self.state(), id);
        Ok(())
    }

    /// Open the archive if needed and read its account row.
    fn load(&self, state: &mut State, id: &str) -> Result<Option<Account>, UnkaiError> {
        if !state.open.contains_key(id) {
            let path = self.path(id)?;
            if !path.exists() {
                return Ok(None);
            }
            let cache = Cache::open_archive(&path, self.key()?)?;
            state.open.insert(id.to_string(), cache);
        }
        archive_account(&state.open[id])
    }

    /// Best effort: what can't be deleted now is found again by `list`.
    fn delete_files(&self, state: &mut State, id: &str) {
        if let Some(cache) = state.open.remove(id) {
            cache.close();
        }
        let Ok(path) = self.path(id) else { return };
        // Windows keeps the file locked until the last query is done.
        for _ in 0..10 {
            if unlink(&path) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        tracing::warn!("archive '{id}' is still in use, deleting it later");
    }

    fn ids_on_disk(&self) -> Result<Vec<String>, UnkaiError> {
        let Some(dir) = self.main.archives_dir() else {
            return Ok(Vec::new());
        };
        Ok(databases_in(&dir)
            .map_err(|e| UnkaiError::Storage(format!("read archives directory: {e}")))?
            .iter()
            .filter_map(|path| path.file_stem()?.to_str())
            .filter(|uuid| archive_id::is_uuid(uuid))
            .map(archive_id::from_uuid)
            .collect())
    }

    fn path(&self, id: &str) -> Result<PathBuf, UnkaiError> {
        let uuid = archive_id::uuid_of(id)
            .ok_or_else(|| UnkaiError::Other(format!("'{id}' is not an archive")))?;
        let dir = self
            .main
            .archives_dir()
            .ok_or_else(|| UnkaiError::Storage("this profile has no directory".into()))?;
        Ok(dir.join(format!("{uuid}.db")))
    }

    fn key(&self) -> Result<String, UnkaiError> {
        self.main
            .master_key_hex()
            .ok_or_else(|| CacheError::Locked.into())
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("archive state lock poisoned")
    }
}

/// An archive that an import works on.  Dropping it before [`finish`]
/// or [`park`] deletes it.
///
/// [`finish`]: NewArchive::finish
/// [`park`]: NewArchive::park
pub struct NewArchive {
    store: ArchiveStore,
    id: String,
    cache: Cache,
    keep: bool,
}

impl NewArchive {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn cache(&self) -> &Cache {
        &self.cache
    }

    /// Leave it on disk for [`ArchiveStore::interrupted`] to find.
    pub fn park(mut self) {
        self.keep = true;
    }

    /// Make it an archive the user can open.  Does nothing if it
    /// already is one.
    pub fn finish(&mut self, name: &str) -> Result<Account, UnkaiError> {
        if let Some(account) = archive_account(&self.cache)? {
            return Ok(account);
        }
        let account = Account {
            id: self.id.clone(),
            display_name: checked_name(name)?,
            email: String::new(),
            imap_host: String::new(),
            imap_port: 0,
            smtp_host: String::new(),
            smtp_port: 0,
            use_jmap: false,
            jmap_url: None,
            signature: None,
            folder_icons: Vec::new(),
            folder_icon_overrides: HashMap::new(),
            trusted_certs: Vec::new(),
            emoji: None,
            sort_order: 0,
            person_name: None,
            pgp_key_fingerprint: None,
            smime_cert_fingerprint: None,
        };
        account_store::add_account(&self.cache, account.clone())?;
        self.keep = true;
        self.store.state().importing.remove(&self.id);
        Ok(account)
    }
}

impl Drop for NewArchive {
    fn drop(&mut self) {
        let mut state = self.store.state();
        if !self.keep {
            self.store.delete_files(&mut state, &self.id);
        }
        state.importing.remove(&self.id);
    }
}

fn archive_account(cache: &Cache) -> Result<Option<Account>, UnkaiError> {
    Ok(account_store::load_accounts(cache)?.into_iter().next())
}

fn checked_name(name: &str) -> Result<String, UnkaiError> {
    match name.trim() {
        "" => Err(UnkaiError::Other("The archive needs a name".into())),
        name => Ok(name.to_string()),
    }
}

/// `true` once no file of the database is left.
fn unlink(db: &Path) -> bool {
    ["", "-wal", "-shm"].iter().all(|suffix| {
        let mut file = db.as_os_str().to_owned();
        file.push(suffix);
        match std::fs::remove_file(PathBuf::from(file)) {
            Ok(()) => true,
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        }
    })
}

fn databases_in(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    Ok(entries
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "db"))
        .collect())
}

/// Overwrite and delete every archive in `dir`.
pub(crate) fn wipe_dir(dir: &Path) -> Result<(), CacheError> {
    let databases =
        databases_in(dir).map_err(|e| CacheError::Open(format!("read archives directory: {e}")))?;
    let mut result = Ok(());
    // Keep going, so one locked file doesn't save the others.
    for db in databases {
        if let Err(e) = wipe_cache_files(&db) {
            result = Err(e);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::CompleteMessage;
    use unkai_core::models::{Email, Folder};

    /// A profile directory that cleans up after itself.
    struct Profile {
        dir: PathBuf,
        store: ArchiveStore,
    }

    impl Profile {
        fn new() -> Self {
            // Test-only scratch space, unpredictable and without secrets.
            // nosemgrep: rust.lang.security.temp-dir.temp-dir
            let dir = std::env::temp_dir().join(format!("unkai-archives-{}", uuid::Uuid::new_v4()));
            let main = Cache::open_with_key(&dir.join("cache.db"), "ab".repeat(32)).unwrap();
            Self {
                dir,
                store: ArchiveStore::new(main),
            }
        }

        /// The same directory after an app restart.
        fn restarted(&self) -> ArchiveStore {
            for cache in self.store.state().open.values() {
                cache.close();
            }
            ArchiveStore::new(self.store.main.clone())
        }

        fn files(&self) -> usize {
            std::fs::read_dir(self.dir.join("archives")).map_or(0, Iterator::count)
        }
    }

    impl Drop for Profile {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn message(account: &str, uid: u32, read: bool) -> CompleteMessage {
        let email: Email = serde_json::from_value(serde_json::json!({
            "id": "", "account_id": account, "folder": "Old/2019",
            "from": "Ada <ada@example.com>", "to": ["bob@example.com"], "cc": [],
            "subject": format!("Report {uid}"), "body_text": "quarterly numbers",
            "body_html": null, "date": chrono::DateTime::from_timestamp(uid.into(), 0).unwrap(),
            "is_read": read, "is_starred": false, "has_attachments": false,
            "attachments": [], "message_id": format!("{uid}@example.com"),
        }))
        .unwrap();
        CompleteMessage {
            email,
            uid,
            is_answered: uid == 2,
            raw: format!("Subject: Report {uid}\r\n\r\nquarterly numbers").into_bytes(),
        }
    }

    fn filled(store: &ArchiveStore, name: &str) -> Account {
        let mut new = store.create().unwrap();
        let folder = Folder {
            name: "Old/2019".into(),
            delimiter: Some("/".into()),
            attributes: vec![],
            unread_count: None,
        };
        new.cache().upsert_folders(new.id(), &[folder]).unwrap();
        let messages: Vec<_> = (1..=5).map(|uid| message(new.id(), uid, uid > 3)).collect();
        new.cache().insert_complete_messages(&messages).unwrap();
        new.cache().recount_unread(new.id()).unwrap();
        new.finish(name).unwrap()
    }

    #[test]
    fn keeps_mail_across_a_restart() {
        let profile = Profile::new();
        let account = filled(&profile.store, " Old mail ");
        assert_eq!(account.display_name, "Old mail");

        let store = profile.restarted();
        let listed = store.list().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, account.id);

        let cache = store.open(&account.id).unwrap();
        let id = &account.id;
        assert_eq!(cache.get_folders(id).unwrap()[0].unread_count, Some(3));
        let newest = cache.get_envelopes(id, "Old/2019", 2).unwrap();
        assert_eq!(newest.iter().map(|e| e.uid).collect::<Vec<_>>(), [5, 4]);
        let older = cache.get_older_envelopes(id, "Old/2019", 4, 2).unwrap();
        assert_eq!(older.iter().map(|e| e.uid).collect::<Vec<_>>(), [3, 2]);
        assert!(older[1].is_answered);
        let raw = cache.get_raw_message(id, "Old/2019", 3).unwrap().unwrap();
        assert!(raw.starts_with(b"Subject: Report 3"));
        let hits = cache
            .search_emails("quarterly", &Default::default(), &Default::default())
            .unwrap();
        assert_eq!(hits.len(), 5);

        // Deleting a message takes its raw copy along.
        cache.remove_envelope(id, "Old/2019", 3).unwrap();
        assert_eq!(cache.get_raw_message(id, "Old/2019", 3).unwrap(), None);
    }

    #[test]
    fn a_batch_is_stored_completely_or_not_at_all() {
        let profile = Profile::new();
        let new = profile.store.create().unwrap();
        let batch = [1, 2, 1].map(|uid| message(new.id(), uid, true));
        assert!(new.cache().insert_complete_messages(&batch).is_err());
        let left = new.cache().get_envelopes(new.id(), "Old/2019", 9).unwrap();
        assert!(left.is_empty());
    }

    #[test]
    fn cancelled_copy_leaves_nothing_behind() {
        let profile = Profile::new();
        let new = profile.store.create().unwrap();
        assert!(profile.store.list().unwrap().is_empty());
        assert!(profile.store.open(new.id()).is_err());
        assert!(profile.files() > 0, "list must not delete a running copy");
        drop(new);
        assert_eq!(profile.files(), 0);
    }

    #[test]
    fn crashed_copy_is_cleaned_up_on_the_next_start() {
        let profile = Profile::new();
        std::mem::forget(profile.store.create().unwrap());
        assert!(profile.restarted().list().unwrap().is_empty());
        assert_eq!(profile.files(), 0);
    }

    #[test]
    fn an_interrupted_import_is_kept_until_it_is_discarded() {
        let profile = Profile::new();
        let new = profile.store.create().unwrap();
        new.cache().set_import_state(Some("one")).unwrap();
        new.cache().set_import_state(Some("two")).unwrap();
        assert!(profile.store.interrupted().unwrap().is_empty(), "it runs");
        let id = new.id().to_string();
        std::mem::forget(new);

        let store = profile.restarted();
        assert!(store.list().unwrap().is_empty());
        let expected = [(id.clone(), "two".to_string())];
        assert_eq!(store.interrupted().unwrap(), expected);
        store.reopen(&id).unwrap().park();
        assert_eq!(store.interrupted().unwrap(), expected);

        // A finished one can be read, but not removed.
        let mut archive = store.reopen(&id).unwrap();
        let account = archive.finish("Old").unwrap();
        assert_eq!(archive.finish("Again").unwrap().display_name, "Old");
        drop(archive);
        assert_eq!(store.list().unwrap()[0].id, account.id);
        assert!(store.remove(&id).is_err());
        store.discard_import(&id).unwrap();
        assert!(store.interrupted().unwrap().is_empty());
        store.remove(&id).unwrap();

        let stopover = store.create().unwrap();
        stopover.cache().set_import_state(Some("x")).unwrap();
        let id = stopover.id().to_string();
        stopover.park();
        store.discard_import(&id).unwrap();
        assert_eq!(profile.files(), 0);
    }

    #[test]
    fn an_archive_with_another_key_is_never_deleted() {
        let profile = Profile::new();
        filled(&profile.store, "Old");
        profile.restarted();
        let main =
            Cache::open_with_key(&profile.dir.join("other/cache.db"), "cd".repeat(32)).unwrap();
        std::fs::create_dir_all(profile.dir.join("other/archives")).unwrap();
        let file = &databases_in(&profile.dir.join("archives")).unwrap()[0];
        let moved = profile
            .dir
            .join("other/archives")
            .join(file.file_name().unwrap());
        std::fs::copy(file, &moved).unwrap();
        assert!(ArchiveStore::new(main).list().unwrap().is_empty());
        assert!(moved.exists());
    }

    #[test]
    fn renames_and_removes() {
        let profile = Profile::new();
        let account = filled(&profile.store, "Old");
        profile
            .store
            .rename(&account.id, "Work until 2019")
            .unwrap();
        assert!(profile.store.rename(&account.id, "  ").is_err());
        let names: Vec<_> = profile.store.list().unwrap();
        assert_eq!(names[0].display_name, "Work until 2019");

        profile.store.remove(&account.id).unwrap();
        assert!(profile.store.list().unwrap().is_empty());
        assert!(profile.store.open(&account.id).is_err());
        assert_eq!(profile.files(), 0);
    }

    #[test]
    fn wiping_the_profile_takes_the_archives_along() {
        let profile = Profile::new();
        filled(&profile.store, "Old");
        profile.restarted();
        profile.store.main.close();
        profile.store.main.wipe_on_disk().unwrap();
        assert_eq!(profile.files(), 0);
    }
}
