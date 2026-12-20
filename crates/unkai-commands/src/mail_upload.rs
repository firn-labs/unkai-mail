//! Copying the mail of an archive into a mail account (#658).
//!
//! An import always fills an archive first and uploads from there.  The
//! archive can be read oldest mail first, which a file can't.  Order
//! matters: the server numbers messages as they arrive, and the mail
//! list pages through a folder by those numbers.
//!
//! After every message the archive notes how far the upload got, so it
//! can go on there.  Running the same import again is safe as well:
//! messages whose Message-ID is already in the target folder are skipped.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::time::Duration;

use chrono::{DateTime, Utc};
use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};
use unkai_backend::MailBackend;
use unkai_core::UnkaiError;
use unkai_core::models::{EmailEnvelope, Folder};
use unkai_store::Cache;

use crate::archives::{DELIMITER, ImportJob, Progress, STANDARD_FOLDERS, SavedImport};

/// Messages looked up in the archive at once.
const CHUNK: usize = 200;

/// After this many refusals in a row the mailbox is full or closed to
/// us, and trying the rest would only take time.
pub(crate) const MAX_REFUSED_IN_A_ROW: u32 = 10;

/// Waits before each new attempt to reach the server.
pub(crate) const RECONNECT_DELAYS: [Duration; 3] = [
    Duration::ZERO,
    Duration::from_secs(5),
    Duration::from_secs(20),
];

/// Time limit for one command …
pub(crate) const COMMAND_TIMEOUT: Duration = Duration::from_secs(120);
/// … listing a folder with a hundred thousand messages …
const LIST_TIMEOUT: Duration = Duration::from_secs(15 * 60);
/// … and the slowest upload, in bytes per second, that isn't a hang.
const MIN_UPLOAD_RATE: u64 = 10 * 1024;

/// Opens a connection to the target account.
pub(crate) type Connect =
    dyn Fn() -> BoxFuture<'static, Result<Box<dyn MailBackend>, UnkaiError>> + Send + Sync;

/// What became of the mail, contacts or appointments of an import.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadReport {
    pub uploaded: u32,
    /// Skipped, because the target already had them.
    pub already_there: u32,
    /// The server didn't accept these.
    pub refused: u32,
    /// Why the upload ended early, or the reason for the last refusal.
    pub error: Option<String>,
    /// `false` if it ended early.  What was uploaded stays.
    pub complete: bool,
}

/// Where the mail comes from.
pub(crate) struct Source<'a> {
    pub cache: &'a Cache,
    pub account_id: &'a str,
}

/// Where it goes.
pub(crate) struct Target<'a> {
    pub connect: &'a Connect,
    /// The folder that gets all of it.  `None` sorts the mail into the
    /// account's own folders.
    pub folder: Option<&'a str>,
}

/// Upload everything in an archive that `saved` doesn't list as done.
pub(crate) async fn upload(
    source: Source<'_>,
    target: Target<'_>,
    saved: &mut SavedImport,
    job: &ImportJob,
    progress: &mut Progress<'_>,
) -> UploadReport {
    let before = saved.report.as_ref().and_then(|r| r.upload.clone());
    let report = UploadReport {
        error: None,
        ..before.unwrap_or_default()
    };
    progress.skip(report.uploaded + report.already_there + report.refused);
    let mut upload = Upload {
        source,
        server: Server {
            connect: target.connect,
            open: None,
            job,
        },
        saved,
        progress,
        report,
        refused_in_a_row: 0,
    };
    let result = upload.run(target.folder).await;
    if let Some(client) = upload.server.open.take() {
        let _ = client.logout().await;
    }
    let mut report = upload.report;
    report.complete = result.is_ok();
    if let Err(e) = result {
        tracing::warn!("import: the upload ended early: {e}");
        report.error = Some(e.to_string());
    }
    report
}

struct Upload<'a, 'p> {
    source: Source<'a>,
    server: Server<'a>,
    saved: &'a mut SavedImport,
    progress: &'a mut Progress<'p>,
    report: UploadReport,
    refused_in_a_row: u32,
}

