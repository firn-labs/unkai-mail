//! What each backend can do, answerable without a connection.

use unkai_core::models::Account;
use unkai_core::{UnkaiError, archive_id};

/// Which backend an account is served by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BackendKind {
    Imap,
    Jmap,
    /// A local archive: no server, all mail is already here.
    Archive,
}

/// Everything beyond plain reading that a backend may or may not offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Operation {
    /// Read / starred / answered state of single messages.
    SetFlags,
    MarkFolderRead,
    /// Listing live UIDs and flags, so the cache can drop messages that
    /// vanished and pick up changes made by other clients.
    Reconcile,
    /// Fetching bodies during sync, to decrypt new mail and check
    /// signatures before the user opens anything.
    BackgroundBodies,
    LoadOlder,
    ServerSearch,
    FetchAttachment,
    FetchCalendar,
    Move,
    Archive,
    Delete,
    ClearFolder,
    CreateFolder,
    DeleteFolder,
    RenameFolder,
    /// Storing a complete message, e.g. the copy in Sent.
    Append,
    SaveDraft,
    ExpungeDraft,
}

impl Operation {
    /// Every operation, for tests and capability listings.
    pub const ALL: [Operation; 18] = [
        Operation::SetFlags,
        Operation::MarkFolderRead,
        Operation::Reconcile,
        Operation::BackgroundBodies,
        Operation::LoadOlder,
        Operation::ServerSearch,
        Operation::FetchAttachment,
        Operation::FetchCalendar,
        Operation::Move,
        Operation::Archive,
        Operation::Delete,
        Operation::ClearFolder,
        Operation::CreateFolder,
        Operation::DeleteFolder,
        Operation::RenameFolder,
        Operation::Append,
        Operation::SaveDraft,
        Operation::ExpungeDraft,
    ];

    /// Start of the user-facing "… is not yet implemented" message.
    fn label(self) -> &'static str {
        match self {
            Operation::SetFlags => "Changing message flags",
            Operation::MarkFolderRead => "Marking folders read",
            Operation::Reconcile => "Reconciling folders",
            Operation::BackgroundBodies => "Background message processing",
            Operation::LoadOlder => "Loading older messages",
            Operation::ServerSearch => "Server search",
            Operation::FetchAttachment => "Downloading attachments",
            Operation::FetchCalendar => "Reading calendar invitations",
            Operation::Move => "Moving messages",
            Operation::Archive => "Archiving",
            Operation::Delete => "Deleting messages",
            Operation::ClearFolder => "Clearing folders",
            Operation::CreateFolder => "Creating folders",
            Operation::DeleteFolder => "Deleting folders",
            Operation::RenameFolder => "Renaming folders",
            Operation::Append => "Storing messages",
            Operation::SaveDraft => "Saving drafts",
            Operation::ExpungeDraft => "Expunging drafts",
        }
    }
}

impl BackendKind {
    /// The backend serving `account`.  Archives are known by their ID.
    /// JMAP needs both the opt-in and a server URL; anything else is IMAP.
    pub fn of(account: &Account) -> Self {
        if archive_id::is_archive(&account.id) {
            BackendKind::Archive
        } else if account.use_jmap && account.jmap_url.is_some() {
            BackendKind::Jmap
        } else {
            BackendKind::Imap
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            BackendKind::Imap => "IMAP",
            BackendKind::Jmap => "JMAP",
            BackendKind::Archive => "archive",
        }
    }

    /// The single source of truth for what works where.
    pub fn supports(self, op: Operation) -> bool {
        match self {
            BackendKind::Imap => true,
            BackendKind::Jmap => matches!(
                op,
                Operation::SetFlags
                    | Operation::Reconcile
                    | Operation::FetchAttachment
                    | Operation::FetchCalendar
            ),
            BackendKind::Archive => matches!(
                op,
                Operation::SetFlags
                    | Operation::MarkFolderRead
                    | Operation::LoadOlder
                    | Operation::FetchAttachment
                    | Operation::FetchCalendar
                    | Operation::Move
                    | Operation::Delete
                    | Operation::ClearFolder
                    | Operation::CreateFolder
                    | Operation::DeleteFolder
                    | Operation::RenameFolder
            ),
        }
    }

    /// Is all mail in the cache already, with no server to ask for more?
    pub fn is_local(self) -> bool {
        matches!(self, BackendKind::Archive)
    }

    /// Fail early, before any cache change or network traffic.
    pub fn require(self, op: Operation) -> Result<(), UnkaiError> {
        if self.supports(op) {
            Ok(())
        } else {
            Err(self.unsupported(op))
        }
    }

    pub fn unsupported(self, op: Operation) -> UnkaiError {
        let (label, name) = (op.label(), self.name());
        if self.is_local() {
            return UnkaiError::Other(format!("{label} isn't possible in an archive"));
        }
        UnkaiError::Other(format!(
            "{label} via {name} is not yet implemented — this account uses {name}"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(use_jmap: bool, jmap_url: Option<&str>) -> Account {
        serde_json::from_value(serde_json::json!({
            "id": "a", "display_name": "A", "email": "a@example.com",
            "imap_host": "imap.example.com", "imap_port": 993,
            "smtp_host": "smtp.example.com", "smtp_port": 465,
            "use_jmap": use_jmap, "jmap_url": jmap_url,
        }))
        .expect("minimal account")
    }

    #[test]
    fn jmap_needs_the_flag_and_a_url() {
        let url = Some("https://jmap.example.com");
        assert_eq!(BackendKind::of(&account(true, url)), BackendKind::Jmap);
        assert_eq!(BackendKind::of(&account(true, None)), BackendKind::Imap);
        assert_eq!(BackendKind::of(&account(false, url)), BackendKind::Imap);
    }

    #[test]
    fn imap_supports_everything_and_jmap_reading_and_flags() {
        for op in Operation::ALL {
            assert!(BackendKind::Imap.require(op).is_ok(), "IMAP {op:?}");
            assert_eq!(
                BackendKind::Jmap.supports(op),
                matches!(
                    op,
                    Operation::SetFlags
                        | Operation::Reconcile
                        | Operation::FetchAttachment
                        | Operation::FetchCalendar
                ),
                "JMAP {op:?}"
            );
        }
    }

    #[test]
    fn archives_are_local_and_take_no_new_mail() {
        let mut archive = account(true, Some("https://jmap.example.com"));
        archive.id = archive_id::from_uuid("0f8fad5b-d9cb-469f-a165-70867728950e");
        let kind = BackendKind::of(&archive);
        assert_eq!(kind, BackendKind::Archive);
        assert!(kind.is_local());
        assert!(kind.supports(Operation::Move));
        let err = kind.require(Operation::SaveDraft).unwrap_err();
        assert_eq!(
            err.to_string(),
            "Saving drafts isn't possible in an archive"
        );
    }

    #[test]
    fn unsupported_names_the_action_and_the_backend() {
        let err = BackendKind::Jmap.require(Operation::Delete).unwrap_err();
        assert!(err.to_string().contains(
            "Deleting messages via JMAP is not yet implemented — this account uses JMAP"
        ));
    }
}
