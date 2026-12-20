//! Local archives (#658): mail that lives only in an archive's own
//! database.
//!
//! There is no server behind it.  For flags and single deletes the
//! commands already change the database as part of the action, so those
//! operations have nothing left to do here and just succeed.  Moves and
//! folder changes happen here, where a server would do them.

use async_trait::async_trait;
use unkai_core::UnkaiError;
use unkai_core::models::{Email, Folder};
use unkai_imap::{EnvelopeBatch, OlderEnvelopeBatch};
use unkai_store::Cache;

use crate::{BackendKind, MailBackend};

pub(crate) struct ArchiveBackend {
    account_id: String,
    cache: Cache,
}

impl ArchiveBackend {
    pub(crate) fn new(account_id: &str, cache: &Cache) -> Self {
        Self {
            account_id: account_id.to_string(),
            cache: cache.clone(),
        }
    }

    /// Change the database off the async threads: a folder can hold
    /// tens of thousands of messages.
    async fn write<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Cache, &str) -> Result<T, UnkaiError> + Send + 'static,
    ) -> Result<T, UnkaiError> {
        let (cache, account_id) = (self.cache.clone(), self.account_id.clone());
        tokio::task::spawn_blocking(move || work(&cache, &account_id))
            .await
            .map_err(|e| UnkaiError::Other(format!("The task failed: {e}")))?
    }
}

/// An upload goes through the archive folder by folder and would miss
/// mail that changes places.
fn check_not_importing(cache: &Cache) -> Result<(), UnkaiError> {
    if cache.import_state()?.is_some() {
        return Err(UnkaiError::Other(
            "This archive is being copied into an account. \
             Its mail and folders can be moved again when that import is done or dismissed."
                .into(),
        ));
    }
    Ok(())
}

/// Separates the levels of a path if no folder says otherwise.
const DELIMITER: &str = "/";

fn delimiter(folders: &[Folder]) -> &str {
    folders
        .iter()
        .find_map(|f| f.delimiter.as_deref())
        .filter(|d| !d.is_empty())
        .unwrap_or(DELIMITER)
}

/// Names differing only in case would look like one folder twice.
fn find<'a>(folders: &'a [Folder], name: &str) -> Option<&'a Folder> {
    let name = name.to_lowercase();
    folders.iter().find(|f| f.name.to_lowercase() == name)
}

fn require_folder(folders: &[Folder], name: &str) -> Result<(), UnkaiError> {
    if folders.iter().any(|f| f.name == name) {
        return Ok(());
    }
    Err(UnkaiError::Other(format!(
        "The folder '{name}' doesn't exist"
    )))
}

fn check_new_name(folders: &[Folder], name: &str) -> Result<(), UnkaiError> {
    let mut parts = name.split(delimiter(folders));
    if parts.any(|part| part.trim().is_empty()) {
        return Err(UnkaiError::Other("A folder needs a name".into()));
    }
    Ok(())
}

fn already_exists(name: &str) -> UnkaiError {
    UnkaiError::Other(format!("A folder named '{name}' already exists"))
}

/// Create the folders above `name` that aren't there yet, like a mail
/// server does.
fn create_parents(
    cache: &Cache,
    account_id: &str,
    folders: &[Folder],
    name: &str,
) -> Result<(), UnkaiError> {
    for (end, _) in name.match_indices(delimiter(folders)) {
        let parent = &name[..end];
        if find(folders, parent).is_none() {
            cache.insert_folder(account_id, parent)?;
        }
    }
    Ok(())
}