impl Upload<'_, '_> {
    async fn run(&mut self, parent: Option<&str>) -> Result<(), UnkaiError> {
        let existing = self.server.list_folders().await?;
        let wanted = self.source.cache.get_folders(self.source.account_id)?;
        // A name that only holds subfolders can't be opened.  Creating it
        // makes it a real folder.
        let (real, containers): (Vec<&Folder>, _) =
            existing.iter().partition(|f| f.can_hold_mail());
        let mut known: HashSet<String> = real.iter().map(|f| f.name.clone()).collect();

        // All folders first, so a name the server refuses shows up
        // before any mail is copied.
        let (top, pairs) = map_folders(&wanted, &existing, parent);
        let mut has_mail = HashSet::new();
        for target in top.iter().chain(pairs.iter().map(|(_, to)| to)) {
            if known.contains(target) {
                has_mail.insert(target.clone());
                continue;
            }
            match self.server.create_folder(target).await {
                // Some servers insist on keeping it a container.  Its
                // subfolders work all the same.
                Err(e) if containers.iter().any(|f| f.name == *target) => {
                    self.server.job.check()?;
                    tracing::warn!("import: '{target}' stays a container: {e}");
                }
                result => result?,
            }
            known.insert(target.clone());
        }

        for (from, to) in &pairs {
            // A second source folder can go to the same place.
            let listed = !has_mail.insert(to.clone());
            self.copy_folder(from, to, listed).await?;
        }
        Ok(())
    }

    async fn copy_folder(
        &mut self,
        from: &str,
        to: &str,
        has_mail: bool,
    ) -> Result<(), UnkaiError> {
        let (cache, id) = (self.source.cache, self.source.account_id);
        let mut uids = cache.list_envelope_uids(id, from)?;
        let done = self.saved.uploaded.get(from).copied().unwrap_or(0);
        uids.retain(|uid| *uid > done);
        if uids.is_empty() {
            return Ok(());
        }
        uids.sort_unstable();
        self.progress
            .folder(from.rsplit(DELIMITER).next().unwrap_or(from));
        let there = if has_mail {
            self.server.list_message_ids(to).await?
        } else {
            HashSet::new()
        };
        let drafts = cache
            .get_folders(id)?
            .iter()
            .any(|f| f.name == from && has_attribute(f, "Drafts"));

        for chunk in uids.chunks(CHUNK) {
            let mut mails = cache.get_envelopes_by_uids(id, from, chunk)?;
            mails.sort_unstable_by_key(|m| m.uid);
            for mail in mails {
                self.server.job.check()?;
                if mail
                    .message_id
                    .as_ref()
                    .is_some_and(|id| there.contains(id))
                {
                    self.report.already_there += 1;
                    self.note_done(from, mail.uid)?;
                } else if let Some(raw) = cache.get_raw_message(id, from, mail.uid)? {
                    let result = self.server.store(to, &raw, &mail, drafts).await?;
                    let stored = matches!(result, Stored::Yes);
                    self.count(result)?;
                    if stored {
                        self.note_done(from, mail.uid)?;
                    }
                }
                self.progress.step();
            }
        }
        Ok(())
    }

    /// Not called for refused messages.  If everything after this one is
    /// refused too, because the mailbox is full, it gets another chance.
    fn note_done(&mut self, folder: &str, uid: u32) -> Result<(), UnkaiError> {
        self.saved.uploaded.insert(folder.to_string(), uid);
        if let Some(report) = &mut self.saved.report {
            report.upload = Some(self.report.clone());
        }
        self.saved.save(self.source.cache)
    }

    fn count(&mut self, result: Stored) -> Result<(), UnkaiError> {
        match result {
            Stored::Yes => {
                self.report.uploaded += 1;
                self.refused_in_a_row = 0;
            }
            Stored::Refused(e) => {
                tracing::warn!("import: the server refused a message: {e}");
                self.report.refused += 1;
                self.report.error = Some(e.to_string());
                self.refused_in_a_row += 1;
                if self.refused_in_a_row >= MAX_REFUSED_IN_A_ROW {
                    return Err(e);
                }
            }
        }
        Ok(())
    }
}

