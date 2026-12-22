//! Local mail archives and bringing mail in from files (#658).
//!
//! Mirrors `ui/src/lib/api/archives.ts`.  Nothing here knows a file
//! format: `unkai_archive` recognises the file and hands out standard
//! mail, contacts, events, tasks and notes, so a new format needs no change in this module.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};
use unkai_archive::{
    ArchiveError, ArchiveFolder, ArchiveFormat, ArchiveItem, ArchiveReader, ArchivedMail, FolderId,
    ItemKind,
};
use unkai_backend::{BackendKind, Connector, Operation};
use unkai_core::UnkaiError;
use unkai_core::models::{Account, EmailEnvelope, Folder};
use unkai_store::cache::ImportItemKind;
use unkai_store::{ArchiveStore, Cache, CompleteMessage, NewArchive, account_store};

use crate::calendar::EventWriter;
use crate::contacts::ContactWriter;
use crate::dav_upload::{self, ItemWriter, Section};
use crate::mail_upload::{self, Connect, Source, Target, UploadReport};
use crate::notes::NoteWriter;
use crate::notify::{MailImportProgress, MailImportStage, UiNotifier};
use crate::state::AppContext;
use crate::support::load_account;
use crate::tasks::TaskWriter;

/// Separates the levels of a folder path, like on most IMAP servers.
pub(crate) const DELIMITER: &str = "/";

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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailImportRequest {
    /// Chosen by the caller, so it can match progress events and cancel.
    pub import_id: String,
    pub path: PathBuf,
    /// Folders to copy, by the IDs `inspect_mail_file` returned.
    /// Subfolders are only included if listed.
    pub folders: HashSet<FolderId>,
    /// Keep an archive with this name.
    pub archive_name: Option<String>,
    /// Copy the mail into an account.
    pub account: Option<MailImportAccount>,
    /// Add the contacts to an address book.
    #[serde(default)]
    pub contacts: Option<MailImportAddressbook>,
    /// Add the appointments to this calendar.
    #[serde(default)]
    pub calendar_id: Option<String>,
    /// Add the tasks to this list.
    #[serde(default)]
    pub task_list_id: Option<String>,
    /// Add the notes to this Nextcloud account.
    #[serde(default)]
    pub notes_account_id: Option<String>,
}