#[async_trait]
impl MailBackend for ArchiveBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Archive
    }

    async fn list_folders(&mut self) -> Result<Vec<Folder>, UnkaiError> {
        Ok(self.cache.get_folders(&self.account_id)?)
    }

    async fn fetch_envelopes(
        &mut self,
        folder: &str,
        limit: u32,
        _since_uid: Option<u32>,
    ) -> Result<EnvelopeBatch, UnkaiError> {
        Ok(EnvelopeBatch {
            uidvalidity: None,
            envelopes: self.cache.get_envelopes(&self.account_id, folder, limit)?,
        })
    }

    async fn fetch_message(
        &mut self,
        folder: &str,
        uid: u32,
        _account_id: &str,
    ) -> Result<Email, UnkaiError> {
        self.cache
            .get_message(&self.account_id, folder, uid)?
            .ok_or(UnkaiError::MessageGone)
    }

    async fn fetch_message_with_raw(
        &mut self,
        folder: &str,
        uid: u32,
        account_id: &str,
    ) -> Result<(Email, Option<Vec<u8>>), UnkaiError> {
        let email = self.fetch_message(folder, uid, account_id).await?;
        // Only a signature check needs the original.
        let raw = match email.protection.as_deref() {
            Some("signed") => Some(self.fetch_raw_message(folder, uid).await?),
            _ => None,
        };
        Ok((email, raw))
    }

    async fn fetch_raw_message(&mut self, folder: &str, uid: u32) -> Result<Vec<u8>, UnkaiError> {
        self.cache
            .get_raw_message(&self.account_id, folder, uid)?
            .ok_or(UnkaiError::MessageGone)
    }

    async fn set_read(&mut self, _folder: &str, _uid: u32, _read: bool) -> Result<(), UnkaiError> {
        Ok(())
    }

    async fn set_flagged(
        &mut self,
        _folder: &str,
        _uid: u32,
        _flagged: bool,
    ) -> Result<(), UnkaiError> {
        Ok(())
    }

    async fn mark_as_answered(&mut self, _folder: &str, _uid: u32) -> Result<(), UnkaiError> {
        Ok(())
    }

    async fn mark_all_as_read(&mut self, _folder: &str) -> Result<(), UnkaiError> {
        Ok(())
    }

    async fn fetch_older_envelopes(
        &mut self,
        folder: &str,
        before_uid: u32,
        limit: u32,
    ) -> Result<OlderEnvelopeBatch, UnkaiError> {
        let envelopes =
            self.cache
                .get_older_envelopes(&self.account_id, folder, before_uid, limit)?;
        // A short page is the last one.
        let oldest = envelopes.iter().map(|e| e.uid).min();
        let next_before_uid = match oldest {
            Some(uid) if envelopes.len() >= limit as usize => uid,
            _ => 1,
        };
        Ok(OlderEnvelopeBatch {
            envelopes,
            next_before_uid,
        })
    }

    async fn fetch_attachment(
        &mut self,
        folder: &str,
        uid: u32,
        part_id: u32,
    ) -> Result<Vec<u8>, UnkaiError> {
        unkai_imap::attachment(&self.fetch_raw_message(folder, uid).await?, part_id)
    }

    async fn fetch_calendar_payload(
        &mut self,
        folder: &str,
        uid: u32,
    ) -> Result<Option<Vec<u8>>, UnkaiError> {
        unkai_imap::calendar_payload(&self.fetch_raw_message(folder, uid).await?)
    }

    async fn move_message(
        &mut self,
        from_folder: &str,
        uid: u32,
        to_folder: &str,
    ) -> Result<(), UnkaiError> {
        self.move_messages(from_folder, &[uid], to_folder).await
    }

    async fn move_messages(
        &mut self,
        from_folder: &str,
        uids: &[u32],
        to_folder: &str,
    ) -> Result<(), UnkaiError> {
        let (from, to) = (from_folder.to_string(), to_folder.to_string());
        let uids = uids.to_vec();
        self.write(move |cache, id| {
            check_not_importing(cache)?;
            require_folder(&cache.get_folders(id)?, &to)?;
            if cache.move_local_messages(id, &from, &uids, &to)? {
                Ok(())
            } else {
                Err(UnkaiError::MessageGone)
            }
        })
        .await
    }

    async fn delete_message(&mut self, _folder: &str, _uid: u32) -> Result<(), UnkaiError> {
        Ok(())
    }

    async fn delete_all_messages(&mut self, folder: &str) -> Result<u32, UnkaiError> {
        let folder = folder.to_string();
        self.write(move |cache, id| {
            let count = cache.list_envelope_uids(id, &folder)?.len();
            cache.empty_folder(id, &folder)?;
            Ok(count as u32)
        })
        .await
    }

    async fn create_folder(&mut self, name: &str) -> Result<(), UnkaiError> {
        let name = name.to_string();
        self.write(move |cache, id| {
            let folders = cache.get_folders(id)?;
            check_new_name(&folders, &name)?;
            if let Some(existing) = find(&folders, &name) {
                return Err(already_exists(&existing.name));
            }
            create_parents(cache, id, &folders, &name)?;
            Ok(cache.insert_folder(id, &name)?)
        })
        .await
    }

    /// Unlike on most servers this includes subfolders and all mail.
    async fn delete_folder(&mut self, name: &str) -> Result<(), UnkaiError> {
        let name = name.to_string();
        self.write(move |cache, id| {
            require_folder(&cache.get_folders(id)?, &name)?;
            Ok(cache.remove_folder_tree(id, &name)?)
        })
        .await
    }

    async fn rename_folder(&mut self, from: &str, to: &str) -> Result<(), UnkaiError> {
        let (from, to) = (from.to_string(), to.to_string());
        self.write(move |cache, id| {
            check_not_importing(cache)?;
            let folders = cache.get_folders(id)?;
            require_folder(&folders, &from)?;
            check_new_name(&folders, &to)?;
            // Changing only upper and lower case finds the folder itself.
            if let Some(existing) = find(&folders, &to)
                && existing.name != from
            {
                return Err(already_exists(&existing.name));
            }
            if to.starts_with(&format!("{from}{}", delimiter(&folders))) {
                return Err(UnkaiError::Other(
                    "A folder can't be moved into itself".into(),
                ));
            }
            create_parents(cache, id, &folders, &to)?;
            Ok(cache.rename_folder(id, &from, &to)?)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "archive-test";

    fn archive(folders: &[&str]) -> ArchiveBackend {
        let cache = Cache::open_in_memory().unwrap();
        for name in folders {
            cache.insert_folder(ID, name).unwrap();
        }
        ArchiveBackend::new(ID, &cache)
    }

    async fn names(archive: &mut ArchiveBackend) -> Vec<String> {
        let folders = archive.list_folders().await.unwrap();
        folders.into_iter().map(|f| f.name).collect()
    }

    #[tokio::test]
    async fn creates_folders_with_missing_parents_but_never_twice() {
        let mut archive = archive(&["Inbox"]);
        archive.create_folder("Work/2019/May").await.unwrap();
        assert_eq!(
            names(&mut archive).await,
            ["Inbox", "Work", "Work/2019", "Work/2019/May"]
        );
        for bad in ["inbox", "work/2019", "", " ", "Work/", "/Work", "a//b"] {
            assert!(archive.create_folder(bad).await.is_err(), "{bad:?}");
        }
        assert_eq!(names(&mut archive).await.len(), 4);
    }

    #[tokio::test]
    async fn renames_folders_unless_the_name_is_taken() {
        let mut archive = archive(&["Work", "Work/2019", "Home"]);
        for (from, to) in [
            ("Work", "home"),
            ("Work", "Work/2020"),
            ("Work", " "),
            ("Missing", "Other"),
        ] {
            assert!(archive.rename_folder(from, to).await.is_err(), "{to:?}");
        }
        archive.rename_folder("Work", "WORK").await.unwrap();
        assert_eq!(names(&mut archive).await, ["WORK", "WORK/2019", "Home"]);
    }

    #[tokio::test]
    async fn needs_an_existing_folder_to_delete_or_move_to() {
        let mut archive = archive(&["Work", "Work/2019", "Home"]);
        assert!(archive.delete_folder("Missing").await.is_err());
        assert!(archive.move_messages("Work", &[1], "Nope").await.is_err());
        archive.delete_folder("Work").await.unwrap();
        assert_eq!(names(&mut archive).await, ["Home"]);
    }

    #[tokio::test]
    async fn nothing_moves_while_the_archive_is_copied() {
        let mut archive = archive(&["Work", "Home"]);
        archive.cache.set_import_state(Some("{}")).unwrap();
        assert!(archive.rename_folder("Work", "Job").await.is_err());
        let moved = archive.move_messages("Work", &[1], "Home").await;
        assert!(moved.unwrap_err().to_string().contains("being copied"));
        archive.cache.set_import_state(None).unwrap();
        archive.rename_folder("Work", "Job").await.unwrap();
    }
}
