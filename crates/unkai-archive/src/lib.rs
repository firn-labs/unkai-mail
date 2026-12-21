//! Read mail archives from files, independent of their format (#658).
//!
//! [`open`] detects the format and returns an [`ArchiveReader`].  Every
//! reader hands out mail as RFC 822 bytes, contacts as vCards,
//! appointments and tasks as iCalendar objects, and notes as plain text,
//! the forms the rest of Unkai already stores, parses and uploads.  To support a new format, add an
//! [`ArchiveFormat`] variant and a module implementing the trait;
//! callers don't change.
//!
//! Readers only ever open the file for reading.  They do blocking file
//! access and are not `Send`, so open and use one inside a single
//! `spawn_blocking` closure.

use std::{fs::File, io, io::Read, path::Path};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

mod codepage;
mod outlook;
mod pst;
mod rtf;

#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    #[error(
        "This file can't be opened because another program is using it. Close Outlook and try again."
    )]
    InUse,
    #[error("This file format isn't supported: {0}")]
    Unsupported(String),
    #[error("Outlook downloaded only the header of this mail")]
    HeaderOnly,
    #[error("The file is damaged or incomplete: {0}")]
    Damaged(String),
    #[error("The file can't be read: {0}")]
    Io(#[source] io::Error),
}

impl From<io::Error> for ArchiveError {
    fn from(e: io::Error) -> Self {
        // Windows: ERROR_SHARING_VIOLATION and ERROR_LOCK_VIOLATION.
        // The codes mean something else on other systems.
        if cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33)) {
            return Self::InUse;
        }
        match e.kind() {
            io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof => {
                Self::Damaged(e.to_string())
            }
            _ => Self::Io(e),
        }
    }
}

/// File formats Unkai can read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArchiveFormat {
    /// Outlook data file.
    Pst,
    /// Offline copy of a mailbox, kept by Outlook.
    Ost,
}

impl ArchiveFormat {
    pub const ALL: &[Self] = &[Self::Pst, Self::Ost];

    /// File extensions, for the "open file" dialog.
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::Pst => &["pst"],
            Self::Ost => &["ost"],
        }
    }

    /// Recognise a file by its content.  Extensions can be wrong.
    pub fn detect(path: &Path) -> Result<Self, ArchiveError> {
        let mut head = Vec::new();
        File::open(path)?.take(64).read_to_end(&mut head)?;
        pst::detect(&head)?.ok_or_else(|| {
            ArchiveError::Unsupported("it is not an Outlook data file (.pst or .ost)".into())
        })
    }
}

/// What a folder or an item holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    Mail,
    Contact,
    Event,
    Task,
    Note,
    Other,
}

/// Identifies a folder within one open reader.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FolderId(pub u32);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchiveFolder {
    pub id: FolderId,
    /// `None` for folders at the top level.
    pub parent: Option<FolderId>,
    pub name: String,
    pub kind: ItemKind,
    pub item_count: u32,
}

/// One mail, ready to store or to upload to a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchivedMail {
    /// The complete message in RFC 822 form.
    pub raw: Vec<u8>,
    /// When it arrived, or was sent if it never arrived anywhere.
    pub date: Option<DateTime<Utc>>,
    pub is_read: bool,
    pub is_flagged: bool,
    pub is_answered: bool,
    pub is_draft: bool,
    /// Names of attachments the file mentions but whose content could
    /// not be read, e.g. links to files on a server.
    pub missing_attachments: Vec<String>,
}

/// A short note in plain text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchivedNote {
    /// Usually the first line of the content.  Can be empty.
    pub title: String,
    pub content: String,
    pub category: Option<String>,
    pub modified: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArchiveItem {
    Mail(Box<ArchivedMail>),
    /// A vCard.  Its UID is empty if the file has none.
    Contact(String),
    /// A vCard for a group of contacts, with `mailto:` members.
    ContactGroup(String),
    /// An iCalendar object with one event.  If it recurs, its changed
    /// occurrences are included.  It has no participants.
    Event(String),
    /// An iCalendar object with one task.  It never recurs: of a series
    /// it is the task that is due next.
    Task(String),
    Note(ArchivedNote),
    /// Recognised, but not converted yet.
    Unconverted(ItemKind),
}

impl ArchiveItem {
    pub fn kind(&self) -> ItemKind {
        match self {
            Self::Mail(_) => ItemKind::Mail,
            Self::Contact(_) | Self::ContactGroup(_) => ItemKind::Contact,
            Self::Event(_) => ItemKind::Event,
            Self::Task(_) => ItemKind::Task,
            Self::Note(_) => ItemKind::Note,
            Self::Unconverted(kind) => *kind,
        }
    }
}

/// Items of one folder.  Stop early by dropping it.  An `Err` concerns
/// one item only, the iteration continues after it.
pub type Items<'a> = Box<dyn Iterator<Item = Result<ArchiveItem, ArchiveError>> + 'a>;

pub trait ArchiveReader {
    fn format(&self) -> ArchiveFormat;

    /// Name stored in the file, if it has one.
    fn title(&self) -> Option<&str>;

    /// All folders, parents before their children.
    fn folders(&self) -> &[ArchiveFolder];

    /// Folders that exist but could not be read.
    fn unreadable_folders(&self) -> usize;

    /// Read the items of a folder one at a time, without subfolders.
    fn items(&self, folder: FolderId) -> Result<Items<'_>, ArchiveError>;
}

/// Open an archive, whatever its format.
pub fn open(path: &Path) -> Result<Box<dyn ArchiveReader>, ArchiveError> {
    match ArchiveFormat::detect(path)? {
        format @ (ArchiveFormat::Pst | ArchiveFormat::Ost) => {
            Ok(Box::new(pst::PstReader::open(path, format)?))
        }
    }
}
