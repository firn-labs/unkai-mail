//! Local mail archives and bringing mail in from files (#658).
//!
//! Mirrors `ui/src/lib/api/archives.ts`.  Nothing here knows a file
//! format: `unkai_archive` recognises the file and hands out standard
//! mail, so a new format needs no change in this module.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use unkai_archive::{
    ArchiveError, ArchiveFolder, ArchiveFormat, ArchiveItem, ArchiveReader, ArchivedMail, FolderId,
    ItemKind,
};
use unkai_core::UnkaiError;
use unkai_core::models::{Account, Folder};
use unkai_store::{ArchiveStore, CompleteMessage, NewArchive};

use crate::notify::{MailImportProgress, UiNotifier};
use crate::state::AppContext;

/// Separates the levels of a folder path, like on most IMAP servers.
const DELIMITER: &str = "/";

/// Messages are written in batches of at most this many …
const BATCH_MESSAGES: usize = 250;
/// … or this many bytes, so big attachments can't pile up in memory.
const BATCH_BYTES: usize = 32 * 1024 * 1024;

/// How often the progress bar moves.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

// ── Archives ────────────────────────────────────────────────────

pub async fn list_archives(archives: &ArchiveStore) -> Result<Vec<Account>, UnkaiError> {
    let archives = archives.clone();
    blocking(move || archives.list()).await
}

pub async fn rename_archive(
    account_id: String,
    name: String,
    archives: &ArchiveStore,
) -> Result<(), UnkaiError> {
    let archives = archives.clone();
    blocking(move || archives.rename(&account_id, &name)).await
}

pub async fn remove_archive(account_id: String, archives: &ArchiveStore) -> Result<(), UnkaiError> {
    let archives = archives.clone();
    blocking(move || archives.remove(&account_id)).await
}

// ── Looking into a file ─────────────────────────────────────────