enum Stored {
    Yes,
    Refused(UnkaiError),
}

/// The connection to the target.  Reopened when it breaks, because an
/// upload can take hours.
struct Server<'a> {
    connect: &'a Connect,
    open: Option<Box<dyn MailBackend>>,
    job: &'a ImportJob,
}

impl Server<'_> {
    /// Every command takes the connection with this and gives it back
    /// with [`Self::done`].
    async fn client(&mut self) -> Result<Box<dyn MailBackend>, UnkaiError> {
        match self.open.take() {
            Some(client) => Ok(client),
            None => reconnect(self.connect, self.job).await,
        }
    }

    /// Keep the connection, unless the command failed or was cancelled.
    async fn done<T>(
        &mut self,
        client: Box<dyn MailBackend>,
        result: Result<T, UnkaiError>,
    ) -> Result<T, UnkaiError> {
        if result.is_ok() {
            self.open = Some(client);
        } else {
            let _ = client.logout().await;
        }
        result
    }

    async fn list_folders(&mut self) -> Result<Vec<Folder>, UnkaiError> {
        let mut client = self.client().await?;
        let result = limited(self.job, LIST_TIMEOUT, client.list_folders()).await;
        self.done(client, result).await
    }

    async fn create_folder(&mut self, name: &str) -> Result<(), UnkaiError> {
        let mut client = self.client().await?;
        let result = limited(self.job, COMMAND_TIMEOUT, client.create_folder(name)).await;
        self.done(client, result).await
    }

    async fn list_message_ids(&mut self, folder: &str) -> Result<HashSet<String>, UnkaiError> {
        let mut client = self.client().await?;
        let result = limited(self.job, LIST_TIMEOUT, client.list_message_ids(folder)).await;
        self.done(client, result).await
    }

    /// Upload one message.  `Err` means the server can't be reached any
    /// more or the import was cancelled.
    async fn store(
        &mut self,
        folder: &str,
        raw: &[u8],
        mail: &EmailEnvelope,
        draft: bool,
    ) -> Result<Stored, UnkaiError> {
        let flags: Vec<&str> = [
            (mail.is_read, "\\Seen"),
            (mail.is_starred, "\\Flagged"),
            (mail.is_answered, "\\Answered"),
            (draft, "\\Draft"),
        ]
        .into_iter()
        .filter_map(|(set, flag)| set.then_some(flag))
        .collect();
        // An archive stores a mail without a date as the year 1970.
        let received = (mail.date > DateTime::<Utc>::UNIX_EPOCH).then_some(mail.date);
        let limit = COMMAND_TIMEOUT + Duration::from_secs(raw.len() as u64 / MIN_UPLOAD_RATE);

        let mut first_try = true;
        loop {
            let mut client = self.client().await?;
            let append = client.append_message(folder, raw, &flags, received);
            let result = limited(self.job, limit, append).await;
            let Err(e) = self.done(client, result).await else {
                return Ok(Stored::Yes);
            };
            self.job.check()?;
            if !first_try {
                return Ok(Stored::Refused(e));
            }
            first_try = false;
            // Maybe only the answer got lost.
            if let Some(id) = &mail.message_id {
                let id = format!("<{id}>");
                let mut client = self.client().await?;
                let find = client.find_uid_by_message_id(folder, &id);
                let found = limited(self.job, COMMAND_TIMEOUT, find).await;
                let found = self.done(client, found).await;
                self.job.check()?;
                if matches!(found, Ok(Some(_))) {
                    return Ok(Stored::Yes);
                }
            }
        }
    }
}

