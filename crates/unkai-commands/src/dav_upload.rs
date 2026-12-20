//! Putting the contacts, appointments, tasks and notes of an import into
//! their places in an account (#658).
//!
//! They wait in the archive the import works on.  An item leaves it once
//! it is written, so an import that was interrupted goes on with the
//! rest, and refused items get another chance then.

use futures::future::BoxFuture;
use unkai_archive::ArchivedNote;
use unkai_core::UnkaiError;
use unkai_nextcloud::NewNote;
use unkai_store::Cache;
use unkai_store::cache::ImportItemKind;

use crate::archives::{ImportJob, MailImportReport, Progress, SavedImport};
use crate::calendar::EventWriter;
use crate::contacts::{ContactWriter, Written};
use crate::mail_upload::{
    COMMAND_TIMEOUT, MAX_REFUSED_IN_A_ROW, RECONNECT_DELAYS, UploadReport, limited,
};
use crate::notes::NoteWriter;
use crate::notify::MailImportStage;
use crate::tasks::TaskWriter;

/// Writes one waiting item.
pub(crate) trait ItemWriter: Send {
    fn write_item<'a>(&'a mut self, data: &'a str) -> BoxFuture<'a, Result<Written, UnkaiError>>;

    /// Called after the last item, even if it ended early.
    fn finish(self)
    where
        Self: Sized,
    {
    }
}

impl ItemWriter for ContactWriter<'_> {
    fn write_item<'a>(&'a mut self, data: &'a str) -> BoxFuture<'a, Result<Written, UnkaiError>> {
        Box::pin(async move {
            // The plural one accepts a card without a UID.
            let card = unkai_carddav::parse_vcards(data)?.remove(0);
            self.write(card).await
        })
    }
}

impl ItemWriter for EventWriter<'_> {
    fn write_item<'a>(&'a mut self, data: &'a str) -> BoxFuture<'a, Result<Written, UnkaiError>> {
        Box::pin(async move {
            let events = unkai_caldav::ical::parse_ics(data)?;
            self.write(events, data.to_string()).await
        })
    }

    fn finish(self) {
        self.show_new_events();
    }
}

impl ItemWriter for TaskWriter<'_> {
    fn write_item<'a>(&'a mut self, data: &'a str) -> BoxFuture<'a, Result<Written, UnkaiError>> {
        Box::pin(async move {
            let task = unkai_caldav::parse_vtodo_ics(data, "", "", "")?
                .pop()
                .ok_or_else(|| UnkaiError::Protocol("there is no task in it".into()))?;
            self.write(task, data.to_string()).await
        })
    }
}

impl ItemWriter for NoteWriter<'_> {
    fn write_item<'a>(&'a mut self, data: &'a str) -> BoxFuture<'a, Result<Written, UnkaiError>> {
        Box::pin(async move {
            let note = read_note(data)?;
            // A slash would make a folder in a folder.
            let category = note.category.unwrap_or_default().replace('/', "-");
            self.write(&NewNote {
                title: &note.title,
                content: &note.content,
                category: &category,
                modified: note.modified.map(|time| time.timestamp()),
            })
            .await
        })
    }
}

/// A waiting note.
pub(crate) fn note_data(note: &ArchivedNote) -> Result<String, UnkaiError> {
    serde_json::to_string(note).map_err(|e| UnkaiError::Storage(format!("save a note: {e}")))
}

fn read_note(data: &str) -> Result<ArchivedNote, UnkaiError> {
    serde_json::from_str(data).map_err(|e| UnkaiError::Storage(format!("read a note: {e}")))
}

/// Which items to write, and where the import keeps the result.
pub(crate) struct Section {
    pub stage: MailImportStage,
    pub kinds: &'static [ImportItemKind],
    pub report: fn(&mut MailImportReport) -> &mut Option<UploadReport>,
}