/// Extensions for the "open file" dialog.
pub fn mail_file_extensions() -> Vec<&'static str> {
    ArchiveFormat::ALL
        .iter()
        .flat_map(|format| format.extensions())
        .copied()
        .collect()
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MailFileContents {
    pub format: ArchiveFormat,
    /// Name stored inside the file, if any.
    pub title: Option<String>,
    pub size: u64,
    pub folders: Vec<MailFileFolder>,
    /// Folders that are there but can't be read.
    pub unreadable_folders: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MailFileFolder {
    pub id: FolderId,
    pub parent: Option<FolderId>,
    pub name: String,
    pub kind: ItemKind,
    pub item_count: u32,
}

/// What is in this file?  Reads the folder list only, so it is quick
/// even for a huge file.
pub async fn inspect_mail_file(path: String) -> Result<MailFileContents, UnkaiError> {
    blocking(move || {
        let path = Path::new(&path);
        let reader = unkai_archive::open(path).map_err(file_error)?;
        Ok(MailFileContents {
            format: reader.format(),
            title: reader.title().map(str::to_string),
            size: std::fs::metadata(path).map_or(0, |m| m.len()),
            unreadable_folders: reader.unreadable_folders(),
            folders: reader
                .folders()
                .iter()
                .map(|f| MailFileFolder {
                    id: f.id,
                    parent: f.parent,
                    name: f.name.clone(),
                    kind: f.kind,
                    item_count: f.item_count,
                })
                .collect(),
        })
    })
    .await
}

// ── Importing ───────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailImportRequest {
    /// Chosen by the caller, so it can match progress events and cancel.
    pub import_id: String,
    pub path: PathBuf,
    /// Folders to copy, by the IDs `inspect_mail_file` returned.
    /// Subfolders are only included if listed.
    pub folders: HashSet<FolderId>,
    /// Name of the new archive.
    pub archive_name: String,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MailImportReport {
    /// The finished archive.
    pub archive: Option<Account>,
    pub imported: u32,
    /// Contacts, appointments and other items that aren't mail.
    pub skipped: u32,
    /// Messages and folders that couldn't be read.
    pub failed: u32,
    /// Attachments the file mentions but doesn't contain.
    pub missing_attachments: u32,
}

/// Running imports, so they can be cancelled.
#[derive(Default)]
pub struct ImportJobs {
    running: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

impl ImportJobs {
    /// `false` if no such import is running.
    pub fn cancel(&self, import_id: &str) -> bool {
        let running = self.running.lock().expect("import jobs lock poisoned");
        running
            .get(import_id)
            .map(|c| c.store(true, Ordering::Relaxed))
            .is_some()
    }

    /// Stop everything and wait until the files are closed.
    pub async fn shutdown(&self) {
        for _ in 0..200 {
            {
                let running = self.running.lock().expect("import jobs lock poisoned");
                if running.is_empty() {
                    return;
                }
                running
                    .values()
                    .for_each(|c| c.store(true, Ordering::Relaxed));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        tracing::warn!("an import didn't stop in time");
    }

    fn start(self: &Arc<Self>, id: &str) -> Result<ImportJob, UnkaiError> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let mut running = self.running.lock().expect("import jobs lock poisoned");
        if running.contains_key(id) {
            return Err(UnkaiError::Other("This import is already running".into()));
        }
        running.insert(id.to_string(), cancelled.clone());
        Ok(ImportJob {
            jobs: self.clone(),
            id: id.to_string(),
            cancelled,
        })
    }
}

/// Keeps an import listed while it runs.
struct ImportJob {
    jobs: Arc<ImportJobs>,
    id: String,
    cancelled: Arc<AtomicBool>,
}

impl ImportJob {
    fn check(&self) -> Result<(), UnkaiError> {
        if self.cancelled.load(Ordering::Relaxed) {
            return Err(UnkaiError::Other("The import was cancelled".into()));
        }
        Ok(())
    }
}

impl Drop for ImportJob {
    fn drop(&mut self) {
        if let Ok(mut running) = self.jobs.running.lock() {
            running.remove(&self.id);
        }
    }
}

pub fn cancel_mail_import(import_id: &str, jobs: &ImportJobs) -> bool {
    jobs.cancel(import_id)
}

/// Copy folders of a mail file into a new archive.
///
/// The file itself is only read.  If the import fails or is cancelled,
/// no archive is left behind.
pub async fn import_mail_file(
    request: MailImportRequest,
    ctx: &AppContext,
) -> Result<MailImportReport, UnkaiError> {
    let job = ctx.imports.start(&request.import_id)?;
    let archives = ctx.archives.clone();
    let ui = ctx.ui.clone();
    blocking(move || {
        let started = Instant::now();
        let reader = unkai_archive::open(&request.path).map_err(file_error)?;
        // Declared after `job`, so a failed copy is deleted before the
        // job counts as done.
        let job = job;
        let report = run_import(reader.as_ref(), &request, &archives, &job, ui.as_ref())?;
        tracing::info!(
            "imported {} message(s) in {:.1?}, {} skipped, {} failed",
            report.imported,
            started.elapsed(),
            report.skipped,
            report.failed
        );
        Ok(report)
    })
    .await
}

fn run_import(
    reader: &dyn ArchiveReader,
    request: &MailImportRequest,
    archives: &ArchiveStore,
    job: &ImportJob,
    ui: &dyn UiNotifier,
) -> Result<MailImportReport, UnkaiError> {
    let target = archives.create()?;
    let mut report = copy_mail(reader, request, &target, job, ui)?;
    target.cache().recount_unread(target.id())?;
    report.archive = Some(target.finish(&request.archive_name)?);
    Ok(report)
}

fn copy_mail(
    reader: &dyn ArchiveReader,
    request: &MailImportRequest,
    target: &NewArchive,
    job: &ImportJob,
    ui: &dyn UiNotifier,
) -> Result<MailImportReport, UnkaiError> {
    let paths = folder_paths(reader.folders(), &request.folders);
    let folders: Vec<Folder> = reader
        .folders()
        .iter()
        .filter_map(|f| paths.get(&f.id).map(|path| (f, path)))
        .map(|(folder, path)| Folder {
            name: path.clone(),
            delimiter: Some(DELIMITER.into()),
            attributes: special_use(folder)
                .map(|attribute| attribute.to_string())
                .into_iter()
                .collect(),
            unread_count: Some(0),
        })
        .collect();
    target.cache().upsert_folders(target.id(), &folders)?;

    let chosen = || {
        reader
            .folders()
            .iter()
            .filter(|f| request.folders.contains(&f.id))
    };
    let mut progress = Progress {
        payload: MailImportProgress {
            import_id: request.import_id.clone(),
            folder: String::new(),
            done: 0,
            total: chosen().map(|f| f.item_count).sum(),
        },
        shown: None,
        ui,
    };
    let mut report = MailImportReport::default();
    for folder in chosen() {
        progress.payload.folder.clone_from(&folder.name);
        let items = match reader.items(folder.id) {
            Ok(items) => items,
            Err(e) => {
                tracing::warn!("import: a folder can't be read: {e}");
                report.failed += folder.item_count.max(1);
                continue;
            }
        };
        let mut uids = UidSequence::default();
        let mut batch = Vec::new();
        let mut batch_bytes = 0;
        for item in items {
            job.check()?;
            match item {
                Ok(ArchiveItem::Mail(mail)) => {
                    report.missing_attachments += mail.missing_attachments.len() as u32;
                    match complete_message(*mail, target.id(), &paths[&folder.id], &mut uids) {
                        Ok(message) => {
                            batch_bytes += message.raw.len();
                            batch.push(message);
                        }
                        Err(e) => {
                            tracing::warn!("import: a message can't be parsed: {e}");
                            report.failed += 1;
                        }
                    }
                }
                Ok(ArchiveItem::Unconverted(_)) => report.skipped += 1,
                Err(e) => {
                    tracing::warn!("import: an item can't be read: {e}");
                    report.failed += 1;
                }
            }
            if batch.len() >= BATCH_MESSAGES || batch_bytes >= BATCH_BYTES {
                target.cache().insert_complete_messages(&batch)?;
                report.imported += batch.len() as u32;
                batch.clear();
                batch_bytes = 0;
            }
            progress.step();
        }
        target.cache().insert_complete_messages(&batch)?;
        report.imported += batch.len() as u32;
    }
    job.check()?;
    Ok(report)
}

struct Progress<'a> {
    payload: MailImportProgress,
    shown: Option<Instant>,
    ui: &'a dyn UiNotifier,
}

impl Progress<'_> {
    fn step(&mut self) {
        self.payload.done += 1;
        // The counts stored in a file can be too low.
        self.payload.total = self.payload.total.max(self.payload.done);
        if self
            .shown
            .is_none_or(|at| at.elapsed() >= PROGRESS_INTERVAL)
        {
            self.ui.mail_import_progress(&self.payload);
            self.shown = Some(Instant::now());
        }
    }
}

fn complete_message(
    mail: ArchivedMail,
    account_id: &str,
    folder: &str,
    uids: &mut UidSequence,
) -> Result<CompleteMessage, UnkaiError> {
    let before_parsing = Utc::now();
    let mut email = unkai_imap::parse_stored_message(&mail.raw, account_id, folder, 0)?;
    // The parser answers "now" for a message without a date.  In an
    // archive that would put it on top forever.
    let date = mail
        .date
        .or_else(|| (email.date < before_parsing).then_some(email.date));
    let uid = uids.next(date);
    email.id = format!("{folder}:{uid}");
    email.date = date.unwrap_or(DateTime::UNIX_EPOCH);
    email.is_read = mail.is_read;
    email.is_starred = mail.is_flagged;
    Ok(CompleteMessage {
        email,
        uid,
        is_answered: mail.is_answered,
        raw: mail.raw,
    })
}

/// Hands out the UIDs inside one folder.
///
/// The mail list pages through a folder by UID and expects newer mail
/// to have higher ones.  Files store mail in any order, so the UID is
/// the date in seconds, or the next free number after it.
#[derive(Default)]
struct UidSequence {
    used: HashSet<u32>,
    /// Where to continue looking after a collision.
    next_free: HashMap<u32, u32>,
}

impl UidSequence {
    fn next(&mut self, date: Option<DateTime<Utc>>) -> u32 {
        let wanted = date.map_or(1, |d| d.timestamp().clamp(1, u32::MAX as i64 / 2) as u32);
        let mut uid = self.next_free.get(&wanted).copied().unwrap_or(wanted);
        while !self.used.insert(uid) {
            uid += 1;
        }
        self.next_free.insert(wanted, uid + 1);
        uid
    }
}

/// Full paths of the chosen folders and of everything above them.
fn folder_paths(
    folders: &[ArchiveFolder],
    chosen: &HashSet<FolderId>,
) -> HashMap<FolderId, String> {
    // Parents come first, so walking backwards sees children first.
    let mut needed = chosen.clone();
    for folder in folders.iter().rev() {
        if needed.contains(&folder.id) {
            needed.extend(folder.parent);
        }
    }
    let mut paths = HashMap::new();
    let mut taken = HashSet::new();
    for folder in folders.iter().filter(|f| needed.contains(&f.id)) {
        let name = folder_name(&folder.name);
        let path = match folder.parent.and_then(|id| paths.get(&id)) {
            Some(parent) => format!("{parent}{DELIMITER}{name}"),
            None => name,
        };
        // Two folders with one name would end up merged.
        let path = std::iter::once(path.clone())
            .chain((2..).map(|n| format!("{path} ({n})")))
            .find(|path| taken.insert(path.to_lowercase()))
            .expect("the numbers never run out");
        paths.insert(folder.id, path);
    }
    paths
}

/// The standard folders of a mailbox, so they get their usual icon and
/// place in the list.  Files don't mark them, so the names decide, and
/// only at the top level.
fn special_use(folder: &ArchiveFolder) -> Option<&'static str> {
    const NAMES: &[(&str, &[&str])] = &[
        ("\\Inbox", &["inbox", "posteingang"]),
        ("\\Drafts", &["drafts", "entwürfe"]),
        (
            "\\Sent",
            &["sent items", "sent", "gesendete elemente", "gesendet"],
        ),
        (
            "\\Trash",
            &["deleted items", "trash", "gelöschte elemente", "papierkorb"],
        ),
        (
            "\\Junk",
            &["junk email", "junk e-mail", "spam", "junk-e-mail"],
        ),
    ];
    if folder.parent.is_some() {
        return None;
    }
    let name = folder.name.trim().to_lowercase();
    NAMES
        .iter()
        .find(|(_, names)| names.contains(&name.as_str()))
        .map(|(attribute, _)| *attribute)
}