async fn reconnect(connect: &Connect, job: &ImportJob) -> Result<Box<dyn MailBackend>, UnkaiError> {
    let mut last = None;
    for delay in RECONNECT_DELAYS {
        let attempt = async {
            tokio::time::sleep(delay).await;
            connect().await
        };
        match limited(job, COMMAND_TIMEOUT, attempt).await {
            Ok(client) => return Ok(client),
            // Repeating a rejected login can lock the account.
            Err(e @ UnkaiError::Auth(_)) => return Err(e),
            Err(e) => last = Some(e),
        }
        job.check()?;
    }
    Err(last.expect("there is at least one attempt"))
}

/// Give up on `work` after `limit`, or when the import is cancelled.
pub(crate) async fn limited<T>(
    job: &ImportJob,
    limit: Duration,
    work: impl Future<Output = Result<T, UnkaiError>>,
) -> Result<T, UnkaiError> {
    tokio::select! {
        result = tokio::time::timeout(limit, work) => result.unwrap_or_else(|_| {
            Err(UnkaiError::Network("The server doesn't answer".into()))
        }),
        () = job.cancelled() => Err(ImportJob::cancelled_error()),
    }
}

// ── Folder names ────────────────────────────────────────────────

/// The folder above all others if there is one, and archive folder →
/// server folder, parents first.  Uses the spelling of a folder that
/// exists.
fn map_folders(
    archive: &[Folder],
    server: &[Folder],
    parent: Option<&str>,
) -> (Option<String>, Vec<(String, String)>) {
    let delimiter = server
        .iter()
        .find_map(|f| f.delimiter.as_deref())
        .filter(|d| !d.is_empty())
        .unwrap_or(DELIMITER);
    let spelling = |name: String| {
        let wanted = name.to_lowercase();
        server
            .iter()
            .find(|f| f.name.to_lowercase() == wanted)
            .map_or(name, |f| f.name.clone())
    };
    let mut root = root_prefix(server, delimiter);
    let mut pairs = Vec::new();
    let top = parent.map(|name| spelling(format!("{root}{}", clean_name(name, delimiter))));
    if let Some(top) = &top {
        root = format!("{top}{delimiter}");
    }

    let mut folders: Vec<&Folder> = archive.iter().collect();
    folders.sort_by_key(|f| f.name.matches(DELIMITER).count());
    let mut done: HashMap<&str, String> = HashMap::new();
    for folder in folders {
        let (above, leaf) = match folder.name.rsplit_once(DELIMITER) {
            Some((above, leaf)) => (done.get(above), leaf),
            None => (None, folder.name.as_str()),
        };
        let standard = match (parent, above) {
            (None, None) => standard_folder(folder, server, delimiter),
            _ => None,
        };
        let name = standard.unwrap_or_else(|| {
            let leaf = clean_name(leaf, delimiter);
            spelling(match above {
                Some(above) => format!("{above}{delimiter}{leaf}"),
                None => format!("{root}{leaf}"),
            })
        });
        done.insert(&folder.name, name.clone());
        pairs.push((folder.name.clone(), name));
    }
    (top, pairs)
}

/// Some servers only allow folders below the inbox.  Then every folder
/// they have is there.
fn root_prefix(server: &[Folder], delimiter: &str) -> String {
    let prefix = format!("INBOX{delimiter}");
    let mut others = server
        .iter()
        .filter(|f| !f.name.eq_ignore_ascii_case("INBOX"))
        .peekable();
    let only_below_inbox = others.peek().is_some()
        && others.all(|f| {
            f.name
                .get(..prefix.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(&prefix))
        });
    if only_below_inbox {
        prefix
    } else {
        String::new()
    }
}

/// The server's own inbox, sent folder and so on, if `folder` is the
/// archive's.
fn standard_folder(folder: &Folder, server: &[Folder], delimiter: &str) -> Option<String> {
    let (attribute, names) = STANDARD_FOLDERS
        .iter()
        .find(|(attribute, _)| has_attribute(folder, attribute))?;
    if *attribute == "\\Inbox" {
        return Some(
            server
                .iter()
                .find(|f| f.name.eq_ignore_ascii_case("INBOX"))
                .map_or_else(|| "INBOX".into(), |f| f.name.clone()),
        );
    }
    let usable = || server.iter().filter(|f| f.can_hold_mail());
    usable()
        .find(|f| has_attribute(f, attribute))
        .or_else(|| {
            usable().find(|f| {
                let leaf = f.name.rsplit(delimiter).next().unwrap_or(&f.name);
                names.contains(&leaf.to_lowercase().as_str())
            })
        })
        .map(|f| f.name.clone())
}