pub(crate) const CONTACTS: Section = Section {
    stage: MailImportStage::Contacts,
    // Groups come last, so their members are known.
    kinds: &[ImportItemKind::Contact, ImportItemKind::ContactGroup],
    report: |report| &mut report.contacts,
};
pub(crate) const EVENTS: Section = Section {
    stage: MailImportStage::Events,
    kinds: &[ImportItemKind::Event],
    report: |report| &mut report.events,
};
pub(crate) const TASKS: Section = Section {
    stage: MailImportStage::Tasks,
    kinds: &[ImportItemKind::Task],
    report: |report| &mut report.tasks,
};
pub(crate) const NOTES: Section = Section {
    stage: MailImportStage::Notes,
    kinds: &[ImportItemKind::Note],
    report: |report| &mut report.notes,
};

impl Section {
    pub(crate) fn waiting(&self, archive: &Cache) -> Result<u32, UnkaiError> {
        let mut count = 0;
        for kind in self.kinds {
            count += archive.count_import_items(*kind)?;
        }
        Ok(count)
    }

    fn saved<'a>(&self, saved: &'a mut SavedImport) -> Option<&'a mut Option<UploadReport>> {
        saved.report.as_mut().map(self.report)
    }
}

/// Write everything that waits.  Never fails: the report says how far it
/// got, and `saved` has it too.
pub(crate) async fn upload<W: ItemWriter>(
    section: &Section,
    archive: &Cache,
    writer: Result<W, UnkaiError>,
    saved: &mut SavedImport,
    job: &ImportJob,
    progress: &mut Progress<'_>,
) -> UploadReport {
    let before = section.saved(saved).and_then(|report| report.clone());
    let mut report = UploadReport {
        // These are tried again.
        refused: 0,
        error: None,
        complete: false,
        ..before.unwrap_or_default()
    };
    progress.skip(report.uploaded + report.already_there);
    let result = match writer {
        Ok(mut writer) => {
            let to = &mut writer;
            let result = write_all(section, archive, to, saved, &mut report, job, progress).await;
            writer.finish();
            result
        }
        Err(e) => Err(e),
    };
    report.complete = result.is_ok();
    if let Err(e) = result {
        tracing::warn!("import: ended early: {e}");
        report.error = Some(e.to_string());
    }
    if let Some(slot) = section.saved(saved) {
        *slot = Some(report.clone());
    }
    if let Err(e) = saved.save(archive) {
        tracing::warn!("import: the state can't be saved: {e}");
    }
    report
}

async fn write_all(
    section: &Section,
    archive: &Cache,
    writer: &mut dyn ItemWriter,
    saved: &mut SavedImport,
    report: &mut UploadReport,
    job: &ImportJob,
    progress: &mut Progress<'_>,
) -> Result<(), UnkaiError> {
    let mut refused_in_a_row = 0;
    for kind in section.kinds {
        let mut last = 0;
        while let Some(item) = archive.next_import_item(*kind, last)? {
            last = item.id;
            match store(writer, &item.data, job).await? {
                Ok(written) => {
                    match written {
                        Written::New => report.uploaded += 1,
                        Written::AlreadyThere => report.already_there += 1,
                    }
                    refused_in_a_row = 0;
                    archive.remove_import_item(item.id)?;
                    if let Some(slot) = section.saved(saved) {
                        *slot = Some(report.clone());
                    }
                    saved.save(archive)?;
                }
                Err(e) => {
                    tracing::warn!("import: an item was refused: {e}");
                    report.refused += 1;
                    report.error = Some(e.to_string());
                    refused_in_a_row += 1;
                    if refused_in_a_row >= MAX_REFUSED_IN_A_ROW {
                        return Err(e);
                    }
                }
            }
            progress.step();
        }
    }
    Ok(())
}

