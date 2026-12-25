//! Unkai DAV: what CalDAV and CardDAV have in common (#679).
//!
//! Both are WebDAV with a different body format, so everything that isn't
//! about events or contacts lives here once:
//!
//! - [`client`]: HTTP with the WebDAV methods, sign-in and etag checks
//! - [`discovery`]: finding the user's home on any server
//! - [`collection`]: listing the calendars or address books in it
//! - [`sync`]: "what changed since last time", including the bodies
//! - [`write`]: creating, changing and deleting resources
//! - [`xml`]: reading the server's multistatus answers
//!
//! [`DavService`] holds the differences between the two. A crate on top
//! only picks a service and turns bodies into its own types.

pub mod client;
pub mod collection;
pub mod discovery;
pub mod sync;
pub mod write;
pub mod xml;

/// Which of the two protocols a request is for. The only place that
/// knows how their wire formats differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DavService {
    CalDav,
    CardDav,
}

impl DavService {
    /// Name for log lines and errors.
    pub fn label(self) -> &'static str {
        match self {
            Self::CalDav => "CalDAV",
            Self::CardDav => "CardDAV",
        }
    }

    /// RFC 6764 bootstrap path.
    pub(crate) fn well_known(self) -> &'static str {
        match self {
            Self::CalDav => "/.well-known/caldav",
            Self::CardDav => "/.well-known/carddav",
        }
    }

    pub(crate) fn namespace(self) -> &'static str {
        match self {
            Self::CalDav => "urn:ietf:params:xml:ns:caldav",
            Self::CardDav => "urn:ietf:params:xml:ns:carddav",
        }
    }

    /// Property of the principal that names the user's collections.
    pub(crate) fn home_set(self) -> &'static str {
        match self {
            Self::CalDav => "calendar-home-set",
            Self::CardDav => "addressbook-home-set",
        }
    }

    /// Resource type that marks a collection of this service.
    pub(crate) fn resource_type(self) -> &'static str {
        match self {
            Self::CalDav => "calendar",
            Self::CardDav => "addressbook",
        }
    }

    /// Collections Nextcloud lists next to the real ones:
    ///   - `z-app-generated--…`: birthdays, recent contacts etc.
    ///   - `inbox` / `outbox`: CalDAV scheduling endpoints
    ///   - `trashbin`: deleted calendars (415 on sync-collection)
    ///   - `system`: the address book of all users
    pub(crate) fn is_pseudo_collection(self, name: &str) -> bool {
        name.starts_with("z-app-generated")
            || match self {
                Self::CalDav => matches!(name, "inbox" | "outbox" | "trashbin"),
                Self::CardDav => name == "system",
            }
    }

    /// REPORT that returns many bodies at once.
    pub(crate) fn multiget(self) -> &'static str {
        match self {
            Self::CalDav => "calendar-multiget",
            Self::CardDav => "addressbook-multiget",
        }
    }

    /// Element that holds a body in the answer to a multiget.
    pub(crate) fn data_element(self) -> &'static str {
        match self {
            Self::CalDav => "calendar-data",
            Self::CardDav => "address-data",
        }
    }

    pub(crate) fn content_type(self) -> &'static str {
        match self {
            Self::CalDav => "text/calendar; charset=utf-8",
            Self::CardDav => "text/vcard; charset=utf-8",
        }
    }

    pub(crate) fn file_extension(self) -> &'static str {
        match self {
            Self::CalDav => "ics",
            Self::CardDav => "vcf",
        }
    }
}
