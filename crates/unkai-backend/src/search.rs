//! Searching several folders on the server as if they were one (#707).
//!
//! A backend searches one folder at a time, and a UID only counts there.
//! So a search remembers a position per folder, and each page is merged
//! from all of them by date.

use serde::{Deserialize, Serialize};
use unkai_core::UnkaiError;
use unkai_core::mail_util::FolderRole;
use unkai_core::models::{EmailEnvelope, Folder};
use unkai_core::search::MailQuery;

use crate::MailBackend;

/// Hits to ask each folder for if there are several.  Most of them end up
/// on a later page and are fetched again there.
const HITS_PER_FOLDER: u32 = 50;

/// Where the search goes on in one folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchPosition {
    pub folder: String,
    /// Only hits below this UID are left, `None` for all.
    pub before_uid: Option<u32>,
}

#[derive(Debug, Default, Serialize)]
pub struct SearchPage {
    /// Newest first.
    pub envelopes: Vec<EmailEnvelope>,
    /// What to pass for the next page.  Empty at the end.
    pub next: Vec<SearchPosition>,
    /// Folders the server refused to search.  They are left out from here
    /// on, and the user should know.
    pub failed_folders: Vec<String>,
}

/// The folders a new search covers, the same as in the local search:
/// `in:` beats the folder chosen in the UI, and `None` there means all.
pub fn search_start(
    query: &MailQuery,
    chosen: Option<&str>,
    folders: &[Folder],
) -> Vec<SearchPosition> {
    let names = folders
        .iter()
        .filter(|f| f.can_hold_mail())
        .map(|f| f.name.as_str());
    let names: Vec<&str> = match (&query.folder, chosen) {
        (Some(wanted), _) => names.filter(|n| n.eq_ignore_ascii_case(wanted)).collect(),
        (None, Some(chosen)) if !query.any_folder => vec![chosen],
        _ => names.collect(),
    };
    let start = |folder: &str| SearchPosition {
        folder: folder.to_string(),
        before_uid: None,
    };
    names.into_iter().map(start).collect()
}

/// What one folder contributes to a page.
struct Found {
    position: SearchPosition,
    /// Lowest UID first, so that the next one is at the end.
    hits: Vec<EmailEnvelope>,
    /// Where the folder goes on after these, `1` if it doesn't.
    next_before_uid: u32,
}

impl Found {
    /// All fetched hits are used, but the folder has more of them.
    fn ran_out(&self) -> bool {
        self.hits.is_empty() && self.next_before_uid > 1
    }

    fn rest(mut self) -> Option<SearchPosition> {
        if self.ran_out() {
            self.position.before_uid = Some(self.next_before_uid);
        } else if self.hits.is_empty() {
            return None;
        }
        Some(self.position)
    }
}

/// The next page of hits, at most `limit`.  It can have fewer although
/// there are more, so only an empty `next` is the end.
///
/// A folder that can't be searched doesn't stop the others.  It is an error
/// if none can, or if the connection is gone.
pub async fn search_folders(
    backend: &mut dyn MailBackend,
    query: &MailQuery,
    mut positions: Vec<SearchPosition>,
    limit: u32,
) -> Result<SearchPage, UnkaiError> {
    let limit = limit.max(1);
    let mut page = SearchPage::default();
    loop {
        let per_folder = match positions.len() {
            0 | 1 => limit,
            _ => limit.min(HITS_PER_FOLDER),
        };
        let mut found = Vec::with_capacity(positions.len());
        let mut refused = None;
        for position in positions {
            let batch = backend
                .search_envelopes(&position.folder, query, position.before_uid, per_folder)
                .await;
            match batch {
                Ok(batch) => {
                    let mut hits = batch.envelopes;
                    hits.sort_unstable_by_key(|e| e.uid);
                    found.push(Found {
                        position,
                        hits,
                        next_before_uid: batch.next_before_uid,
                    });
                }
                Err(e @ (UnkaiError::Network(_) | UnkaiError::Auth(_))) => return Err(e),
                Err(e) => {
                    tracing::warn!("could not search '{}': {e}", position.folder);
                    page.failed_folders.push(position.folder);
                    refused = Some(e);
                }
            }
        }
        if let (true, Some(e)) = (found.is_empty(), refused) {
            return Err(e);
        }
        // If a folder ran out, its next hit could be newer than all others.
        while page.envelopes.len() < limit as usize && !found.iter().any(Found::ran_out) {
            let newest = found
                .iter_mut()
                .filter(|f| !f.hits.is_empty())
                .max_by_key(|f| f.hits.last().map(|e| e.date));
            let Some((folder, hit)) = newest.and_then(|f| f.hits.pop().map(|hit| (f, hit))) else {
                break;
            };
            folder.position.before_uid = Some(hit.uid);
            page.envelopes.push(hit);
        }
        positions = found.into_iter().filter_map(Found::rest).collect();
        // All hits of a batch can have disappeared meanwhile.
        if !page.envelopes.is_empty() || positions.is_empty() {
            page.next = positions;
            // Within a folder the hits are in the order of their UIDs.
            page.envelopes.sort_by_key(|e| std::cmp::Reverse(e.date));
            return Ok(page);
        }
    }
}

