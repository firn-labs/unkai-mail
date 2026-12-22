//! Unkai DAV: what CalDAV and CardDAV have in common (#679).
//!
//! Both are WebDAV with a different body format, so everything that isn't
//! about events or contacts lives here once:
//!
//! - [`client`]: HTTP with the WebDAV methods, sign-in and etag checks
//! - [`discovery`]: finding the user's collections on any server
//! - [`sync`]: "what changed since last time", including the bodies
//! - [`write`]: names and results of new and changed resources
//! - [`xml`]: reading the server's multistatus answers
//!
//! [`DavService`] holds the differences between the two. A crate on top
//! only picks a service and turns bodies into its own types.

pub mod client;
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