impl MailImportRequest {
    /// Is there a place for what a folder of this kind holds?
    fn wants(&self, kind: ItemKind) -> bool {
        match kind {
            ItemKind::Mail => self.archive_name.is_some() || self.account.is_some(),
            ItemKind::Contact => self.contacts.is_some(),
            ItemKind::Event => self.calendar_id.is_some(),
            ItemKind::Task => self.task_list_id.is_some(),
            ItemKind::Note => self.notes_account_id.is_some(),
            ItemKind::Other => false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailImportAddressbook {
    pub nc_id: String,
    pub url: String,
    /// Its name in the cache, which isn't the one users see.
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailImportAccount {
    pub account_id: String,
    /// The folder that gets all the mail.  `None` sorts it into the
    /// account's own folders: inbox to inbox, sent mail to sent mail.
    pub folder: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailImportReport {
    /// The finished archive, if one was wanted.
    pub archive: Option<Account>,
    /// What happened on the server, if the mail went to an account.
    pub upload: Option<UploadReport>,
    /// What happened to the contacts, if they were wanted.
    #[serde(default)]
    pub contacts: Option<UploadReport>,
    /// What happened to the appointments, if they were wanted.
    #[serde(default)]
    pub events: Option<UploadReport>,
    /// What happened to the tasks, if they were wanted.
    #[serde(default)]
    pub tasks: Option<UploadReport>,
    /// What happened to the notes, if they were wanted.
    #[serde(default)]
    pub notes: Option<UploadReport>,
    /// Messages read from the file.
    pub imported: u32,
    /// Items that don't belong in their folder, such as a deleted
    /// contact between deleted mail, and those Unkai has no place for.
    pub skipped: u32,
    /// Items and folders that couldn't be read.
    pub failed: u32,
    /// Attachments the file mentions but doesn't contain.
    pub missing_attachments: u32,
}

/// One import, as the UI sees it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MailImportJob {
    pub import_id: String,
    /// Name of the file, without its path.
    pub file_name: String,
    /// The account that gets the mail, if any.
    pub account_id: Option<String>,
    /// The user asked to stop it.
    pub cancelled: bool,
    #[serde(flatten)]
    pub status: MailImportStatus,
}

#[derive(Debug, Clone, Serialize)]
#[serde(
    tag = "state",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub enum MailImportStatus {
    /// Another import has to end first.
    Waiting,
    Running {
        progress: MailImportProgress,
    },
    Done {
        report: Box<MailImportReport>,
    },
    Failed {
        error: String,
    },
}

impl MailImportReport {
    /// Did something end early that can go on later?
    fn is_incomplete(&self) -> bool {
        let uploads = [
            &self.upload,
            &self.contacts,
            &self.events,
            &self.tasks,
            &self.notes,
        ];
        uploads.into_iter().flatten().any(|u| !u.complete)
    }
}

impl MailImportJob {
    fn has_ended(&self) -> bool {
        matches!(
            self.status,
            MailImportStatus::Done { .. } | MailImportStatus::Failed { .. }
        )
    }
}

/// The imports of a profile.  They belong to the profile and not to a
/// window, so they go on while the user does something else.  Ended ones
/// stay listed until the user has seen the result.
#[derive(Default)]
pub struct ImportJobs {
    /// In the order they were started.
    jobs: Mutex<Vec<(MailImportJob, Arc<AtomicBool>)>>,
    /// Held by the import that runs.  One at a time: two of them could
    /// put the same message into an account twice.
    turn: tokio::sync::Mutex<()>,
    /// Accounts that got old mail since the app started, and when.
    uploads: Mutex<HashMap<String, DateTime<Utc>>>,
}

impl ImportJobs {
    fn jobs(&self) -> MutexGuard<'_, Vec<(MailImportJob, Arc<AtomicBool>)>> {
        self.jobs.lock().expect("import jobs lock poisoned")
    }

    pub fn list(&self) -> Vec<MailImportJob> {
        self.jobs().iter().map(|(job, _)| job.clone()).collect()
    }

    /// `false` if no such import is waiting or running.
    pub fn cancel(&self, import_id: &str) -> bool {
        let mut jobs = self.jobs();
        let job = jobs
            .iter_mut()
            .find(|(job, _)| job.import_id == import_id && !job.has_ended());
        job.map(|(job, cancelled)| {
            job.cancelled = true;
            cancelled.store(true, Ordering::Relaxed);
        })
        .is_some()
    }

    /// Forget an import that has ended.
    pub fn dismiss(&self, import_id: &str) {
        self.jobs()
            .retain(|(job, _)| job.import_id != import_id || !job.has_ended());
    }

    /// Is any import waiting or running?
    fn is_active(&self) -> bool {
        self.jobs().iter().any(|(job, _)| !job.has_ended())
    }

    fn is_running(&self, import_id: &str) -> bool {
        self.jobs()
            .iter()
            .any(|(job, _)| job.import_id == import_id && !job.has_ended())
    }

    /// Does an import that hasn't ended copy into this account?
    pub fn is_target(&self, account_id: &str) -> bool {
        self.jobs()
            .iter()
            .any(|(job, _)| !job.has_ended() && job.account_id.as_deref() == Some(account_id))
    }

    fn mark_upload(&self, account_id: &str) {
        let mut uploads = self.uploads.lock().expect("import jobs lock poisoned");
        uploads.insert(account_id.to_string(), Utc::now());
    }

    /// Is this old mail that an import put into the account?  Nobody
    /// wants a notification for each of those.
    pub fn is_imported(&self, mail: &EmailEnvelope, account_id: &str) -> bool {
        let uploads = self.uploads.lock().expect("import jobs lock poisoned");
        uploads
            .get(account_id)
            .is_some_and(|started| mail.date < *started)
    }

    /// Stop everything and wait until the files are closed.
    pub async fn shutdown(&self) {
        for _ in 0..200 {
            if !self.is_active() {
                return;
            }
            for (_, cancelled) in self.jobs().iter() {
                cancelled.store(true, Ordering::Relaxed);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        tracing::warn!("an import didn't stop in time");
    }

    pub(crate) fn start(
        self: &Arc<Self>,
        request: &MailImportRequest,
    ) -> Result<ImportJob, UnkaiError> {
        let mut jobs = self.jobs();
        let same = |job: &MailImportJob| job.import_id == request.import_id;
        if jobs.iter().any(|(job, _)| same(job) && !job.has_ended()) {
            return Err(UnkaiError::Other("This import is already running".into()));
        }
        // The result of the attempt that is continued now.
        jobs.retain(|(job, _)| !same(job));
        let cancelled = Arc::new(AtomicBool::new(false));
        let info = MailImportJob {
            import_id: request.import_id.clone(),
            file_name: request
                .path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            account_id: request.account.as_ref().map(|a| a.account_id.clone()),
            cancelled: false,
            status: MailImportStatus::Waiting,
        };
        jobs.push((info, cancelled.clone()));
        Ok(ImportJob {
            jobs: self.clone(),
            id: request.import_id.clone(),
            cancelled,
        })
    }
}

/// The import's own handle on its entry in [`ImportJobs`].
pub(crate) struct ImportJob {
    jobs: Arc<ImportJobs>,
    id: String,
    cancelled: Arc<AtomicBool>,
}

impl ImportJob {
    pub(crate) fn check(&self) -> Result<(), UnkaiError> {
        if self.cancelled.load(Ordering::Relaxed) {
            return Err(Self::cancelled_error());
        }
        Ok(())
    }

    /// Returns once the import is cancelled.
    pub(crate) async fn cancelled(&self) {
        while !self.cancelled.load(Ordering::Relaxed) {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    pub(crate) fn cancelled_error() -> UnkaiError {
        UnkaiError::Other("The import was cancelled".into())
    }

    /// Wait until no other import runs.
    async fn turn(&self) -> Result<tokio::sync::MutexGuard<'_, ()>, UnkaiError> {
        tokio::select! {
            turn = self.jobs.turn.lock() => Ok(turn),
            () = self.cancelled() => Err(Self::cancelled_error()),
        }
    }

    fn set_status(&self, status: MailImportStatus) {
        let mut jobs = self.jobs.jobs();
        if let Some((job, _)) = jobs.iter_mut().find(|(job, _)| job.import_id == self.id) {
            job.status = status;
        }
    }

    fn end(&self, result: Result<MailImportReport, UnkaiError>) {
        match result {
            Ok(report) => self.set_status(MailImportStatus::Done {
                report: Box::new(report),
            }),
            // Nothing was kept and the user knows why.
            Err(_) if self.cancelled.load(Ordering::Relaxed) => {
                let mut jobs = self.jobs.jobs();
                jobs.retain(|(job, _)| job.import_id != self.id);
            }
            Err(e) => self.set_status(MailImportStatus::Failed {
                error: e.to_string(),
            }),
        }
    }
}

impl Drop for ImportJob {
    /// An import that crashed must not look like it's still running.
    fn drop(&mut self) {
        let Ok(mut jobs) = self.jobs.jobs.lock() else {
            return;
        };
        let job = jobs.iter_mut().find(|(job, _)| job.import_id == self.id);
        if let Some((job, _)) = job.filter(|(job, _)| !job.has_ended()) {
            job.status = MailImportStatus::Failed {
                error: "The import stopped unexpectedly".into(),
            };
        }
    }
}

pub fn list_mail_imports(jobs: &ImportJobs) -> Vec<MailImportJob> {
    jobs.list()
}

pub fn cancel_mail_import(import_id: &str, ctx: &AppContext) -> bool {
    let found = ctx.imports.cancel(import_id);
    ctx.ui.mail_imports_changed();
    found
}

/// Take an import that has ended off the list.  If its upload ended
/// early, it can't be continued after this.
pub async fn dismiss_mail_import(import_id: String, ctx: &AppContext) -> Result<(), UnkaiError> {
    if let Some((id, _)) = interrupted_import(&import_id, ctx).await? {
        let archives = ctx.archives.clone();
        blocking(move || archives.discard_import(&id)).await?;
    }
    ctx.imports.dismiss(&import_id);
    ctx.ui.mail_imports_changed();
    Ok(())
}

/// The accounts an import can copy mail into.
pub fn list_import_accounts(cache: &Cache) -> Result<Vec<Account>, UnkaiError> {
    let mut accounts = account_store::load_accounts(cache)?;
    accounts.retain(can_import_into);
    accounts.sort_by_key(|a| a.sort_order);
    Ok(accounts)
}

fn can_import_into(account: &Account) -> bool {
    let kind = BackendKind::of(account);
    kind.supports(Operation::Append) && kind.supports(Operation::CreateFolder)
}

/// What an import needs to go on after Unkai was closed.  Kept in the
/// archive it works on.
#[derive(Serialize, Deserialize)]
pub(crate) struct SavedImport {
    request: MailImportRequest,
    /// Set once the file is read completely.  Reading starts over if it
    /// was interrupted; an upload goes on.
    pub(crate) report: Option<MailImportReport>,
    /// Archive folder → UID of the last message the account got from it.
    pub(crate) uploaded: HashMap<String, u32>,
}

impl SavedImport {
    pub(crate) fn new(request: MailImportRequest) -> Self {
        Self {
            request,
            report: None,
            uploaded: HashMap::new(),
        }
    }

    pub(crate) fn save(&self, archive: &Cache) -> Result<(), UnkaiError> {
        let json = serde_json::to_string(self)
            .map_err(|e| UnkaiError::Storage(format!("save the import: {e}")))?;
        Ok(archive.set_import_state(Some(&json))?)
    }
}

/// Copy folders of a mail file: the mail into a new archive, an account,
/// or both, contacts into an address book, appointments into a calendar,
/// tasks into a task list and notes into a Nextcloud account.
///
/// Returns as soon as the import is accepted; it goes on in the
/// background, and after a restart of Unkai too.
/// `mail_imports_changed` tells when to look at [`list_mail_imports`]
/// again.
///
/// The file itself is only read.  If reading fails or is cancelled,
/// nothing is left behind.  An upload that ends early is no error: the
/// report says how far it got, and [`resume_mail_import`] continues it.
pub async fn start_mail_import(
    request: MailImportRequest,
    ctx: &AppContext,
) -> Result<(), UnkaiError> {
    let kinds = [
        ItemKind::Mail,
        ItemKind::Contact,
        ItemKind::Event,
        ItemKind::Task,
        ItemKind::Note,
    ];
    if !kinds.into_iter().any(|kind| request.wants(kind)) {
        return Err(UnkaiError::Other("The import needs a destination".into()));
    }
    // Everything that can be wrong with the destinations comes first.
    if let Some(book) = &request.contacts {
        contact_writer(book, &ctx.cache)?;
    }
    if let Some(id) = &request.calendar_id {
        EventWriter::new(id, &ctx.cache, ctx.ui.as_ref())?;
    }
    if let Some(id) = &request.task_list_id {
        TaskWriter::new(id, &ctx.cache)?;
    }
    if let Some(id) = &request.notes_account_id {
        NoteWriter::new(id, &ctx.cache)?;
    }
    let account = match &request.account {
        Some(target) => {
            let account = load_account(&ctx.cache, &target.account_id)?;
            for needed in [Operation::Append, Operation::CreateFolder] {
                BackendKind::of(&account).require(needed)?;
            }
            Connector::new(&account, &ctx.cache)?;
            Some(account)
        }
        None => None,
    };
    let (saved, archive) = in_new_archive(SavedImport::new(request), &ctx.archives).await?;
    launch(saved, archive, account, ctx)
}

/// Continue an import whose upload ended early.
pub async fn resume_mail_import(import_id: String, ctx: &AppContext) -> Result<(), UnkaiError> {
    let (id, saved) = interrupted_import(&import_id, ctx)
        .await?
        .ok_or_else(|| UnkaiError::Other("This import no longer exists".into()))?;
    resume(id, saved, ctx).await
}

/// Go on with the imports that were running when Unkai was closed.
pub async fn resume_imports_on_launch(ctx: &AppContext) {
    while ctx.cache.is_locked() {
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    let found = interrupted_imports(ctx).await.unwrap_or_else(|e| {
        tracing::warn!("import: can't look for interrupted ones: {e}");
        Vec::new()
    });
    for (id, saved) in found {
        if let Err(e) = resume(id, saved, ctx).await {
            tracing::warn!("import: can't go on after the restart: {e}");
        }
    }
}

/// Imports that neither run nor are complete, with their archive's ID.
async fn interrupted_imports(ctx: &AppContext) -> Result<Vec<(String, SavedImport)>, UnkaiError> {
    let (archives, jobs) = (ctx.archives.clone(), ctx.imports.clone());
    blocking(move || {
        let mut found = Vec::new();
        for (id, json) in archives.interrupted()? {
            match serde_json::from_str::<SavedImport>(&json) {
                Ok(saved) if jobs.is_running(&saved.request.import_id) => {}
                Ok(saved) => found.push((id, saved)),
                Err(e) => {
                    tracing::warn!("import: the saved state can't be read: {e}");
                    archives.discard_import(&id)?;
                }
            }
        }
        Ok(found)
    })
    .await
}

async fn interrupted_import(
    import_id: &str,
    ctx: &AppContext,
) -> Result<Option<(String, SavedImport)>, UnkaiError> {
    let mut found = interrupted_imports(ctx).await?.into_iter();
    Ok(found.find(|(_, saved)| saved.request.import_id == import_id))
}

async fn resume(id: String, saved: SavedImport, ctx: &AppContext) -> Result<(), UnkaiError> {
    let account = match &saved.request.account {
        Some(target) => match load_account(&ctx.cache, &target.account_id) {
            Ok(account) => Some(account),
            Err(e) => {
                // The account is gone, so this can never be completed.
                let archives = ctx.archives.clone();
                blocking(move || archives.discard_import(&id)).await?;
                return Err(e);
            }
        },
        None => None,
    };
    let (saved, archive) = reopen(id, saved, &ctx.archives).await?;
    launch(saved, archive, account, ctx)
}

fn contact_writer<'a>(
    book: &MailImportAddressbook,
    cache: &'a Cache,
) -> Result<ContactWriter<'a>, UnkaiError> {
    ContactWriter::new(&book.nc_id, book.url.clone(), book.name.clone(), cache)
}

async fn in_new_archive(
    saved: SavedImport,
    archives: &ArchiveStore,
) -> Result<(SavedImport, NewArchive), UnkaiError> {
    let archives = archives.clone();
    blocking(move || {
        let archive = archives.create()?;
        saved.save(archive.cache())?;
        Ok((saved, archive))
    })
    .await
}

/// The archive of an interrupted import, or an empty one if the file
/// wasn't read completely.
async fn reopen(
    id: String,
    saved: SavedImport,
    archives: &ArchiveStore,
) -> Result<(SavedImport, NewArchive), UnkaiError> {
    let store = archives.clone();
    if saved.report.is_some() {
        return blocking(move || Ok((saved, store.reopen(&id)?))).await;
    }
    blocking(move || store.discard_import(&id)).await?;
    in_new_archive(saved, archives).await
}

/// Run an import in the background.
fn launch(
    saved: SavedImport,
    archive: NewArchive,
    account: Option<Account>,
    ctx: &AppContext,
) -> Result<(), UnkaiError> {
    let job = Arc::new(ctx.imports.start(&saved.request)?);
    if let (Some(account), Some(_)) = (&account, &saved.report) {
        // Mail from before the restart may not have been noticed yet.
        ctx.imports.mark_upload(&account.id);
    }
    ctx.ui.mail_imports_changed();
    let ctx = ctx.clone();
    tokio::spawn(async move {
        let result = import_mail(saved, archive, account, &job, &ctx).await;
        if let Err(e) = &result {
            tracing::warn!("import: ended without a result: {e}");
        }
        // `shutdown` waits for the end of the job and then expects the
        // databases to be closed.
        let ui = ctx.ui.clone();
        drop(ctx);
        job.end(result);
        ui.mail_imports_changed();
    });
    Ok(())
}

async fn import_mail(
    saved: SavedImport,
    archive: NewArchive,
    account: Option<Account>,
    job: &Arc<ImportJob>,
    ctx: &AppContext,
) -> Result<MailImportReport, UnkaiError> {
    let connect = {
        let (account, cache) = (account.clone(), ctx.cache.clone());
        move || {
            let (account, cache) = (account.clone(), cache.clone());
            Box::pin(async move {
                let account = account.expect("only called with an account");
                unkai_backend::connect(&account, &cache).await
            }) as BoxFuture<'static, _>
        }
    };
    let open = unkai_archive::open;
    let report = run_import(open, saved, archive, &ctx.cache, &connect, job, &ctx.ui).await?;

    if let (Some(account), Some(upload)) = (&account, &report.upload)
        && upload.uploaded > 0
    {
        // Take note of the new messages now.  After a restart nobody
        // remembers that they came from here.
        if let Err(e) = crate::mail::poll_folder(account, "INBOX", 20, &ctx.cache).await {
            tracing::warn!("import: the inbox can't be refreshed: {e}");
        }
        crate::mail::refresh_unread_badge(&ctx.cache, ctx.ui.as_ref());
    }
    Ok(report)
}

/// `open` is given instead of a reader because readers have to stay on
/// the thread that opened them.
async fn run_import(
    open: impl FnOnce(&Path) -> Result<Box<dyn ArchiveReader>, ArchiveError> + Send + 'static,
    mut saved: SavedImport,
    mut archive: NewArchive,
    main: &Cache,
    connect: &Connect,
    job: &Arc<ImportJob>,
    ui: &Arc<dyn UiNotifier>,
) -> Result<MailImportReport, UnkaiError> {
    let result = import_steps(open, &mut saved, &mut archive, main, connect, job, ui).await;
    let incomplete = result.as_ref().is_ok_and(MailImportReport::is_incomplete);
    let to_be_continued = incomplete && job.check().is_ok();
    // Deleting a big file can take a moment.
    blocking(move || {
        if to_be_continued {
            archive.park();
            return Ok(());
        }
        // Without a name the archive was only a stopover and goes now.
        Ok(archive.cache().set_import_state(None)?)
    })
    .await?;
    result
}

async fn import_steps(
    open: impl FnOnce(&Path) -> Result<Box<dyn ArchiveReader>, ArchiveError> + Send + 'static,
    saved: &mut SavedImport,
    archive: &mut NewArchive,
    main: &Cache,
    connect: &Connect,
    job: &Arc<ImportJob>,
    ui: &Arc<dyn UiNotifier>,
) -> Result<MailImportReport, UnkaiError> {
    let _turn = job.turn().await?;
    let request = saved.request.clone();
    job.set_status(MailImportStatus::Running {
        progress: MailImportProgress {
            import_id: request.import_id.clone(),
            ..Default::default()
        },
    });
    ui.mail_imports_changed();
    let (id, cache) = (archive.id().to_string(), archive.cache().clone());

    let mut report = match saved.report.clone() {
        Some(report) => report,
        None => {
            let started = Instant::now();
            let (request, id, cache) = (request.clone(), id.clone(), cache.clone());
            let (job, ui) = (job.clone(), ui.clone());
            let report = blocking(move || {
                let reader = open(&request.path).map_err(file_error)?;
                let report = copy_items(reader.as_ref(), &request, &id, &cache, &job, ui.as_ref())?;
                cache.recount_unread(&id)?;
                Ok(report)
            })
            .await?;
            tracing::info!(
                "read {} message(s) in {:.1?}, {} skipped, {} failed",
                report.imported,
                started.elapsed(),
                report.skipped,
                report.failed
            );
            saved.report = Some(report.clone());
            saved.save(archive.cache())?;
            report
        }
    };

    if let Some(name) = &request.archive_name {
        report.archive = Some(archive.finish(name)?);
        // It can be opened right away, even if an upload follows.
        ui.mail_imports_changed();
    }
    // First, because they are few and the mail can take hours.
    let (to, ui_ref) = (&mut report, ui.as_ref());
    if let Some(book) = &request.contacts {
        let writer = || contact_writer(book, main);
        add_items(
            &dav_upload::CONTACTS,
            writer,
            to,
            saved,
            &cache,
            job,
            ui_ref,
        )
        .await?;
    }
    if let Some(id) = &request.calendar_id {
        let writer = || EventWriter::new(id, main, ui_ref);
        add_items(&dav_upload::EVENTS, writer, to, saved, &cache, job, ui_ref).await?;
    }
    if let Some(id) = &request.task_list_id {
        let writer = || TaskWriter::new(id, main);
        add_items(&dav_upload::TASKS, writer, to, saved, &cache, job, ui_ref).await?;
    }
    if let Some(id) = &request.notes_account_id {
        let writer = || NoteWriter::new(id, main);
        add_items(&dav_upload::NOTES, writer, to, saved, &cache, job, ui_ref).await?;
    }
    if let Some(target) = &request.account
        && !is_complete(&report.upload)
    {
        job.jobs.mark_upload(&target.account_id);
        let mut progress = Progress::new(
            &request,
            MailImportStage::Upload,
            report.imported,
            job,
            ui.as_ref(),
        );
        let source = Source {
            cache: &cache,
            account_id: &id,
        };
        let to = Target {
            connect,
            folder: target.folder.as_deref(),
        };
        report.upload = Some(mail_upload::upload(source, to, saved, job, &mut progress).await);
        if let Some(saved) = &mut saved.report {
            saved.upload = report.upload.clone();
        }
        if let Err(e) = saved.save(&cache) {
            tracing::warn!("import: the state can't be saved: {e}");
        }
    }
    Ok(report)
}

/// Write what waits for one place, unless an earlier attempt did.
async fn add_items<W: ItemWriter>(
    section: &Section,
    writer: impl FnOnce() -> Result<W, UnkaiError>,
    report: &mut MailImportReport,
    saved: &mut SavedImport,
    archive: &Cache,
    job: &ImportJob,
    ui: &dyn UiNotifier,
) -> Result<(), UnkaiError> {
    let before = (section.report)(report);
    if is_complete(before) {
        return Ok(());
    }
    let done = before
        .as_ref()
        .map_or(0, |report| report.uploaded + report.already_there);
    let total = done + section.waiting(archive)?;
    let mut progress = Progress::new(&saved.request, section.stage, total, job, ui);
    let upload = dav_upload::upload(section, archive, writer(), saved, job, &mut progress);
    *before = Some(upload.await);
    Ok(())
}

fn is_complete(upload: &Option<UploadReport>) -> bool {
    upload.as_ref().is_some_and(|upload| upload.complete)
}

/// What was read and has to be written together.
#[derive(Default)]
struct Batch {
    mails: Vec<CompleteMessage>,
    /// Everything but mail.
    items: Vec<(ImportItemKind, String)>,
    bytes: usize,
}

impl Batch {
    fn is_full(&self) -> bool {
        self.mails.len() + self.items.len() >= BATCH_MESSAGES || self.bytes >= BATCH_BYTES
    }

    fn write(&mut self, cache: &Cache, report: &mut MailImportReport) -> Result<(), UnkaiError> {
        cache.insert_complete_messages(&self.mails)?;
        cache.add_import_items(&self.items)?;
        report.imported += self.mails.len() as u32;
        *self = Self::default();
        Ok(())
    }

    fn add(&mut self, kind: ImportItemKind, data: String) {
        self.bytes += data.len();
        self.items.push((kind, data));
    }
}

/// Mail is stored in the archive.  Everything else only waits there.
fn copy_items(
    reader: &dyn ArchiveReader,
    request: &MailImportRequest,
    account_id: &str,
    cache: &Cache,
    job: &ImportJob,
    ui: &dyn UiNotifier,
) -> Result<MailImportReport, UnkaiError> {
    let chosen: Vec<&ArchiveFolder> = reader
        .folders()
        .iter()
        .filter(|f| request.folders.contains(&f.id) && request.wants(f.kind))
        .collect();
    let mail_folders = chosen.iter().filter(|f| f.kind == ItemKind::Mail);
    let mail_folders: HashSet<FolderId> = mail_folders.map(|f| f.id).collect();
    let paths = folder_paths(reader.folders(), &mail_folders);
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
    cache.upsert_folders(account_id, &folders)?;

    let total = chosen.iter().map(|f| f.item_count).sum();
    let mut progress = Progress::new(request, MailImportStage::Read, total, job, ui);
    let mut report = MailImportReport::default();
    for folder in chosen {
        progress.folder(&folder.name);
        let items = match reader.items(folder.id) {
            Ok(items) => items,
            Err(e) => {
                tracing::warn!("import: a folder can't be read: {e}");
                report.failed += folder.item_count.max(1);
                continue;
            }
        };
        let mut uids = UidSequence::default();
        let mut batch = Batch::default();
        for item in items {
            job.check()?;
            match item {
                // Deleted contacts and cancelled appointments can be in
                // mail folders, and nobody expects them to come back.
                Ok(item) if item.kind() != folder.kind => report.skipped += 1,
                Ok(ArchiveItem::Mail(mail)) => {
                    report.missing_attachments += mail.missing_attachments.len() as u32;
                    match complete_message(*mail, account_id, &paths[&folder.id], &mut uids) {
                        Ok(message) => {
                            batch.bytes += message.raw.len();
                            batch.mails.push(message);
                        }
                        Err(e) => {
                            tracing::warn!("import: a message can't be parsed: {e}");
                            report.failed += 1;
                        }
                    }
                }
                Ok(ArchiveItem::Contact(data)) => batch.add(ImportItemKind::Contact, data),
                Ok(ArchiveItem::ContactGroup(data)) => {
                    batch.add(ImportItemKind::ContactGroup, data);
                }
                Ok(ArchiveItem::Event(data)) => batch.add(ImportItemKind::Event, data),
                Ok(ArchiveItem::Task(data)) => batch.add(ImportItemKind::Task, data),
                Ok(ArchiveItem::Note(note)) => {
                    batch.add(ImportItemKind::Note, dav_upload::note_data(&note)?);
                }
                Ok(ArchiveItem::Unconverted(_)) => report.skipped += 1,
                Err(e) => {
                    tracing::warn!("import: an item can't be read: {e}");
                    report.failed += 1;
                }
            }
            if batch.is_full() {
                batch.write(cache, &mut report)?;
            }
            progress.step();
        }
        batch.write(cache, &mut report)?;
    }
    job.check()?;
    Ok(report)
}

pub(crate) struct Progress<'a> {
    payload: MailImportProgress,
    shown: Option<Instant>,
    job: &'a ImportJob,
    ui: &'a dyn UiNotifier,
}

impl<'a> Progress<'a> {
    pub(crate) fn new(
        request: &MailImportRequest,
        stage: MailImportStage,
        total: u32,
        job: &'a ImportJob,
        ui: &'a dyn UiNotifier,
    ) -> Self {
        Self {
            payload: MailImportProgress {
                import_id: request.import_id.clone(),
                stage,
                folder: String::new(),
                done: 0,
                total,
            },
            shown: None,
            job,
            ui,
        }
    }

    pub(crate) fn folder(&mut self, name: &str) {
        self.payload.folder = name.to_string();
    }

    /// Start with this many done.
    pub(crate) fn skip(&mut self, done: u32) {
        self.payload.done = done;
    }

    pub(crate) fn step(&mut self) {
        self.payload.done += 1;
        // The counts stored in a file can be too low.
        self.payload.total = self.payload.total.max(self.payload.done);
        if self
            .shown
            .is_none_or(|at| at.elapsed() >= PROGRESS_INTERVAL)
        {
            self.job.set_status(MailImportStatus::Running {
                progress: self.payload.clone(),
            });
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

/// The standard folders of a mailbox and their usual names.
pub(crate) const STANDARD_FOLDERS: &[(&str, &[&str])] = &[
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
        &["junk email", "junk e-mail", "spam", "junk-e-mail", "junk"],
    ),
];

/// Recognise a standard folder, so it gets its usual icon and place in
/// the list.  Files don't mark them, so the names decide, and only at
/// the top level.
fn special_use(folder: &ArchiveFolder) -> Option<&'static str> {
    if folder.parent.is_some() {
        return None;
    }
    let name = folder.name.trim().to_lowercase();
    STANDARD_FOLDERS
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
pub(crate) mod tests {
    use super::*;

    use unkai_archive::ArchivedNote;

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
    pub(crate) struct FakeReader {
        folders: Vec<ArchiveFolder>,
        body: String,
    }

    impl FakeReader {
        pub(crate) fn new(counts: &[u32], body_len: usize) -> Self {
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
    pub(crate) struct Watcher {
        pub(crate) jobs: Arc<ImportJobs>,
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
        fn mail_imports_changed(&self) {}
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

    pub(crate) struct Setup {
        pub(crate) main: Cache,
        pub(crate) archives: ArchiveStore,
        pub(crate) ui: Arc<Watcher>,
        /// Comes last: Windows only deletes the databases once the
        /// fields above have closed them.
        dir: TestDir,
    }

    struct TestDir(PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    impl Setup {
        pub(crate) fn new(cancel_after: u32) -> Self {
            // Test-only scratch space, unpredictable and without secrets.
            // nosemgrep: rust.lang.security.temp-dir.temp-dir
            let dir = std::env::temp_dir().join(format!("unkai-import-{}", uuid::Uuid::new_v4()));
            let main =
                unkai_store::Cache::open_with_key(&dir.join("cache.db"), "ab".repeat(32)).unwrap();
            Self {
                dir: TestDir(dir),
                archives: ArchiveStore::new(main.clone()),
                main,
                ui: Arc::new(Watcher {
                    jobs: Arc::default(),
                    cancel_after,
                    last: Mutex::default(),
                }),
            }
        }

        async fn import(
            &self,
            reader: impl ArchiveReader + Send + 'static,
        ) -> Result<MailImportReport, UnkaiError> {
            let connect = || unreachable!("no account");
            self.import_to(Box::new(reader), Some("Old mail"), None, &connect)
                .await
        }

        /// Import every folder.
        pub(crate) async fn import_to(
            &self,
            reader: Box<dyn ArchiveReader + Send>,
            archive_name: Option<&str>,
            account: Option<MailImportAccount>,
            connect: &Connect,
        ) -> Result<MailImportReport, UnkaiError> {
            let request = MailImportRequest {
                import_id: "one".into(),
                path: PathBuf::new(),
                folders: reader.folders().iter().map(|f| f.id).collect(),
                archive_name: archive_name.map(str::to_string),
                account,
                contacts: None,
                calendar_id: None,
                task_list_id: None,
                notes_account_id: None,
            };
            self.run(move |_| Ok(reader as _), &request, connect).await
        }

        async fn run(
            &self,
            open: impl FnOnce(&Path) -> Result<Box<dyn ArchiveReader>, ArchiveError> + Send + 'static,
            request: &MailImportRequest,
            connect: &Connect,
        ) -> Result<MailImportReport, UnkaiError> {
            let saved = SavedImport::new(request.clone());
            let (saved, archive) = in_new_archive(saved, &self.archives).await?;
            let job = Arc::new(self.ui.jobs.start(request)?);
            let ui: Arc<dyn UiNotifier> = self.ui.clone();
            run_import(open, saved, archive, &self.main, connect, &job, &ui).await
        }

        /// Go on with the one import that was interrupted.
        pub(crate) async fn resume(
            &self,
            reader: Option<FakeReader>,
            connect: &Connect,
        ) -> MailImportReport {
            let (id, json) = self.archives.interrupted().unwrap().remove(0);
            let saved = serde_json::from_str(&json).unwrap();
            let (saved, archive) = reopen(id, saved, &self.archives).await.unwrap();
            let job = Arc::new(self.ui.jobs.start(&saved.request).unwrap());
            let ui: Arc<dyn UiNotifier> = self.ui.clone();
            let open = move |_: &Path| Ok(Box::new(reader.expect("already read")) as _);
            run_import(open, saved, archive, &self.main, connect, &job, &ui)
                .await
                .unwrap()
        }

        pub(crate) fn files_left(&self) -> usize {
            std::fs::read_dir(self.dir.0.join("archives"))
                .unwrap()
                .count()
        }
    }

    #[tokio::test]
    async fn imported_mail_works_with_the_normal_mail_commands() {
        use crate::mail;
        let setup = Setup::new(u32::MAX);
        let report = setup
            .import(FakeReader::new(&[600, 10], 100))
            .await
            .unwrap();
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
        let email = mail::fetch_message(
            setup.ui.as_ref(),
            id.clone(),
            folder(),
            uid,
            &cache,
            &setup.main,
        )
        .await
        .unwrap();
        assert!(email.body_text.unwrap().contains("invoice"));
        mail::set_message_read(id.clone(), folder(), uid, true, &cache, setup.ui.as_ref())
            .await
            .unwrap();
        assert_eq!(cache.get_folders(&id).unwrap()[0].unread_count, Some(298));

        mail::delete_message(id.clone(), folder(), uid, &cache, setup.ui.as_ref())
            .await
            .unwrap();
        let gone =
            mail::fetch_message(setup.ui.as_ref(), id, folder(), uid, &cache, &setup.main).await;
        assert!(matches!(gone, Err(UnkaiError::MessageGone)));
    }

    #[tokio::test]
    async fn mail_and_folders_can_be_reorganised() {
        use crate::mail;
        let setup = Setup::new(u32::MAX);
        let report = setup.import(FakeReader::new(&[10, 10], 100)).await.unwrap();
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
                setup.ui.as_ref(),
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
            setup.ui.as_ref(),
        );
        assert!(nowhere.await.is_err());
        let listed = cache.get_envelopes(&id, "Folder 1", 100).unwrap();
        assert_eq!(listed.len(), 2 * all.len());

        mail::rename_folder(id.clone(), "Folder 1".into(), "Kept".into(), &cache)
            .await
            .unwrap();
        for uid in uids("Kept") {
            let email = mail::fetch_message(
                setup.ui.as_ref(),
                id.clone(),
                "Kept".into(),
                uid,
                &cache,
                &setup.main,
            )
            .await
            .unwrap();
            assert!(email.body_text.unwrap().contains("invoice"));
        }
        let cleared = mail::clear_folder(id.clone(), "Kept".into(), &cache, setup.ui.as_ref())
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

    #[tokio::test]
    async fn a_cancelled_import_leaves_no_archive() {
        let setup = Setup::new(1);
        let err = setup
            .import(FakeReader::new(&[5000], 100))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("cancelled"));
        assert!(setup.archives.list().unwrap().is_empty());
        assert_eq!(setup.files_left(), 0);
        assert!(!setup.ui.jobs.cancel("one"), "the job must be gone");
    }

    #[tokio::test]
    async fn reading_starts_over_after_a_restart() {
        let setup = Setup::new(u32::MAX);
        let saved = SavedImport::new(MailImportRequest {
            import_id: "one".into(),
            path: PathBuf::new(),
            folders: HashSet::from([FolderId(0)]),
            archive_name: Some("Old mail".into()),
            account: None,
            contacts: None,
            calendar_id: None,
            task_list_id: None,
            notes_account_id: None,
        });
        let (_, archive) = in_new_archive(saved, &setup.archives).await.unwrap();
        // As if the app ended in the middle of it.
        let half = Folder {
            name: "Half".into(),
            delimiter: None,
            attributes: vec![],
            unread_count: None,
        };
        let cache = archive.cache().clone();
        cache.upsert_folders(archive.id(), &[half]).unwrap();
        archive.park();
        assert!(setup.archives.list().unwrap().is_empty());

        let connect = || unreachable!("no account");
        let reader = FakeReader::new(&[10], 100);
        let report = setup.resume(Some(reader), &connect).await;
        assert_eq!(report.imported, 8);
        let archives = setup.archives.list().unwrap();
        assert_eq!(archives.len(), 1);
        let cache = setup.archives.open(&archives[0].id).unwrap();
        assert_eq!(cache.get_folders(&archives[0].id).unwrap().len(), 1);
        assert!(setup.archives.interrupted().unwrap().is_empty());
    }

    /// One folder of each kind, with everything in each of them.
    struct GroupwareReader(Vec<ArchiveFolder>);

    impl GroupwareReader {
        fn new() -> Self {
            let kinds = [
                ItemKind::Mail,
                ItemKind::Contact,
                ItemKind::Event,
                ItemKind::Task,
                ItemKind::Note,
            ];
            let folders = (0..).zip(kinds).map(|(id, kind)| ArchiveFolder {
                kind,
                item_count: 9,
                ..folder(id, None, &format!("Folder {id}"))
            });
            Self(folders.collect())
        }
    }

    impl ArchiveReader for GroupwareReader {
        fn format(&self) -> ArchiveFormat {
            ArchiveFormat::Pst
        }
        fn title(&self) -> Option<&str> {
            None
        }
        fn folders(&self) -> &[ArchiveFolder] {
            &self.0
        }
        fn unreadable_folders(&self) -> usize {
            0
        }
        fn items(&self, _: FolderId) -> Result<unkai_archive::Items<'_>, ArchiveError> {
            let card = |uid: &str, lines: &str| {
                format!("BEGIN:VCARD\r\nVERSION:4.0\r\nUID:{uid}\r\n{lines}\r\nEND:VCARD\r\n")
            };
            let series = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n\
                BEGIN:VEVENT\r\nUID:series\r\nDTSTART:20240304T090000Z\r\n\
                DTEND:20240304T100000Z\r\nSUMMARY:Weekly\r\nRRULE:FREQ=WEEKLY\r\nEND:VEVENT\r\n\
                BEGIN:VEVENT\r\nUID:series\r\nDTSTART:20240312T090000Z\r\n\
                DTEND:20240312T100000Z\r\nSUMMARY:Moved\r\n\
                RECURRENCE-ID:20240311T090000Z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
            Ok(Box::new(
                [
                    ArchiveItem::ContactGroup(card(
                        "team",
                        "FN:Team\r\nKIND:group\r\nMEMBER:mailto:ADA@example.com\r\n\
                         MEMBER:mailto:guest@example.com",
                    )),
                    ArchiveItem::Contact(card("ada", "FN:Ada\r\nEMAIL:ada@example.com")),
                    ArchiveItem::Contact(card("other", "FN:Ada again\r\nEMAIL:ada@example.com")),
                    ArchiveItem::Contact(card("", "FN:Bob")),
                    ArchiveItem::Event(series.into()),
                    ArchiveItem::Mail(Box::new(ArchivedMail {
                        raw: b"Subject: Hi\r\n\r\nHello".to_vec(),
                        date: at(1000),
                        is_read: true,
                        is_flagged: false,
                        is_answered: false,
                        is_draft: false,
                        missing_attachments: Vec::new(),
                    })),
                    ArchiveItem::Task("a task".into()),
                    ArchiveItem::Note(ArchivedNote {
                        content: "Milk".into(),
                        ..Default::default()
                    }),
                    ArchiveItem::Unconverted(ItemKind::Other),
                ]
                .into_iter()
                .map(Ok),
            ))
        }
    }

    #[tokio::test]
    async fn contacts_and_appointments_go_to_their_own_places() {
        let setup = Setup::new(u32::MAX);
        let local = crate::nextcloud::add_local_dav_account("Here".into(), true, true, &setup.main)
            .unwrap();
        let calendar = setup.main.list_calendars(&local.id).unwrap().remove(0).id;
        let mut request = MailImportRequest {
            import_id: "one".into(),
            path: PathBuf::new(),
            folders: (0..3).map(FolderId).collect(),
            archive_name: None,
            account: None,
            contacts: Some(MailImportAddressbook {
                nc_id: local.id.clone(),
                url: "local".into(),
                name: "local".into(),
            }),
            calendar_id: Some(calendar.clone()),
            task_list_id: None,
            notes_account_id: None,
        };
        let connect = || unreachable!("no account");
        let counts = |upload: Option<UploadReport>| {
            let upload = upload.unwrap();
            assert!(upload.complete && upload.error.is_none(), "{upload:?}");
            (upload.uploaded, upload.already_there)
        };
        let open = |_: &Path| Ok(Box::new(GroupwareReader::new()) as _);
        let report = setup.run(open, &request, &connect).await.unwrap();
        assert_eq!((report.imported, report.skipped, report.failed), (0, 13, 0));
        assert_eq!(counts(report.contacts), (3, 1));
        assert_eq!(counts(report.events), (1, 0));
        assert!(report.archive.is_none());
        assert_eq!(setup.files_left(), 0);

        let contacts = setup.main.list_contacts(Some(&local.id), |_, _| {});
        let names: Vec<_> = contacts
            .unwrap()
            .into_iter()
            .map(|c| c.display_name)
            .collect();
        assert_eq!(names, ["Ada", "Bob"]);
        let team = setup.main.list_contact_groups().unwrap().remove(0);
        assert_eq!(team.member_uids, ["ada", "mailto:guest@example.com"]);
        let shown = setup
            .main
            .resolve_group_members(&local.id, &team.member_uids);
        assert_eq!(shown.unwrap()[0].1, "Ada");
        let range = |text: &str| text.parse::<DateTime<Utc>>().unwrap();
        let events = crate::calendar::get_cached_events(
            vec![calendar],
            range("2024-03-01T00:00:00Z"),
            range("2024-03-20T00:00:00Z"),
            &setup.main,
        );
        let titles: Vec<_> = events.unwrap().into_iter().map(|e| e.summary).collect();
        assert_eq!(titles.iter().filter(|t| *t == "Moved").count(), 1);
        assert_eq!(titles.iter().filter(|t| *t == "Weekly").count(), 2);

        // Again, and this time without the contacts.
        request.contacts = None;
        request.archive_name = Some("Mail".into());
        let report = setup.run(open, &request, &connect).await.unwrap();
        assert_eq!((report.imported, report.skipped), (1, 16));
        assert!(report.contacts.is_none());
        assert_eq!(counts(report.events), (0, 1));
        let archive = setup.archives.open(&report.archive.unwrap().id).unwrap();
        let folders = archive.get_folders(&setup.archives.list().unwrap()[0].id);
        assert_eq!(folders.unwrap().len(), 1, "only the one with mail");
    }

    #[tokio::test]
    async fn tasks_and_notes_wait_until_their_place_is_back() {
        let setup = Setup::new(u32::MAX);
        let request = MailImportRequest {
            import_id: "one".into(),
            path: PathBuf::new(),
            folders: (0..5).map(FolderId).collect(),
            archive_name: None,
            account: None,
            contacts: None,
            calendar_id: None,
            task_list_id: Some("gone".into()),
            notes_account_id: Some("gone".into()),
        };
        let connect = || unreachable!("no account");
        let open = |_: &Path| Ok(Box::new(GroupwareReader::new()) as _);
        let report = setup.run(open, &request, &connect).await.unwrap();
        assert_eq!((report.skipped, report.failed), (16, 0));
        assert!(report.is_incomplete());
        for upload in [report.tasks.unwrap(), report.notes.unwrap()] {
            assert!(!upload.complete && upload.error.is_some());
        }

        let (id, json) = setup.archives.interrupted().unwrap().remove(0);
        let saved = serde_json::from_str(&json).unwrap();
        let (saved, archive) = reopen(id, saved, &setup.archives).await.unwrap();
        assert_eq!(saved.request.task_list_id.as_deref(), Some("gone"));
        let waiting = |kind| {
            assert_eq!(archive.cache().count_import_items(kind).unwrap(), 1);
            let item = archive.cache().next_import_item(kind, 0).unwrap();
            item.unwrap().data
        };
        assert_eq!(waiting(ImportItemKind::Task), "a task");
        assert!(waiting(ImportItemKind::Note).contains("Milk"));
    }

    /// Imports a real file into a real server, and compares what another
    /// computer gets from there with what this one shows.
    #[tokio::test]
    #[ignore = "needs UNKAI_TEST_PST and UNKAI_TEST_NEXTCLOUD (URL), _USER, _PASSWORD"]
    async fn a_server_keeps_everything() {
        use crate::{calendar, contacts, notes, tasks};
        use unkai_store::credentials;
        let env = |name: &str| std::env::var(format!("UNKAI_TEST_{name}")).unwrap();
        let account = unkai_core::models::NextcloudAccount {
            id: format!("test-{}", uuid::Uuid::new_v4()),
            server_url: env("NEXTCLOUD"),
            username: env("NEXTCLOUD_USER"),
            user_id: None,
            display_name: None,
            capabilities: None,
            trusted_certs: Vec::new(),
            kind: Default::default(),
            carddav_home: None,
            caldav_home: None,
        };
        let nc_id = account.id.clone();
        /// Takes the password out of the keychain again.
        struct Password(String);
        impl Drop for Password {
            fn drop(&mut self) {
                credentials::delete_nextcloud_password(&self.0).unwrap();
            }
        }
        credentials::store_nextcloud_password(&nc_id, &env("NEXTCLOUD_PASSWORD")).unwrap();
        let _password = Password(nc_id.clone());

        let path = PathBuf::from(env("PST"));
        let folders = unkai_archive::open(&path).unwrap().folders().to_vec();
        let connect = || unreachable!("no account");
        let mut shown = Vec::new();
        for attempt in 0..3 {
            // Each time a new computer that knows nothing.
            let setup = Setup::new(u32::MAX);
            let main = &setup.main;
            unkai_store::nextcloud_store::upsert_account(main, account.clone()).unwrap();
            let book = contacts::list_nextcloud_addressbooks(nc_id.clone(), main)
                .await
                .unwrap()
                .into_iter()
                .find(|book| book.name == "contacts")
                .unwrap();
            let synced = calendar::sync_nextcloud_calendars(nc_id.clone(), false, main).await;
            assert!(synced.unwrap().errors.is_empty());
            let target = main.list_calendars(&nc_id).unwrap();
            let target = target.into_iter().find(|c| !c.read_only).unwrap().id;
            let lists = tasks::sync_nextcloud_task_lists(nc_id.clone(), false, main).await;
            let lists = lists.unwrap();
            let list = lists.into_iter().find(|l| !l.read_only).unwrap().id;
            // What users create themselves is saved by the same code.
            if attempt == 0 {
                let (nc, to) = (nc_id.clone(), list.clone());
                let (subject, from) = ("Offer".into(), "ada@example.com".into());
                tasks::create_nextcloud_task_from_mail(
                    nc.clone(),
                    to,
                    "account".into(),
                    "INBOX".into(),
                    7,
                    subject,
                    from,
                    main,
                )
                .await
                .unwrap();
                let text = format!("Written by hand {nc}");
                notes::create_nextcloud_note(nc, "Own".into(), text, String::new(), main)
                    .await
                    .unwrap();
            }
            // Without the sync in the second attempt, so that only the
            // server can tell what is there already.
            if attempt == 2 {
                let synced = contacts::sync_nextcloud_contacts(nc_id.clone(), false, main).await;
                assert!(synced.unwrap().errors.is_empty());
                let synced = tasks::sync_nextcloud_tasks(nc_id.clone(), list, main).await;
                synced.unwrap();
                let synced = notes::sync_nextcloud_notes(nc_id.clone(), main).await;
                synced.unwrap();
            } else {
                let request = MailImportRequest {
                    import_id: "one".into(),
                    path: path.clone(),
                    folders: folders.iter().map(|f| f.id).collect(),
                    archive_name: None,
                    account: None,
                    contacts: Some(MailImportAddressbook {
                        nc_id: nc_id.clone(),
                        url: book.path,
                        name: book.name,
                    }),
                    calendar_id: Some(target.clone()),
                    task_list_id: Some(list),
                    notes_account_id: Some(nc_id.clone()),
                };
                let started = Instant::now();
                let report = setup.run(unkai_archive::open, &request, &connect).await;
                let report = report.unwrap();
                println!("attempt {attempt}: {:.1?} {report:#?}", started.elapsed());
                for upload in [report.contacts, report.events, report.tasks, report.notes] {
                    let upload = upload.unwrap();
                    assert!(upload.complete && upload.refused == 0);
                    assert!(attempt == 0 || upload.uploaded == 0);
                }
                if attempt == 1 {
                    continue;
                }
            }

            let mut lines = Vec::new();
            for c in contacts::get_contacts(Some(nc_id.clone()), main).unwrap() {
                lines.push(format!("{c:?}"));
            }
            for group in main.list_contact_groups().unwrap() {
                let members = main.resolve_group_members(&nc_id, &group.member_uids);
                lines.push(format!("{group:?} {:?}", members.unwrap()));
            }
            let range = |text: &str| text.parse::<DateTime<Utc>>().unwrap();
            let events = calendar::get_cached_events(
                vec![target],
                range("2020-01-01T00:00:00Z"),
                range("2025-03-01T00:00:00Z"),
                main,
            );
            for event in events.unwrap() {
                lines.push(format!("{event:?}"));
            }
            for mut task in main.list_tasks_for_account(&nc_id).unwrap() {
                // Servers may write it differently.
                task.ics_raw.clear();
                lines.push(format!("{task:?}"));
            }
            for note in main.list_notes(&nc_id).unwrap() {
                lines.push(format!("{note:?}"));
            }
            lines.sort();
            shown.push(lines);
        }
        // The server may have had other things before.
        let changed: Vec<_> = shown[0].iter().filter(|l| !shown[1].contains(l)).collect();
        println!("{} of {} differ", changed.len(), shown[0].len());
        assert!(changed.is_empty(), "{changed:#?}\n{:#?}", shown[1]);
    }

    #[tokio::test]
    async fn imports_wait_for_each_other_and_stay_listed() {
        let jobs = Arc::new(ImportJobs::default());
        let start = |id: &str| {
            jobs.start(&MailImportRequest {
                import_id: id.into(),
                path: PathBuf::from("mails").join(format!("{id}.pst")),
                folders: HashSet::new(),
                archive_name: None,
                account: Some(MailImportAccount {
                    account_id: format!("account-{id}"),
                    folder: None,
                }),
                contacts: None,
                calendar_id: None,
                task_list_id: None,
                notes_account_id: None,
            })
        };
        let (one, two, three) = (
            start("1").unwrap(),
            start("2").unwrap(),
            start("3").unwrap(),
        );
        assert!(start("1").is_err());
        assert_eq!(jobs.list()[0].file_name, "1.pst");

        let turn = one.turn().await.unwrap();
        // Cancelling works while waiting, and then nothing is left to show.
        assert!(jobs.cancel("2"));
        let err = two.turn().await.unwrap_err();
        two.end(Err(err));
        assert_eq!(jobs.list().len(), 2);
        assert!(!jobs.is_target("account-2"));

        jobs.dismiss("1");
        assert!(jobs.is_target("account-1"), "still running");
        one.end(Ok(MailImportReport::default()));
        drop(turn);
        drop(three.turn().await.unwrap());
        assert!(!jobs.is_target("account-1") && !jobs.cancel("1"));
        jobs.dismiss("1");

        // As if it had crashed.
        drop(three);
        assert!(!jobs.is_active());
        let left = serde_json::to_value(jobs.list()).unwrap();
        assert_eq!(left[0]["importId"], "3");
        assert_eq!(left[0]["state"], "failed");
        assert!(left[0]["error"].is_string());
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
        let request = MailImportRequest {
            import_id: "one".into(),
            path: path.into(),
            folders: contents.folders.iter().map(|f| f.id).collect(),
            archive_name: Some("Old mail".into()),
            account: None,
            contacts: None,
            calendar_id: None,
            task_list_id: None,
            notes_account_id: None,
        };
        let connect = || unreachable!("no account");
        let report = setup
            .run(unkai_archive::open, &request, &connect)
            .await
            .unwrap();
        assert_eq!((report.imported, report.failed), (expected, 0));
        assert!(inspect_mail_file("missing.pst".into()).await.is_err());
    }

    #[tokio::test]
    #[ignore = "a measurement, run it with --release --nocapture"]
    async fn import_speed() {
        let setup = Setup::new(u32::MAX);
        let reader = FakeReader::new(&[30_000], 8_000);
        let started = Instant::now();
        setup.import(reader).await.unwrap();
        println!("30,000 mails of 8 KB in {:.1?}", started.elapsed());
    }
}