/// The outer `Err` means that there is no point in trying other items,
/// the inner one that the server didn't accept this one.
async fn store(
    writer: &mut dyn ItemWriter,
    data: &str,
    job: &ImportJob,
) -> Result<Result<Written, UnkaiError>, UnkaiError> {
    let mut last = None;
    for delay in RECONNECT_DELAYS {
        // Outside of the time limit: waiting isn't the server's fault.
        limited(job, COMMAND_TIMEOUT, async {
            tokio::time::sleep(delay).await;
            Ok(())
        })
        .await?;
        let result = limited(job, COMMAND_TIMEOUT, writer.write_item(data)).await;
        job.check()?;
        match result {
            Ok(written) => return Ok(Ok(written)),
            Err(e @ UnkaiError::Network(_)) => last = Some(e),
            Err(e @ (UnkaiError::Auth(_) | UnkaiError::CalDavWriteForbidden(_))) => return Err(e),
            Err(e) => return Ok(Err(e)),
        }
    }
    Err(last.expect("there is at least one attempt"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archives::tests::Setup;
    use crate::archives::{MailImportReport, MailImportRequest};
    use std::collections::HashSet;
    use std::sync::{Arc, Mutex};

    /// Answers with this, over and over.
    struct FakeWriter<'a> {
        answer: fn(u32) -> Result<Written, UnkaiError>,
        calls: &'a Mutex<u32>,
    }

    impl ItemWriter for FakeWriter<'_> {
        fn write_item<'a>(&'a mut self, _: &'a str) -> BoxFuture<'a, Result<Written, UnkaiError>> {
            Box::pin(async {
                let mut calls = self.calls.lock().unwrap();
                *calls += 1;
                (self.answer)(*calls)
            })
        }
    }

    /// Upload 30 events, or what an earlier attempt left.
    async fn attempt(
        setup: &Setup,
        archive: &Cache,
        saved: &mut SavedImport,
        answer: fn(u32) -> Result<Written, UnkaiError>,
    ) -> (UploadReport, u32) {
        let request = request();
        let job = setup.ui.jobs.start(&request).unwrap();
        let ui = setup.ui.clone();
        let mut progress = Progress::new(&request, MailImportStage::Events, 30, &job, ui.as_ref());
        let calls = Mutex::new(0);
        let writer = Ok(FakeWriter {
            answer,
            calls: &calls,
        });
        let report = upload(&EVENTS, archive, writer, saved, &job, &mut progress).await;
        let calls = *calls.lock().unwrap();
        (report, calls)
    }

    fn request() -> MailImportRequest {
        MailImportRequest {
            import_id: "one".into(),
            path: "old.pst".into(),
            folders: HashSet::new(),
            archive_name: None,
            account: None,
            contacts: None,
            calendar_id: Some("calendar".into()),
            task_list_id: None,
            notes_account_id: None,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn goes_on_with_the_rest() {
        let setup = Arc::new(Setup::new(u32::MAX));
        let new = setup.archives.create().unwrap();
        let archive = new.cache();
        let items: Vec<_> = (0..30)
            .map(|n| (ImportItemKind::Event, n.to_string()))
            .collect();
        archive.add_import_items(&items).unwrap();
        let mut saved = SavedImport::new(request());
        saved.report = Some(MailImportReport::default());

        let offline = |n| match n {
            1 => Ok(Written::AlreadyThere),
            2 => Err(UnkaiError::Nextcloud("too strange".into())),
            3..=5 => Ok(Written::New),
            _ => Err(UnkaiError::Network("offline".into())),
        };
        let (report, calls) = attempt(&setup, archive, &mut saved, offline).await;
        assert_eq!(
            (report.uploaded, report.already_there, report.refused),
            (3, 1, 1)
        );
        assert!(!report.complete && report.error.unwrap().contains("offline"));
        assert_eq!(calls, 5 + RECONNECT_DELAYS.len() as u32);
        assert_eq!(EVENTS.waiting(archive).unwrap(), 26);

        // A wrong password must not be tried again and again.
        let locked = |_| Err(UnkaiError::Auth("no".into()));
        let (_, calls) = attempt(&setup, archive, &mut saved, locked).await;
        assert_eq!(calls, 1);

        let full = |_| Err(UnkaiError::Nextcloud("full".into()));
        let (report, calls) = attempt(&setup, archive, &mut saved, full).await;
        assert_eq!(calls, MAX_REFUSED_IN_A_ROW);
        assert!(!report.complete);

        // The app was closed in between.
        let json = archive.import_state().unwrap().unwrap();
        let mut saved = serde_json::from_str(&json).unwrap();
        let works = |_| Ok(Written::New);
        let (report, calls) = attempt(&setup, archive, &mut saved, works).await;
        assert_eq!(calls, 26);
        assert_eq!((report.uploaded, report.refused), (29, 0));
        assert!(report.complete && report.error.is_none());
        assert_eq!(EVENTS.waiting(archive).unwrap(), 0);
    }
}