/// Where a mail is on the server, as folder and UID.  `message_id` has no
/// angle brackets.
///
/// For mail that was received: drafts, junk and deleted mail are left out.
/// Looks into one folder after the other and stops at the first hit, so
/// it starts where the mail most likely is.  A folder that can't be
/// searched doesn't stop it, a lost connection does.
pub async fn find_by_message_id(
    backend: &mut dyn MailBackend,
    folders: &[Folder],
    message_id: &str,
) -> Result<Option<(String, u32)>, UnkaiError> {
    let id = format!("<{message_id}>");
    for folder in folders_with_received_mail(folders) {
        match backend.find_uid_by_message_id(folder, &id).await {
            Ok(Some(uid)) => return Ok(Some((folder.to_string(), uid))),
            Ok(None) => {}
            Err(e @ (UnkaiError::Network(_) | UnkaiError::Auth(_))) => return Err(e),
            Err(e) => tracing::warn!("could not search '{folder}': {e}"),
        }
    }
    Ok(None)
}

/// The inbox first and the sent mail last.
fn folders_with_received_mail(folders: &[Folder]) -> Vec<&str> {
    let without =
        [FolderRole::Drafts, FolderRole::Junk, FolderRole::Trash].map(|role| role.find(folders));
    let sent = FolderRole::Sent.find(folders);
    let mut names: Vec<&str> = folders
        .iter()
        .filter(|f| f.can_hold_mail())
        .map(|f| f.name.as_str())
        .filter(|name| !without.iter().flatten().any(|w| w == name))
        .collect();
    names.sort_by_key(|name| {
        if name.eq_ignore_ascii_case("INBOX") {
            0
        } else if sent.as_deref() == Some(*name) {
            2
        } else {
            1
        }
    });
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str, attributes: &[&str]) -> Folder {
        Folder {
            name: name.into(),
            delimiter: Some("/".into()),
            attributes: attributes.iter().map(ToString::to_string).collect(),
            unread_count: None,
        }
    }

    #[test]
    fn received_mail_is_looked_for_in_the_inbox_first() {
        let folders = [
            folder("Drafts", &["\\Drafts"]),
            folder("Sent", &["\\Sent"]),
            folder("Trash", &[]),
            folder("Spam", &[]),
            folder("Work", &[]),
            folder("Lists", &["NoSelect"]),
            folder("INBOX", &[]),
        ];
        assert_eq!(
            folders_with_received_mail(&folders),
            ["INBOX", "Work", "Sent"]
        );
    }

    #[test]
    fn the_same_folders_as_in_the_local_search() {
        let folders = [
            folder("INBOX", &[]),
            folder("Sent", &[]),
            folder("Lists", &["NoSelect"]),
        ];
        let start = |query: &str, chosen| {
            let positions = search_start(&MailQuery::parse(query), chosen, &folders);
            assert!(positions.iter().all(|p| p.before_uid.is_none()));
            let names = positions.into_iter().map(|p| p.folder);
            names.collect::<Vec<_>>()
        };
        assert_eq!(start("x", Some("INBOX")), ["INBOX"]);
        assert_eq!(start("x", None), ["INBOX", "Sent"]);
        assert_eq!(start("x in:anywhere", Some("INBOX")), ["INBOX", "Sent"]);
        assert_eq!(start("x in:sent", Some("INBOX")), ["Sent"]);
        assert_eq!(start("x in:sent", None), ["Sent"]);
        assert!(start("x in:nowhere", Some("INBOX")).is_empty());
    }
}
