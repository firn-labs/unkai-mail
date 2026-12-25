//! Small protocol-adjacent helpers shared between the Tauri
//! command layer and the MCP mail tools (#440).
//!
//! Both live here (rather than in `unkai-imap` / `unkai-smtp`)
//! because they are pure functions over core models and raw
//! bytes — extracting them avoided giving `unkai-mcp` a copy of
//! logic `src-tauri` already had.

use crate::models::Folder;

/// What a mailbox uses one of its folders for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderRole {
    Drafts,
    Sent,
    Trash,
    Junk,
    Archive,
}

impl FolderRole {
    const ALL: [Self; 5] = [
        Self::Drafts,
        Self::Sent,
        Self::Trash,
        Self::Junk,
        Self::Archive,
    ];

    /// The special-use attribute of RFC 6154.
    pub fn attribute(self) -> &'static str {
        match self {
            Self::Drafts => "\\Drafts",
            Self::Sent => "\\Sent",
            Self::Trash => "\\Trash",
            Self::Junk => "\\Junk",
            Self::Archive => "\\Archive",
        }
    }

    /// Usual names, for servers that don't mark their folders.
    fn names(self) -> &'static [&'static str] {
        match self {
            Self::Drafts => &[
                "drafts",
                "draft",
                "entwürfe",
                "entwurf",
                "brouillons",
                "brouillon",
            ],
            Self::Sent => &[
                "sent",
                "sent items",
                "sent messages",
                "sent mail",
                "sent-mail",
                "gesendet",
                "gesendete elemente",
                "gesendete objekte",
                "envoyés",
                "messages envoyés",
                "éléments envoyés",
            ],
            Self::Trash => &[
                "trash",
                "bin",
                "deleted",
                "deleted items",
                "deleted messages",
                "papierkorb",
                "gelöscht",
                "gelöschte elemente",
                "gelöschte objekte",
                "corbeille",
                "éléments supprimés",
            ],
            Self::Junk => &[
                "junk",
                "junk mail",
                "junk email",
                "junk e-mail",
                "junk-e-mail",
                "spam",
                "bulk mail",
                "courrier indésirable",
                "indésirables",
            ],
            Self::Archive => &[
                "archive",
                "archives",
                "archiv",
                "archivé",
                "archivés",
                "all mail",
                "alle nachrichten",
            ],
        }
    }

    /// The role a folder with this name usually has.
    pub fn of_name(name: &str) -> Option<Self> {
        let name = name.trim().to_lowercase();
        Self::ALL
            .into_iter()
            .find(|role| role.names().contains(&name.as_str()))
    }

    /// The role the server gave a folder.
    pub fn of_attributes(folder: &Folder) -> Option<Self> {
        Self::ALL.into_iter().find(|role| role.marks(folder))
    }

    /// The attributes come with or without the backslash.
    fn marks(self, folder: &Folder) -> bool {
        folder.attributes.iter().any(|a| {
            a.trim_start_matches('\\')
                .eq_ignore_ascii_case(&self.attribute()[1..])
        })
    }

    /// The folder with this role: the one the server marked, else the
    /// topmost one with a usual name.
    ///
    /// Only the whole name counts.  Deleted mail goes there without a
    /// question, so `Cabin` must not pass for `bin`.
    pub fn find(self, folders: &[Folder]) -> Option<String> {
        let usable = || folders.iter().filter(|f| f.can_hold_mail());
        usable()
            .find(|f| self.marks(f))
            .or_else(|| {
                usable()
                    .filter(|f| Self::of_name(f.path().last().unwrap_or_default()) == Some(self))
                    .min_by_key(|f| f.path().count())
            })
            .map(|f| f.name.clone())
    }
}