/// Outlook allows any character in a folder name, so a slash is
/// replaced by one that looks the same but doesn't split the path.
fn folder_name(name: &str) -> String {
    let name = name.replace(DELIMITER, "\u{2215}");
    match name.trim() {
        "" => "?".into(),
        name => name.into(),
    }
}

fn file_error(e: ArchiveError) -> UnkaiError {
    UnkaiError::Other(e.to_string())
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, UnkaiError> + Send + 'static,
) -> Result<T, UnkaiError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| UnkaiError::Other(format!("The task failed: {e}")))?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(secs: i64) -> Option<DateTime<Utc>> {
        DateTime::from_timestamp(secs, 0)
    }

    fn folder(id: u32, parent: Option<u32>, name: &str) -> ArchiveFolder {
        ArchiveFolder {
            id: FolderId(id),
            parent: parent.map(FolderId),
            name: name.into(),
            kind: ItemKind::Mail,
            item_count: 0,
        }
    }

    #[test]
    fn uids_follow_the_date_and_never_repeat() {
        let mut uids = UidSequence::default();
        assert_eq!(uids.next(at(1000)), 1000);
        assert_eq!(uids.next(at(1001)), 1001);
        assert_eq!(uids.next(at(1000)), 1002);
        assert_eq!(uids.next(at(1000)), 1003);
        assert_eq!(uids.next(at(1002)), 1004);
        // No date, before 1970, and far in the future.
        assert_eq!(uids.next(None), 1);
        assert_eq!(uids.next(at(-5)), 2);
        assert_eq!(uids.next(at(i64::from(u32::MAX) * 2)), u32::MAX / 2);
    }

    #[test]
    fn many_mails_without_a_date_stay_fast() {
        let mut uids = UidSequence::default();
        let started = Instant::now();
        for expected in 1..=200_000 {
            assert_eq!(uids.next(None), expected);
        }
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn folder_paths_keep_parents_and_stay_unique() {
        let folders = [
            folder(0, None, "Inbox"),
            folder(1, Some(0), "A/B"),
            folder(2, Some(0), "a\u{2215}b"),
            folder(3, Some(1), " "),
            folder(4, None, "Unused"),
        ];
        let chosen = HashSet::from([FolderId(2), FolderId(3)]);
        let paths = folder_paths(&folders, &chosen);
        assert_eq!(paths.len(), 4);
        assert_eq!(paths[&FolderId(0)], "Inbox");
        assert_eq!(paths[&FolderId(1)], "Inbox/A\u{2215}B");
        assert_eq!(paths[&FolderId(2)], "Inbox/a\u{2215}b (2)");
        assert_eq!(paths[&FolderId(3)], "Inbox/A\u{2215}B/?");
    }

    #[test]
    fn only_top_level_folders_are_standard_folders() {
        assert_eq!(
            special_use(&folder(0, None, "Posteingang")),
            Some("\\Inbox")
        );
        assert_eq!(special_use(&folder(1, None, "Sent Items")), Some("\\Sent"));
        assert_eq!(special_use(&folder(2, Some(0), "Inbox")), None);
        assert_eq!(special_use(&folder(3, None, "Invoices")), None);
    }

    // ── Whole imports ───────────────────────────────────────────

    /// A file with one folder per entry, holding that many mails.
    struct FakeReader {
        folders: Vec<ArchiveFolder>,
        body: String,
    }

    impl FakeReader {
        fn new(counts: &[u32], body_len: usize) -> Self {
            let mut folders: Vec<_> = (0..)
                .zip(counts)
                .map(|(id, _)| folder(id, None, &format!("Folder {id}")))
                .collect();
            for (folder, count) in folders.iter_mut().zip(counts) {
                folder.item_count = *count;
            }
            Self {
                folders,
                body: "invoice project meeting \r\n".repeat(body_len / 26),
            }
        }
    }

    impl ArchiveReader for FakeReader {
        fn format(&self) -> ArchiveFormat {
            ArchiveFormat::Pst
        }
        fn title(&self) -> Option<&str> {
            None
        }
        fn folders(&self) -> &[ArchiveFolder] {
            &self.folders
        }
        fn unreadable_folders(&self) -> usize {
            0
        }
        fn items(&self, id: FolderId) -> Result<unkai_archive::Items<'_>, ArchiveError> {
            let count = self.folders[id.0 as usize].item_count;
            Ok(Box::new((0..count).map(move |n| {
                match n {
                    3 => Err(ArchiveError::Damaged("broken".into())),
                    4 => Ok(ArchiveItem::Unconverted(ItemKind::Contact)),
                    _ => Ok(ArchiveItem::Mail(Box::new(ArchivedMail {
                        raw: format!(
                            "From: a@example.com\r\nTo: b@example.com\r\nSubject: Mail {n}\r\n\
                         Message-ID: <{id}.{n}@example.com>\r\n\r\n{}",
                            self.body,
                            id = id.0
                        )
                        .into_bytes(),
                        // Newest first, the opposite of what the UIDs need.
                        date: (n != 0).then(|| at(2_000_000 - i64::from(n))).flatten(),
                        is_read: n % 2 == 0,
                        is_flagged: n == 1,
                        is_answered: n == 2,
                        is_draft: false,
                        missing_attachments: Vec::new(),
                    }))),
                }
            })))
        }
    }

    /// Cancels the import once it has seen this many items.
    struct Watcher {
        jobs: Arc<ImportJobs>,
        cancel_after: u32,
        last: Mutex<MailImportProgress>,
    }

    impl UiNotifier for Watcher {
        fn mail_import_progress(&self, payload: &MailImportProgress) {
            if payload.done >= self.cancel_after {
                assert!(self.jobs.cancel(&payload.import_id));
            }
            *self.last.lock().unwrap() = payload.clone();
        }
        fn folder_counts_changed(&self, _: &str) {}
        fn new_mail(&self, _: &crate::notify::NewMailPayload) {}
        fn mail_flags_updated(&self, _: &crate::notify::MailFlagsUpdatedPayload) {}
        fn outbox_updated(&self, _: &crate::notify::OutboxUpdatedPayload) {}
        fn calendars_updated(&self, _: &crate::notify::CalendarsUpdatedPayload) {}
        fn event_reminder(&self, _: &crate::notify::EventReminderPayload) {}
        fn message_reminder(
            &self,
            _: &crate::notify::MessageReminderPayload,
        ) -> Result<(), UnkaiError> {
            Ok(())
        }
        fn unread_total_changed(&self, _: u32) {
            panic!("an archive must not change the badge");
        }
        fn unread_by_account_changed(&self, _: &HashMap<String, u32>) {}
        fn custom_themes_changed(&self) {}
        fn profiles_changed(&self) {}
        fn apply_logo_style(&self, _: &str) -> Result<(), UnkaiError> {
            Ok(())
        }
    }

    struct Setup {
        dir: PathBuf,
        archives: ArchiveStore,
        ui: Watcher,
    }

    impl Setup {
        fn new(cancel_after: u32) -> Self {
            // Test-only scratch space, unpredictable and without secrets.
            // nosemgrep: rust.lang.security.temp-dir.temp-dir
            let dir = std::env::temp_dir().join(format!("unkai-import-{}", uuid::Uuid::new_v4()));
            let main =
                unkai_store::Cache::open_with_key(&dir.join("cache.db"), "ab".repeat(32)).unwrap();
            Self {
                dir,
                archives: ArchiveStore::new(main),
                ui: Watcher {
                    jobs: Arc::default(),
                    cancel_after,
                    last: Mutex::default(),
                },
            }
        }

        fn import(&self, reader: &dyn ArchiveReader) -> Result<MailImportReport, UnkaiError> {
            let request = MailImportRequest {
                import_id: "one".into(),
                path: PathBuf::new(),
                folders: reader.folders().iter().map(|f| f.id).collect(),
                archive_name: "Old mail".into(),
            };
            let job = self.ui.jobs.start(&request.import_id)?;
            run_import(reader, &request, &self.archives, &job, &self.ui)
        }
    }

    impl Drop for Setup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[tokio::test]
    async fn imported_mail_works_with_the_normal_mail_commands() {
        use crate::mail;
        let setup = Setup::new(u32::MAX);
        let report = setup.import(&FakeReader::new(&[600, 10], 100)).unwrap();
        assert_eq!(
            (report.imported, report.skipped, report.failed),
            (606, 2, 2)
        );
        let progress = setup.ui.last.lock().unwrap().clone();
        assert_eq!(progress.total, 610);

        let id = report.archive.unwrap().id;
        let cache = setup.archives.open(&id).unwrap();
        let folder = || "Folder 0".to_string();
        let folders = mail::fetch_folders(id.clone(), &cache).await.unwrap();
        assert_eq!(folders.len(), 2);
        assert_eq!(folders[0].unread_count, Some(299));

        // Walk the whole folder the way the mail list does.
        let first = mail::fetch_envelopes(id.clone(), folder(), 100, &cache)
            .await
            .unwrap();
        assert_eq!(first[0].subject, "Mail 1");
        assert!(first[0].is_starred && !first[0].is_read);
        assert!(first[1].is_answered);
        let mut seen: Vec<_> = first.iter().map(|e| e.uid).collect();
        let mut before = *seen.last().unwrap();
        loop {
            let page = mail::fetch_older_envelopes(id.clone(), folder(), Some(before), 100, &cache)
                .await
                .unwrap();
            seen.extend(page.envelopes.iter().map(|e| e.uid));
            before = page.next_before_uid[&id];
            if !page.has_more {
                break;
            }
        }
        assert_eq!(seen.len(), 598);
        assert!(seen.is_sorted_by(|a, b| a > b));
        // The one without a date comes last and doesn't claim to be new.
        assert_eq!(*seen.last().unwrap(), 1);

        let uid = seen[0];
        let email = mail::fetch_message(&setup.ui, id.clone(), folder(), uid, &cache)
            .await
            .unwrap();
        assert!(email.body_text.unwrap().contains("invoice"));
        mail::set_message_read(id.clone(), folder(), uid, true, &cache, &setup.ui)
            .await
            .unwrap();
        assert_eq!(cache.get_folders(&id).unwrap()[0].unread_count, Some(298));

        mail::delete_message(id.clone(), folder(), uid, &cache, &setup.ui)
            .await
            .unwrap();
        let gone = mail::fetch_message(&setup.ui, id, folder(), uid, &cache).await;
        assert!(matches!(gone, Err(UnkaiError::MessageGone)));
    }

    #[tokio::test]
    async fn mail_and_folders_can_be_reorganised() {
        use crate::mail;
        let setup = Setup::new(u32::MAX);
        let report = setup.import(&FakeReader::new(&[10, 10], 100)).unwrap();
        let id = report.archive.unwrap().id;
        let cache = setup.archives.open(&id).unwrap();
        let uids = |folder: &str| {
            let mut uids = cache.list_envelope_uids(&id, folder).unwrap();
            uids.sort_unstable();
            uids
        };
        let unread = |folder: &str| {
            let folders = cache.get_folders(&id).unwrap();
            folders.iter().find(|f| f.name == folder)?.unread_count
        };
        let total = unread("Folder 0").unwrap();

        // Into a new subfolder, then into a folder where all of these
        // UIDs are taken.
        let sub = || "Folder 0/Sub".to_string();
        mail::create_folder(id.clone(), sub(), &cache)
            .await
            .unwrap();
        let all = uids("Folder 0");
        for (from, to) in [("Folder 0".to_string(), sub()), (sub(), "Folder 1".into())] {
            let moved = mail::move_messages(
                id.clone(),
                from.clone(),
                all.clone(),
                to.clone(),
                &cache,
                &setup.ui,
            )
            .await
            .unwrap();
            assert_eq!(moved, all);
            assert_eq!((uids(&from).len(), unread(&from)), (0, Some(0)));
        }
        assert_eq!(uids("Folder 1").len(), 2 * all.len());
        assert_eq!(unread("Folder 1"), Some(2 * total));

        // A failed move must bring the hidden rows back.
        let uid = uids("Folder 1")[0];
        let nowhere = mail::move_message(
            id.clone(),
            "Folder 1".into(),
            uid,
            "Nowhere".into(),
            &cache,
            &setup.ui,
        );
        assert!(nowhere.await.is_err());
        let listed = cache.get_envelopes(&id, "Folder 1", 100).unwrap();
        assert_eq!(listed.len(), 2 * all.len());

        mail::rename_folder(id.clone(), "Folder 1".into(), "Kept".into(), &cache)
            .await
            .unwrap();
        for uid in uids("Kept") {
            let email = mail::fetch_message(&setup.ui, id.clone(), "Kept".into(), uid, &cache)
                .await
                .unwrap();
            assert!(email.body_text.unwrap().contains("invoice"));
        }
        let cleared = mail::clear_folder(id.clone(), "Kept".into(), &cache, &setup.ui)
            .await
            .unwrap();
        assert_eq!(cleared as usize, 2 * all.len());
        mail::delete_folder(id.clone(), "Folder 0".into(), &cache)
            .await
            .unwrap();
        let left = cache.get_folders(&id).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].name, "Kept");
    }

    #[test]
    fn a_cancelled_import_leaves_no_archive() {
        let setup = Setup::new(1);
        let err = setup.import(&FakeReader::new(&[5000], 100)).unwrap_err();
        assert!(err.to_string().contains("cancelled"));
        assert!(setup.archives.list().unwrap().is_empty());
        let left = std::fs::read_dir(setup.dir.join("archives")).unwrap();
        assert_eq!(left.count(), 0);
        assert!(!setup.ui.jobs.cancel("one"), "the job must be gone");
    }

    #[tokio::test]
    async fn reads_a_real_outlook_file() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../vendor/outlook-pst/examples/submessage.pst"
        );
        let contents = inspect_mail_file(path.into()).await.unwrap();
        let expected: u32 = contents
            .folders
            .iter()
            .filter(|f| f.kind == ItemKind::Mail)
            .map(|f| f.item_count)
            .sum();
        assert!(expected > 0);
        let setup = Setup::new(u32::MAX);
        let reader = unkai_archive::open(Path::new(path)).unwrap();
        let report = setup.import(reader.as_ref()).unwrap();
        assert_eq!((report.imported, report.failed), (expected, 0));
        assert!(inspect_mail_file("missing.pst".into()).await.is_err());
    }

    #[test]
    #[ignore = "a measurement, run it with --release --nocapture"]
    fn import_speed() {
        let setup = Setup::new(u32::MAX);
        let reader = FakeReader::new(&[30_000], 8_000);
        let started = Instant::now();
        setup.import(&reader).unwrap();
        println!("30,000 mails of 8 KB in {:.1?}", started.elapsed());
    }
}