/// Attributes come with or without the backslash, depending on the
/// server.
fn has_attribute(folder: &Folder, attribute: &str) -> bool {
    let bare = |s: &str| s.trim_start_matches('\\').to_lowercase();
    folder.attributes.iter().any(|a| bare(a) == bare(attribute))
}

/// One level of a folder path in a form servers accept.
fn clean_name(name: &str, delimiter: &str) -> String {
    let name: String = name
        .replace(delimiter, "-")
        .chars()
        .map(|c| match c {
            // Wildcards when listing folders.
            '*' | '%' => '_',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    match name.trim() {
        "" => "_".into(),
        name => name.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archives::tests::{FakeReader, Setup};
    use crate::archives::{MailImportAccount, MailImportReport};
    use async_trait::async_trait;
    use std::sync::{Arc, Mutex};
    use unkai_backend::{BackendKind, EnvelopeBatch};
    use unkai_core::models::Email;

    fn folder(name: &str, delimiter: &str, attributes: &[&str]) -> Folder {
        Folder {
            name: name.into(),
            delimiter: Some(delimiter.into()),
            attributes: attributes.iter().map(|a| a.to_string()).collect(),
            unread_count: None,
        }
    }

    fn targets(archive: &[Folder], server: &[Folder], parent: Option<&str>) -> Vec<String> {
        map_folders(archive, server, parent)
            .1
            .into_iter()
            .map(|(_, to)| to)
            .collect()
    }

    #[test]
    fn standard_folders_go_to_those_of_the_account() {
        let archive = [
            folder("Posteingang", "/", &["\\Inbox"]),
            folder("Posteingang/2019", "/", &[]),
            folder("Gesendet", "/", &["\\Sent"]),
            folder("Papierkorb", "/", &["\\Trash"]),
            folder("Spam", "/", &["\\Junk"]),
            folder("projects", "/", &[]),
        ];
        let server = [
            folder("INBOX", "/", &[]),
            folder("Sent Messages", "/", &["Sent"]),
            // No attribute, but the usual name.
            folder("Deleted Items", "/", &[]),
            folder("Projects", "/", &[]),
        ];
        assert_eq!(
            targets(&archive, &server, None),
            [
                "INBOX",
                "Sent Messages",
                "Deleted Items",
                "Spam",
                "Projects",
                "INBOX/2019"
            ]
        );
        // In a folder of its own nothing is mixed.
        assert_eq!(
            targets(&archive[..3], &server, Some("Old/mail")),
            [
                "Old-mail/Posteingang",
                "Old-mail/Gesendet",
                "Old-mail/Posteingang/2019"
            ]
        );
    }

    #[test]
    fn names_fit_servers_with_everything_below_the_inbox() {
        let archive = [folder("Dr. A*", "/", &[]), folder("Dr. A*/b", "/", &[])];
        let server = [folder("INBOX", ".", &[]), folder("INBOX.Sent", ".", &[])];
        assert_eq!(
            targets(&archive, &server, Some("Old")),
            ["INBOX.Old.Dr- A_", "INBOX.Old.Dr- A_.b"]
        );
        // Only an inbox says nothing about the server.
        assert_eq!(targets(&archive[..1], &server[..1], None), ["Dr- A_"]);
    }

    // ── Whole uploads ───────────────────────────────────────────

    #[derive(Debug, Clone, PartialEq)]
    struct StoredMail {
        id: String,
        flags: String,
        received: Option<i64>,
    }

    #[derive(Default)]
    struct FakeServer {
        folders: Mutex<HashMap<String, Vec<StoredMail>>>,
        /// Listed, but not a folder one can open.
        container: Option<&'static str>,
        keeps_container: bool,
        connects: Mutex<u32>,
        appends: Mutex<u32>,
        /// What happens to the nth upload.
        plan: HashMap<u32, Trouble>,
        refuse_all: bool,
        offline_after: Option<u32>,
    }

    #[derive(Clone, Copy)]
    enum Trouble {
        Refused,
        AnswerLost,
        Hangs,
    }

    struct Client(Arc<FakeServer>);

    #[async_trait]
    impl MailBackend for Client {
        fn kind(&self) -> BackendKind {
            BackendKind::Imap
        }
        async fn list_folders(&mut self) -> Result<Vec<Folder>, UnkaiError> {
            let folders = self.0.folders.lock().unwrap();
            let mut list: Vec<_> = folders.keys().map(|n| folder(n, "/", &[])).collect();
            if let Some(name) = self.0.container.filter(|n| !folders.contains_key(*n)) {
                list.push(folder(name, "/", &["NoSelect"]));
            }
            Ok(list)
        }
        async fn fetch_envelopes(
            &mut self,
            _: &str,
            _: u32,
            _: Option<u32>,
        ) -> Result<EnvelopeBatch, UnkaiError> {
            unreachable!()
        }
        async fn fetch_message(&mut self, _: &str, _: u32, _: &str) -> Result<Email, UnkaiError> {
            unreachable!()
        }
        async fn fetch_message_with_raw(
            &mut self,
            _: &str,
            _: u32,
            _: &str,
        ) -> Result<(Email, Option<Vec<u8>>), UnkaiError> {
            unreachable!()
        }
        async fn fetch_raw_message(&mut self, _: &str, _: u32) -> Result<Vec<u8>, UnkaiError> {
            unreachable!()
        }
        async fn create_folder(&mut self, name: &str) -> Result<(), UnkaiError> {
            if self.0.keeps_container && self.0.container == Some(name) {
                return Err(UnkaiError::Protocol("no".into()));
            }
            let old = self
                .0
                .folders
                .lock()
                .unwrap()
                .insert(name.into(), Vec::new());
            assert!(old.is_none(), "{name} exists already");
            Ok(())
        }
        async fn append_message(
            &mut self,
            folder: &str,
            raw: &[u8],
            flags: &[&str],
            received: Option<DateTime<Utc>>,
        ) -> Result<(), UnkaiError> {
            let n = {
                let mut n = self.0.appends.lock().unwrap();
                *n += 1;
                *n
            };
            let trouble = self.0.plan.get(&n).copied();
            if self.0.refuse_all || matches!(trouble, Some(Trouble::Refused)) {
                return Err(UnkaiError::Protocol("no".into()));
            }
            if matches!(trouble, Some(Trouble::Hangs)) {
                return std::future::pending().await;
            }
            let raw = String::from_utf8_lossy(raw);
            let id = raw.split(['<', '>']).nth(1).unwrap().to_string();
            let mut folders = self.0.folders.lock().unwrap();
            folders.get_mut(folder).unwrap().push(StoredMail {
                id,
                flags: flags.join(" "),
                received: received.map(|d| d.timestamp()),
            });
            match trouble {
                Some(Trouble::AnswerLost) => Err(UnkaiError::Network("gone".into())),
                _ => Ok(()),
            }
        }
        async fn find_uid_by_message_id(
            &mut self,
            folder: &str,
            id: &str,
        ) -> Result<Option<u32>, UnkaiError> {
            let id = id.trim_matches(['<', '>']);
            let folders = self.0.folders.lock().unwrap();
            Ok(folders[folder].iter().any(|m| m.id == id).then_some(1))
        }
        async fn list_message_ids(&mut self, folder: &str) -> Result<HashSet<String>, UnkaiError> {
            let folders = self.0.folders.lock().unwrap();
            Ok(folders[folder].iter().map(|m| m.id.clone()).collect())
        }
    }

    impl FakeServer {
        fn new(plan: &[(u32, Trouble)]) -> Self {
            let server = Self {
                plan: plan.iter().copied().collect(),
                ..Self::default()
            };
            let mut folders = server.folders.lock().unwrap();
            folders.insert("INBOX".into(), Vec::new());
            drop(folders);
            server
        }

        fn mails(&self, folder: &str) -> Vec<StoredMail> {
            self.folders.lock().unwrap()[folder].clone()
        }
    }

    async fn import(
        setup: &Setup,
        server: &Arc<FakeServer>,
        counts: &[u32],
        archive: Option<&str>,
    ) -> MailImportReport {
        let account = MailImportAccount {
            account_id: "account".into(),
            folder: Some("Old".into()),
        };
        let reader = Box::new(FakeReader::new(counts, 100));
        setup
            .import_to(reader, archive, Some(account), &connect_to(server))
            .await
            .unwrap()
    }

    fn connect_to(
        server: &Arc<FakeServer>,
    ) -> impl Fn() -> BoxFuture<'static, Result<Box<dyn MailBackend>, UnkaiError>> + use<> {
        let server = server.clone();
        move || {
            let server = server.clone();
            Box::pin(async move {
                let mut connects = server.connects.lock().unwrap();
                *connects += 1;
                if server.offline_after.is_some_and(|n| *connects > n) {
                    return Err(UnkaiError::Network("offline".into()));
                }
                drop(connects);
                Ok(Box::new(Client(server)) as Box<dyn MailBackend>)
            }) as BoxFuture<'static, _>
        }
    }

    #[tokio::test]
    async fn uploads_oldest_first_and_only_once() {
        let setup = Setup::new(u32::MAX);
        let server = Arc::new(FakeServer::new(&[]));
        let report = import(&setup, &server, &[10, 3], None).await;
        let upload = report.upload.unwrap();
        assert!(upload.complete && upload.error.is_none());
        assert_eq!((upload.uploaded, upload.already_there), (11, 0));
        assert!(report.archive.is_none());
        assert!(setup.archives.list().unwrap().is_empty());
        assert_eq!(setup.files_left(), 0, "the stopover must be deleted");

        assert!(server.mails("Old").is_empty(), "it has to exist");
        let mails = server.mails("Old/Folder 0");
        assert_eq!(mails.len(), 8);
        assert_eq!(mails[0].received, None);
        assert!(mails.is_sorted_by_key(|m| m.received));
        let flags = |id: &str| &mails.iter().find(|m| m.id == id).unwrap().flags;
        assert_eq!(flags("0.1@example.com"), "\\Flagged");
        assert_eq!(flags("0.2@example.com"), "\\Seen \\Answered");

        // The same file with more mail in it.
        let again = import(&setup, &server, &[12, 3], None).await;
        let upload = again.upload.unwrap();
        assert_eq!((upload.uploaded, upload.already_there), (2, 11));
        assert_eq!(server.mails("Old/Folder 0").len(), 10);
    }

    #[tokio::test]
    async fn a_container_becomes_a_folder_if_the_server_allows_it() {
        for keeps_container in [false, true] {
            let setup = Setup::new(u32::MAX);
            let server = Arc::new(FakeServer {
                container: Some("Old"),
                keeps_container,
                ..FakeServer::new(&[])
            });
            let report = import(&setup, &server, &[2], None).await;
            assert!(report.upload.unwrap().complete);
            assert_eq!(server.mails("Old/Folder 0").len(), 2);
            let created = server.folders.lock().unwrap().contains_key("Old");
            assert_eq!(created, !keeps_container);
        }
    }

    #[tokio::test]
    async fn one_refused_or_lost_answer_does_not_stop_the_rest() {
        let setup = Setup::new(u32::MAX);
        let server = Arc::new(FakeServer::new(&[
            (1, Trouble::AnswerLost),
            // The second mail and its repetition.
            (2, Trouble::Refused),
            (3, Trouble::Refused),
            // Works when repeated.
            (4, Trouble::Refused),
        ]));
        let report = import(&setup, &server, &[10], Some("Kept")).await;
        let upload = report.upload.unwrap();
        assert_eq!((upload.uploaded, upload.refused), (7, 1));
        assert!(upload.complete && upload.error.is_some());
        assert_eq!(server.mails("Old/Folder 0").len(), 7, "no duplicates");
        assert_eq!(report.archive.unwrap().display_name, "Kept");
        assert_eq!(setup.archives.list().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn gives_up_when_everything_is_refused() {
        let setup = Setup::new(u32::MAX);
        let server = Arc::new(FakeServer {
            refuse_all: true,
            ..FakeServer::new(&[])
        });
        let upload = import(&setup, &server, &[100], None).await.upload.unwrap();
        assert!(!upload.complete);
        assert_eq!(upload.refused, MAX_REFUSED_IN_A_ROW);
        assert_eq!(*server.appends.lock().unwrap(), 2 * MAX_REFUSED_IN_A_ROW);
    }

    // Skips the waits between the attempts to reconnect.
    #[tokio::test(start_paused = true)]
    async fn the_archive_survives_a_lost_server() {
        let setup = Setup::new(u32::MAX);
        let server = Arc::new(FakeServer {
            offline_after: Some(1),
            ..FakeServer::new(&[(3, Trouble::Refused)])
        });
        let report = import(&setup, &server, &[10], Some("Kept")).await;
        let upload = report.upload.unwrap();
        assert!(!upload.complete && upload.error.unwrap().contains("offline"));
        assert_eq!(upload.uploaded, 2);
        assert!(report.archive.is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn an_interrupted_upload_goes_on_where_it_stopped() {
        for archive in [None, Some("Kept")] {
            let setup = Setup::new(u32::MAX);
            let offline = Arc::new(FakeServer {
                offline_after: Some(1),
                ..FakeServer::new(&[(10, Trouble::Refused)])
            });
            let report = import(&setup, &offline, &[10, 10], archive).await;
            assert_eq!(report.upload.unwrap().uploaded, 9);
            assert_eq!(setup.archives.list().unwrap().len(), archive.iter().len());

            // The same mailbox, reachable again.
            let server = Arc::new(FakeServer::new(&[]));
            *server.folders.lock().unwrap() = offline.folders.lock().unwrap().clone();
            let report = setup.resume(None, &connect_to(&server)).await;
            let upload = report.upload.unwrap();
            assert!(upload.complete && upload.error.is_none());
            assert_eq!((upload.uploaded, upload.already_there), (16, 0));
            assert_eq!(*server.appends.lock().unwrap(), 7);
            assert_eq!(server.mails("Old/Folder 0").len(), 8);
            assert_eq!(server.mails("Old/Folder 1").len(), 8);
            assert!(setup.archives.interrupted().unwrap().is_empty());
            assert_eq!(setup.archives.list().unwrap().len(), archive.iter().len());
            if archive.is_none() {
                assert_eq!(setup.files_left(), 0);
            }
        }
    }

    #[tokio::test]
    async fn cancelling_interrupts_a_hanging_upload() {
        let setup = Setup::new(u32::MAX);
        let server = Arc::new(FakeServer::new(&[(3, Trouble::Hangs)]));
        let running = import(&setup, &server, &[10], Some("Kept"));
        let cancel = async {
            while *server.appends.lock().unwrap() < 3 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            // Its mail can be read by now, but the archive has to stay.
            let archive = &setup.archives.list().unwrap()[0].id;
            assert!(
                setup
                    .archives
                    .open(archive)
                    .unwrap()
                    .import_state()
                    .unwrap()
                    .is_some()
            );
            assert!(setup.archives.remove(archive).is_err());
            assert!(setup.ui.jobs.cancel("one"));
        };
        let (report, ()) = tokio::join!(running, cancel);
        let upload = report.upload.unwrap();
        assert!(!upload.complete && upload.error.unwrap().contains("cancelled"));
        assert_eq!(upload.uploaded, 2);
        setup.archives.remove(&report.archive.unwrap().id).unwrap();
    }
}