/// Pull the `Message-ID` header value out of a raw RFC 822 message.
///
/// Returns the bare bracketed form (e.g. `<uuid@host>`) so the
/// caller can hand it straight to `find_uid_by_message_id`, which
/// SEARCHes on the literal header value the IMAP server stored.
///
/// Tolerant of casing variants (`Message-ID:` / `Message-Id:` /
/// `message-id:`) since RFC 5322 header field names are case-
/// insensitive. Folded continuation lines aren't expected for
/// Message-ID values (lettre emits a single short line) but the
/// scanner stops at the first match and bails on the first blank
/// line, which is the conventional header/body separator.
pub fn extract_message_id(raw: &[u8]) -> Option<String> {
    let header_end = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let headers = std::str::from_utf8(&raw[..header_end]).ok()?;
    for line in headers.split("\r\n") {
        let prefix_len = if line.len() >= "Message-ID:".len()
            && line[..="Message-ID:".len() - 1].eq_ignore_ascii_case("Message-ID:")
        {
            "Message-ID:".len()
        } else {
            continue;
        };
        let value = line[prefix_len..].trim();
        if !value.is_empty() {
            return Some(value.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_that_only_hold_subfolders_are_never_picked() {
        // The spellings of the IMAP library and of the protocol.
        for attribute in ["NoSelect", "Extension(\"\\\\NonExistent\")", "\\Noselect"] {
            let container = folder("Drafts", &[attribute]);
            assert!(!container.can_hold_mail(), "{attribute}");
            let folders = [container, folder("Mine/Drafts", &["\\HasNoChildren"])];
            let picked = FolderRole::Drafts.find(&folders);
            assert_eq!(picked.as_deref(), Some("Mine/Drafts"));
        }
    }

    fn folder(name: &str, attributes: &[&str]) -> Folder {
        Folder {
            name: name.into(),
            delimiter: Some("/".into()),
            attributes: attributes.iter().map(|a| a.to_string()).collect(),
            unread_count: None,
        }
    }

    #[test]
    fn drafts_by_special_use_attribute_wins_over_name() {
        let folders = [folder("Drafts", &[]), folder("Oddly-Named", &["\\Drafts"])];
        assert_eq!(
            FolderRole::Drafts.find(&folders).as_deref(),
            Some("Oddly-Named")
        );
    }

    #[test]
    fn a_part_of_a_name_is_not_enough() {
        let folders = ["Cabin", "Robinson", "Presents", "Projects/Trash", "Trash"];
        let folders = folders.map(|name| folder(name, &[]));
        let find = |role: FolderRole| role.find(&folders);
        assert_eq!(find(FolderRole::Trash).as_deref(), Some("Trash"));
        assert_eq!(find(FolderRole::Sent), None);
        assert_eq!(FolderRole::Trash.find(&folders[..3]), None);
    }

    #[test]
    fn a_name_counts_below_a_namespace() {
        let mut sent = folder("INBOX.Sent Items", &[]);
        sent.delimiter = Some(".".into());
        let found = FolderRole::Sent.find(&[sent]);
        assert_eq!(found.as_deref(), Some("INBOX.Sent Items"));
        let all_mail = [folder("[Gmail]/All Mail", &[])];
        assert!(FolderRole::Archive.find(&all_mail).is_some());
    }

    #[test]
    fn drafts_by_localized_name_fallback() {
        let folders = [folder("INBOX", &[]), folder("Entwürfe", &[])];
        assert_eq!(
            FolderRole::Drafts.find(&folders).as_deref(),
            Some("Entwürfe")
        );
        assert_eq!(FolderRole::Drafts.find(&[folder("INBOX", &[])]), None);
    }

    #[test]
    fn message_id_extraction_is_case_insensitive_and_stops_at_body() {
        let raw = b"Subject: hi\r\nmessage-id: <abc@example.com>\r\n\r\nMessage-ID: <not-this@example.com>\r\n";
        assert_eq!(
            extract_message_id(raw).as_deref(),
            Some("<abc@example.com>")
        );
        assert_eq!(extract_message_id(b"Subject: no id\r\n\r\nbody"), None);
    }
}
