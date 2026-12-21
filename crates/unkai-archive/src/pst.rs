//! Outlook data files (`.pst`), both the Unicode format and the ANSI
//! format from before Outlook 2003, and the offline copies Outlook keeps
//! of a mailbox on a server (`.ost`).

use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{BufReader, Read},
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    rc::Rc,
};

use chrono::{DateTime, Utc};
use mail_parser::decoders::html::html_to_text;
use outlook_pst::{
    AnsiPstFile, UnicodePstFile,
    ltp::{prop_context::PropertyValue, table_context::TableContext},
    messaging::{
        attachment::AttachmentData,
        message::Message,
        named_prop::{NamedPropertyGuid, NamedPropertyId, PS_PUBLIC_STRINGS},
        store::{AnsiStore, Store, UnicodeStore},
    },
    ndb::node_id::NodeId,
};

use crate::{
    ArchiveError, ArchiveFolder, ArchiveFormat, ArchiveItem, ArchiveReader, ArchivedMail, FolderId,
    ItemKind, Items, codepage,
    outlook::{
        Address, Attachment, Content, OutlookMessage, RecipientKind, contact, event,
        item::{Item, Prop, Set},
        note, subject, task,
    },
    rtf::{self, RtfBody},
};

/// Mails attached to mails attached to mails …
const MAX_NESTING: usize = 8;
const MAX_FOLDER_DEPTH: usize = 64;
/// `NID_ROOT_FOLDER`, the same in every file.
const ROOT_FOLDER: u32 = 0x122;

/// MAPI property IDs.
mod tag {
    pub const MESSAGE_CLASS: u16 = 0x001A;
    pub const SUBJECT: u16 = 0x0037;
    pub const CLIENT_SUBMIT_TIME: u16 = 0x0039;
    pub const FROM_NAME: u16 = 0x0042;
    pub const FROM_TYPE: u16 = 0x0064;
    pub const FROM_EMAIL: u16 = 0x0065;
    pub const TRANSPORT_HEADERS: u16 = 0x007D;
    pub const RECIPIENT_TYPE: u16 = 0x0C15;
    pub const SENDER_NAME: u16 = 0x0C1A;
    pub const SENDER_TYPE: u16 = 0x0C1E;
    pub const SENDER_EMAIL: u16 = 0x0C1F;
    pub const DELIVERY_TIME: u16 = 0x0E06;
    pub const MESSAGE_FLAGS: u16 = 0x0E07;
    pub const BODY: u16 = 0x1000;
    pub const RTF: u16 = 0x1009;
    pub const HTML: u16 = 0x1013;
    pub const MESSAGE_ID: u16 = 0x1035;
    pub const REFERENCES: u16 = 0x1039;
    pub const IN_REPLY_TO: u16 = 0x1042;
    pub const LAST_VERB: u16 = 0x1081;
    pub const FLAG_STATUS: u16 = 0x1090;
    pub const DISPLAY_NAME: u16 = 0x3001;
    pub const ADDRESS_TYPE: u16 = 0x3002;
    pub const EMAIL: u16 = 0x3003;
    pub const CREATION_TIME: u16 = 0x3007;
    pub const CONTENT_COUNT: u16 = 0x3602;
    pub const SUBFOLDERS: u16 = 0x360A;
    pub const CONTAINER_CLASS: u16 = 0x3613;
    pub const ATTACH_SHORT_NAME: u16 = 0x3704;
    pub const ATTACH_LONG_NAME: u16 = 0x3707;
    pub const ATTACH_MIME: u16 = 0x370E;
    pub const ATTACH_CONTENT_ID: u16 = 0x3712;
    pub const IS_CONTACT_PHOTO: u16 = 0x7FFF;
    pub const SMTP: u16 = 0x39FE;
    pub const INTERNET_CODE_PAGE: u16 = 0x3FDE;
    pub const MESSAGE_CODE_PAGE: u16 = 0x3FFD;
    pub const SENDER_SMTP: u16 = 0x5D01;
    pub const FROM_SMTP: u16 = 0x5D02;
}

/// Is this the start of an Outlook file, and of which kind?  An error
/// means it is one that can't be read.
pub fn detect(head: &[u8]) -> Result<Option<ArchiveFormat>, ArchiveError> {
    if !head.starts_with(b"!BDN") {
        return Ok(None);
    }
    match head.get(8..10) {
        Some(b"SM") => Ok(Some(ArchiveFormat::Pst)),
        Some(b"SO") => Ok(Some(ArchiveFormat::Ost)),
        _ => Err(ArchiveError::Damaged(
            "the file header is incomplete".into(),
        )),
    }
}

pub struct PstReader {
    format: ArchiveFormat,
    store: Rc<dyn Store>,
    title: Option<String>,
    folders: Vec<ArchiveFolder>,
    /// Same order as `folders`.
    nodes: Vec<NodeId>,
    unreadable_folders: usize,
    names: Names,
}

/// The numbers this file uses for named properties.
type Names = HashMap<Prop, u16>;

impl PstReader {
    pub fn open(path: &Path, format: ArchiveFormat) -> Result<Self, ArchiveError> {
        let mut head = [0; 12];
        File::open(path)?.read_exact(&mut head)?;
        let version = u16::from_le_bytes([head[10], head[11]]);

        // Not `open_store`: that also opens the file for writing.
        let file = Box::new(BufReader::new(File::open(path)?));
        guarded(|| {
            let store: Rc<dyn Store> = match version {
                14 | 15 => AnsiStore::read(Rc::new(AnsiPstFile::read_from(file)?))?,
                _ => UnicodeStore::read(Rc::new(UnicodePstFile::read_from(file)?))?,
            };
            Self::read_folders(store, format)
        })
    }

    fn read_folders(store: Rc<dyn Store>, format: ArchiveFormat) -> Result<Self, ArchiveError> {
        let title = store
            .properties()
            .get(tag::DISPLAY_NAME)
            .and_then(|v| string(v, codepage::DEFAULT))
            .filter(|title| !title.trim().is_empty());
        // Mail needs none of them, so it can be read in any case.
        let names = guarded(|| read_names(store.as_ref())).unwrap_or_else(|e| {
            tracing::warn!("The names of properties can't be read: {e}");
            Names::new()
        });
        let mut reader = Self {
            format,
            store,
            names,
            title,
            folders: Vec::new(),
            nodes: Vec::new(),
            unreadable_folders: 0,
        };
        let roots = reader.mail_roots()?;
        let mut seen: HashSet<u32> = roots.iter().copied().map(u32::from).collect();
        let mut failed = None;
        for root in roots {
            match guarded(|| reader.subfolders(root)) {
                Ok(nodes) => {
                    for node in nodes {
                        reader.add_folder(node, None, 0, &mut seen);
                    }
                }
                Err(e) => {
                    tracing::warn!("Can't list the main folders: {e}");
                    reader.unreadable_folders += 1;
                    failed = Some(e);
                }
            }
        }
        match failed {
            Some(e) if reader.folders.is_empty() => Err(e),
            _ => Ok(reader),
        }
    }

    /// The folders whose subfolders the user sees in Outlook.
    fn mail_roots(&self) -> Result<Vec<NodeId>, ArchiveError> {
        if let Ok(id) = self.store.properties().ipm_sub_tree_entry_id() {
            return Ok(vec![id.node_id()]);
        }
        if self.format == ArchiveFormat::Pst {
            return Err(ArchiveError::Damaged("the main folder is missing".into()));
        }
        // An offline file has one branch for the mailbox and one for
        // public folders.  The names of the branches are translated, the
        // name of the folder inside them is not.
        let mut roots = Vec::new();
        for branch in self.subfolders(NodeId::from(ROOT_FOLDER))? {
            // Some of them are searches and have no subfolders.
            for node in guarded(|| self.subfolders(branch)).unwrap_or_default() {
                let folder = guarded(|| self.describe(node, FolderId(0), None));
                if folder.is_ok_and(|f| f.name == "IPM_SUBTREE") {
                    roots.push(node);
                }
            }
        }
        if roots.is_empty() {
            return Err(ArchiveError::Damaged("the main folder is missing".into()));
        }
        Ok(roots)
    }

    fn subfolders(&self, node: NodeId) -> Result<Vec<NodeId>, ArchiveError> {
        let id = self.store.properties().make_entry_id(node)?;
        let folder = self.store.open_folder(&id)?;
        let has_subfolders = matches!(
            folder.properties().get(tag::SUBFOLDERS),
            Some(PropertyValue::Boolean(true))
        );
        folder_rows(folder.hierarchy_table(), has_subfolders)
    }

    fn add_folder(
        &mut self,
        node: NodeId,
        parent: Option<FolderId>,
        depth: usize,
        seen: &mut HashSet<u32>,
    ) {
        // A damaged file could link a folder into itself.
        if depth > MAX_FOLDER_DEPTH || !seen.insert(u32::from(node)) {
            return;
        }
        let id = FolderId(self.folders.len() as u32);
        match guarded(|| self.describe(node, id, parent)) {
            Ok(folder) => {
                self.folders.push(folder);
                self.nodes.push(node);
            }
            Err(e) => {
                tracing::warn!("Skipping a folder that can't be read: {e}");
                self.unreadable_folders += 1;
                return;
            }
        }
        match guarded(|| self.subfolders(node)) {
            Ok(children) => {
                for child in children {
                    self.add_folder(child, Some(id), depth + 1, seen);
                }
            }
            Err(e) => {
                tracing::warn!("Can't list the subfolders of a folder: {e}");
                self.unreadable_folders += 1;
            }
        }
    }

    fn describe(
        &self,
        node: NodeId,
        id: FolderId,
        parent: Option<FolderId>,
    ) -> Result<ArchiveFolder, ArchiveError> {
        let entry = self.store.properties().make_entry_id(node)?;
        let folder = self.store.open_folder(&entry)?;
        let p = folder.properties();
        let text = |id| p.get(id).and_then(|v| string(v, codepage::DEFAULT));
        Ok(ArchiveFolder {
            id,
            parent,
            name: text(tag::DISPLAY_NAME).unwrap_or_default(),
            kind: folder_kind(&text(tag::CONTAINER_CLASS).unwrap_or_default()),
            item_count: p
                .get(tag::CONTENT_COUNT)
                .and_then(integer)
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(0),
        })
    }

    fn item(&self, node: NodeId) -> Result<ArchiveItem, ArchiveError> {
        let id = self.store.properties().make_entry_id(node)?;
        let message = self.store.open_message(&id, None)?;
        let p = Properties::of(message.as_ref());
        let kind = item_kind(&p.string(tag::MESSAGE_CLASS).unwrap_or_default());
        match kind {
            ItemKind::Mail => {}
            ItemKind::Other => return Ok(ArchiveItem::Unconverted(kind)),
            kind => return self.groupware_item(&message, &p, kind),
        }
        let flags = p.integer(tag::MESSAGE_FLAGS).unwrap_or(0);
        let mail = read_message(&message, 0);
        if self.is_header_only(&p, &mail) {
            return Err(ArchiveError::HeaderOnly);
        }
        Ok(ArchiveItem::Mail(Box::new(ArchivedMail {
            raw: mail.to_rfc822(),
            date: p
                .time(tag::DELIVERY_TIME)
                .or_else(|| p.time(tag::CLIENT_SUBMIT_TIME))
                .or_else(|| p.time(tag::CREATION_TIME)),
            is_read: flags & 0x01 != 0,
            is_draft: flags & 0x08 != 0,
            is_flagged: p.integer(tag::FLAG_STATUS) == Some(2),
            // Replied, or replied to all.
            is_answered: matches!(p.integer(tag::LAST_VERB), Some(102 | 103)),
            missing_attachments: mail.missing_attachments,
        })))
    }

    /// Outlook can be set to download only the headers of new mail.  The
    /// mark alone is no reason to leave out a mail that has content.
    fn is_header_only(&self, p: &Properties<'_>, mail: &OutlookMessage) -> bool {
        const HEADER_ITEM: Prop = Prop::Named(Set::Common, 0x8578);
        let marked = NamedProperties {
            p,
            names: &self.names,
        }
        .integer(HEADER_ITEM)
        .is_some_and(|n| n != 0);
        marked
            && mail.text.is_none()
            && mail.html.is_none()
            && mail.attachments.is_empty()
            && mail.missing_attachments.is_empty()
    }

    /// Anything but mail.
    fn groupware_item(
        &self,
        message: &Rc<dyn Message>,
        p: &Properties<'_>,
        kind: ItemKind,
    ) -> Result<ArchiveItem, ArchiveError> {
        let item = NamedProperties {
            p,
            names: &self.names,
        };
        let (text, html) = p.body();
        let body = text.or_else(|| Some(html_to_text(&html?)));
        match kind {
            ItemKind::Event => return event::event_to_ics(&item, body).map(ArchiveItem::Event),
            ItemKind::Task => return Ok(ArchiveItem::Task(task::task_to_ics(&item, body))),
            ItemKind::Note => return Ok(ArchiveItem::Note(note::read_note(&item, body))),
            _ => {}
        }
        let class = p.string(tag::MESSAGE_CLASS).unwrap_or_default();
        if class.to_ascii_lowercase().starts_with("ipm.distlist") {
            return Ok(ArchiveItem::ContactGroup(contact::group_to_vcard(
                &item, body,
            )));
        }
        let photo = contact_photo(message);
        Ok(ArchiveItem::Contact(contact::contact_to_vcard(
            &item,
            body,
            photo.as_deref(),
        )))
    }
}

fn read_names(store: &dyn Store) -> Result<Names, ArchiveError> {
    let map = store.named_property_map()?;
    let guids = map.properties().stream_guid()?;
    // All of Outlook's own sets look like {0006xxxx-0000-0000-C000-…}.
    let set = |guid| match guid {
        NamedPropertyGuid::PublicStrings => Some(Set::PublicStrings),
        NamedPropertyGuid::GuidIndex(index) => {
            let guid = guids.get(usize::from(index))?;
            match (guid.data1(), guid.data4()[0]) {
                (0x0006_2002, 0xC0) => Some(Set::Appointment),
                (0x0006_2003, 0xC0) => Some(Set::Task),
                (0x0006_2004, 0xC0) => Some(Set::Address),
                (0x0006_2008, 0xC0) => Some(Set::Common),
                (0x6ED8_DA90, 0x98) => Some(Set::Meeting),
                (id, _) if id == PS_PUBLIC_STRINGS.data1() => Some(Set::PublicStrings),
                _ => None,
            }
        }
        _ => None,
    };
    let mut names = Names::new();
    for entry in map.properties().stream_entry()? {
        let Some(set) = set(entry.guid()) else {
            continue;
        };
        let prop = match entry.id() {
            NamedPropertyId::Number(id) => Prop::Named(set, id),
            // The only text we look for.
            NamedPropertyId::StringOffset(offset) => {
                match map.properties().lookup_string(offset)?.to_string().as_str() {
                    "Keywords" => Prop::Text(set, "Keywords"),
                    _ => continue,
                }
            }
        };
        names.insert(prop, entry.prop_id());
    }
    Ok(names)
}

fn contact_photo(message: &Rc<dyn Message>) -> Option<Vec<u8>> {
    row_ids(message.attachment_table())
        .into_iter()
        .find_map(|node| {
            let attachment = message.clone().open_attachment(node).ok()?;
            let is_photo = attachment.properties().get(tag::IS_CONTACT_PHOTO);
            match (is_photo, attachment.data()) {
                (Some(PropertyValue::Boolean(true)), Some(AttachmentData::Binary(data))) => {
                    Some(data.buffer().to_vec())
                }
                _ => None,
            }
        })
}

impl ArchiveReader for PstReader {
    fn format(&self) -> ArchiveFormat {
        self.format
    }

    fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    fn folders(&self) -> &[ArchiveFolder] {
        &self.folders
    }

    fn unreadable_folders(&self) -> usize {
        self.unreadable_folders
    }

    fn items(&self, folder: FolderId) -> Result<Items<'_>, ArchiveError> {
        let node = *self
            .nodes
            .get(folder.0 as usize)
            .ok_or_else(|| ArchiveError::Damaged("unknown folder".into()))?;
        let rows = guarded(|| {
            let id = self.store.properties().make_entry_id(node)?;
            let folder = self.store.open_folder(&id)?;
            let count = folder.properties().get(tag::CONTENT_COUNT);
            let has_items = count.and_then(integer).is_some_and(|n| n > 0);
            folder_rows(folder.contents_table(), has_items)
        })?;
        Ok(Box::new(
            rows.into_iter().map(|node| guarded(|| self.item(node))),
        ))
    }
}

/// The parser checks its input, but a damaged file might still make it
/// panic.  That must cost one item, not the whole import.
fn guarded<T>(read: impl FnOnce() -> Result<T, ArchiveError>) -> Result<T, ArchiveError> {
    catch_unwind(AssertUnwindSafe(read))
        .unwrap_or_else(|_| Err(ArchiveError::Damaged("unexpected content".into())))
}

/// The parser returns no table if it can't read it.  Without this check
/// a damaged folder would look like an empty one.
fn folder_rows(
    table: Option<&Rc<dyn TableContext>>,
    has_rows: bool,
) -> Result<Vec<NodeId>, ArchiveError> {
    if table.is_none() && has_rows {
        return Err(ArchiveError::Damaged(
            "the list of a folder's content is unreadable".into(),
        ));
    }
    Ok(row_ids(table))
}

fn row_ids(table: Option<&Rc<dyn TableContext>>) -> Vec<NodeId> {
    table
        .map(|t| {
            t.rows_matrix()
                .map(|row| NodeId::from(u32::from(row.id())))
                .collect()
        })
        .unwrap_or_default()
}

fn read_message(message: &Rc<dyn Message>, nesting: usize) -> OutlookMessage {
    let p = Properties::of(message.as_ref());
    let sender = p.address(
        tag::SENDER_NAME,
        tag::SENDER_TYPE,
        tag::SENDER_EMAIL,
        tag::SENDER_SMTP,
    );
    let (text, html) = p.body();
    let mut out = OutlookMessage {
        class: p.string(tag::MESSAGE_CLASS).unwrap_or_default(),
        headers: p.string(tag::TRANSPORT_HEADERS),
        subject: p.string(tag::SUBJECT).map(subject).unwrap_or_default(),
        from: p
            .address(
                tag::FROM_NAME,
                tag::FROM_TYPE,
                tag::FROM_EMAIL,
                tag::FROM_SMTP,
            )
            .or_else(|| sender.clone()),
        sender,
        recipients: recipients(message.as_ref(), p.code_page),
        date: p
            .time(tag::CLIENT_SUBMIT_TIME)
            .or_else(|| p.time(tag::DELIVERY_TIME))
            .or_else(|| p.time(tag::CREATION_TIME)),
        message_id: p.string(tag::MESSAGE_ID),
        in_reply_to: p.string(tag::IN_REPLY_TO),
        references: p.string(tag::REFERENCES),
        text,
        html,
        ..Default::default()
    };
    read_attachments(message, p.code_page, nesting, &mut out);
    out
}

fn read_attachments(
    message: &Rc<dyn Message>,
    code_page: u32,
    nesting: usize,
    out: &mut OutlookMessage,
) {
    for node in row_ids(message.attachment_table()) {
        let attachment = match message.clone().open_attachment(node) {
            Ok(attachment) => attachment,
            Err(e) => {
                tracing::warn!("Can't read an attachment: {e}");
                out.missing_attachments.push(String::new());
                continue;
            }
        };
        let p = attachment.properties();
        let text = |id| {
            p.get(id)
                .and_then(|v| string(v, code_page))
                .filter(|s| !s.is_empty())
        };
        let name = text(tag::ATTACH_LONG_NAME)
            .or_else(|| text(tag::ATTACH_SHORT_NAME))
            .or_else(|| text(tag::DISPLAY_NAME))
            .unwrap_or_default();
        let content = match attachment.data() {
            Some(AttachmentData::Binary(data)) => Content::Bytes(data.buffer().to_vec()),
            Some(AttachmentData::Message(inner)) if nesting < MAX_NESTING => {
                let inner = read_message(inner, nesting + 1);
                out.missing_attachments
                    .extend(inner.missing_attachments.iter().cloned());
                Content::Message(Box::new(inner))
            }
            _ => {
                out.missing_attachments.push(name);
                continue;
            }
        };
        out.attachments.push(Attachment {
            name,
            mime_type: text(tag::ATTACH_MIME),
            content_id: text(tag::ATTACH_CONTENT_ID)
                .map(|id| id.trim_matches(['<', '>']).to_string()),
            content,
        });
    }
}

fn recipients(message: &dyn Message, code_page: u32) -> Vec<(RecipientKind, Address)> {
    let Some(table) = message.recipient_table() else {
        return Vec::new();
    };
    let context = table.context();
    table
        .rows_matrix()
        .filter_map(|row| {
            let values = row.columns(context).ok()?;
            let get = |id: u16| {
                let (column, value) = context
                    .columns()
                    .iter()
                    .zip(&values)
                    .find(|(column, _)| column.prop_id() == id)?;
                table.read_column(value.as_ref()?, column.prop_type()).ok()
            };
            let text = |id| get(id).and_then(|v| string(&v, code_page));
            let kind = match get(tag::RECIPIENT_TYPE).as_ref().and_then(integer) {
                Some(2) => RecipientKind::Cc,
                Some(3) => RecipientKind::Bcc,
                _ => RecipientKind::To,
            };
            let address = address(
                text(tag::DISPLAY_NAME),
                text(tag::ADDRESS_TYPE),
                text(tag::EMAIL),
                text(tag::SMTP),
            )?;
            Some((kind, address))
        })
        .collect()
}

struct Properties<'a> {
    message: &'a dyn Message,
    /// For strings not stored as Unicode.
    code_page: u32,
}

impl<'a> Properties<'a> {
    fn of(message: &'a dyn Message) -> Self {
        let mut p = Self {
            message,
            code_page: codepage::DEFAULT,
        };
        p.code_page = p
            .unsigned(tag::MESSAGE_CODE_PAGE)
            .or_else(|| p.unsigned(tag::INTERNET_CODE_PAGE))
            .unwrap_or(codepage::DEFAULT);
        p
    }

    fn get(&self, id: u16) -> Option<&'a PropertyValue> {
        self.message.properties().get(id)
    }

    fn string(&self, id: u16) -> Option<String> {
        self.get(id)
            .and_then(|v| string(v, self.code_page))
            .filter(|s| !s.is_empty())
    }

    fn integer(&self, id: u16) -> Option<i32> {
        self.get(id).and_then(integer)
    }

    fn unsigned(&self, id: u16) -> Option<u32> {
        self.integer(id).and_then(|n| u32::try_from(n).ok())
    }

    fn time(&self, id: u16) -> Option<DateTime<Utc>> {
        match self.get(id)? {
            PropertyValue::Time(ticks) => file_time(*ticks),
            _ => None,
        }
    }

    fn address(&self, name: u16, kind: u16, email: u16, smtp: u16) -> Option<Address> {
        address(
            self.string(name),
            self.string(kind),
            self.string(email),
            self.string(smtp),
        )
    }

    /// The body as text and as HTML, as far as the file has them.
    fn body(&self) -> (Option<String>, Option<String>) {
        let (mut text, mut html) = (self.string(tag::BODY), self.html());
        if html.is_none()
            && let Some(PropertyValue::Binary(data)) = self.get(tag::RTF)
            && let Some(rtf) = rtf::decompress(data.buffer())
        {
            match rtf::extract(&rtf) {
                RtfBody::Html(found) => html = Some(found),
                RtfBody::Text(found) => text = text.or(Some(found)),
            }
        }
        (text, html)
    }

    fn html(&self) -> Option<String> {
        let html = match self.get(tag::HTML)? {
            // Stored as raw bytes in the character set of the mail.
            PropertyValue::Binary(data) => codepage::decode(
                data.buffer(),
                self.unsigned(tag::INTERNET_CODE_PAGE)
                    .unwrap_or(self.code_page),
            ),
            value => string(value, self.code_page)?,
        };
        (!html.trim().is_empty()).then_some(html)
    }
}

struct NamedProperties<'a> {
    p: &'a Properties<'a>,
    names: &'a Names,
}

impl<'a> NamedProperties<'a> {
    fn get(&self, prop: Prop) -> Option<&'a PropertyValue> {
        self.p.get(match prop {
            Prop::Tag(id) => id,
            named => *self.names.get(&named)?,
        })
    }
}

impl Item for NamedProperties<'_> {
    fn string(&self, prop: Prop) -> Option<String> {
        string(self.get(prop)?, self.p.code_page).filter(|s| !s.trim().is_empty())
    }

    fn strings(&self, prop: Prop) -> Vec<String> {
        let texts: Vec<String> = match self.get(prop) {
            Some(PropertyValue::MultipleUnicode(values)) => values
                .iter()
                .map(|v| String::from_utf16_lossy(v.buffer()))
                .collect(),
            Some(PropertyValue::MultipleString8(values)) => values
                .iter()
                .map(|v| codepage::decode(v.buffer(), self.p.code_page))
                .collect(),
            _ => Vec::new(),
        };
        texts
            .iter()
            .map(|text| text.trim_end_matches('\0').trim().to_string())
            .filter(|text| !text.is_empty())
            .collect()
    }

    fn integer(&self, prop: Prop) -> Option<i32> {
        self.get(prop).and_then(integer)
    }

    fn float(&self, prop: Prop) -> Option<f64> {
        match self.get(prop)? {
            PropertyValue::Floating64(n) => Some(*n),
            _ => None,
        }
    }

    fn boolean(&self, prop: Prop) -> Option<bool> {
        match self.get(prop)? {
            PropertyValue::Boolean(value) => Some(*value),
            _ => None,
        }
    }

    fn time(&self, prop: Prop) -> Option<DateTime<Utc>> {
        match self.get(prop)? {
            PropertyValue::Time(ticks) => file_time(*ticks),
            _ => None,
        }
    }

    fn binary(&self, prop: Prop) -> Option<&[u8]> {
        match self.get(prop)? {
            PropertyValue::Binary(data) => Some(data.buffer()),
            _ => None,
        }
    }

    fn binaries(&self, prop: Prop) -> Vec<&[u8]> {
        match self.get(prop) {
            Some(PropertyValue::MultipleBinary(values)) => {
                values.iter().map(|data| data.buffer()).collect()
            }
            _ => Vec::new(),
        }
    }
}

/// Inside one company, Exchange stores names like `/O=ORG/…/CN=EVA`
/// instead of mail addresses.  If that is all we have, build an address
/// that shows the name and can't reach anyone (RFC 2606).
fn address(
    name: Option<String>,
    kind: Option<String>,
    email: Option<String>,
    smtp: Option<String>,
) -> Option<Address> {
    let clean = |s: Option<String>| s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let name = clean(name);
    let is_exchange = kind.is_some_and(|k| k.eq_ignore_ascii_case("EX"));
    let is_address = |s: &String| s.contains('@') && !s.contains(' ');

    let email = clean(email);
    let usable = clean(smtp)
        .filter(is_address)
        .or_else(|| email.clone().filter(|e| !is_exchange && is_address(e)))
        // Some senders put the address into the name.
        .or_else(|| name.clone().filter(is_address));
    let email = match usable {
        Some(email) => email,
        None => {
            let id = email.as_deref().or(name.as_deref())?;
            let id = id.rsplit('=').next().unwrap_or(id);
            let id: String = id
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || "-_.".contains(*c))
                .collect();
            let id = id.trim_matches('.').to_ascii_lowercase();
            let id = if id.is_empty() { "unknown" } else { &id };
            format!("{id}@exchange.invalid")
        }
    };
    Some(Address {
        name: name.unwrap_or_default(),
        email,
    })
}

fn string(value: &PropertyValue, code_page: u32) -> Option<String> {
    let text = match value {
        PropertyValue::Unicode(v) => String::from_utf16_lossy(v.buffer()),
        PropertyValue::String8(v) => codepage::decode(v.buffer(), code_page),
        _ => return None,
    };
    Some(text.trim_end_matches('\0').to_string())
}

fn integer(value: &PropertyValue) -> Option<i32> {
    match value {
        PropertyValue::Integer32(n) => Some(*n),
        PropertyValue::Integer16(n) => Some(i32::from(*n)),
        _ => None,
    }
}

/// Outlook writes a date in the year 4501 for "none".
const YEAR_4500: i64 = 79_839_000_000;

/// 100-nanosecond steps since 1601.
fn file_time(ticks: i64) -> Option<DateTime<Utc>> {
    let seconds = ticks / 10_000_000 - 11_644_473_600;
    if ticks <= 0 || seconds > YEAR_4500 {
        return None;
    }
    DateTime::from_timestamp(seconds, 0)
}

fn folder_kind(class: &str) -> ItemKind {
    let class = class.to_ascii_lowercase();
    let is = |prefix| class.starts_with(prefix);
    if class.is_empty() || is("ipf.note") || is("ipf.imap") {
        ItemKind::Mail
    } else if class == "ipf.contact" {
        // Not its subclasses.  Those are lists Outlook keeps for itself,
        // such as everyone you ever wrote to, or a calendar with the
        // birthdays of your contacts.
        ItemKind::Contact
    } else if class == "ipf.appointment" {
        ItemKind::Event
    } else if class == "ipf.task" {
        ItemKind::Task
    } else if is("ipf.stickynote") {
        ItemKind::Note
    } else {
        ItemKind::Other
    }
}

fn item_kind(class: &str) -> ItemKind {
    let class = class.to_ascii_lowercase();
    let is = |prefix| class.starts_with(prefix);
    if class.is_empty()
        || class == "ipm"
        || is("ipm.note")
        || is("ipm.post")
        || is("ipm.schedule")
        // Mail that asks someone to take on a task.
        || is("ipm.taskrequest")
        || is("report.")
    {
        ItemKind::Mail
    } else if is("ipm.contact") || is("ipm.distlist") {
        ItemKind::Contact
    } else if is("ipm.appointment") {
        ItemKind::Event
    } else if is("ipm.task") {
        ItemKind::Task
    } else if is("ipm.stickynote") {
        ItemKind::Note
    } else {
        ItemKind::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLES: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../vendor/outlook-pst/examples"
    );

    fn s(text: &str) -> Option<String> {
        Some(text.into())
    }

    #[test]
    fn reads_folders_and_an_attached_mail() {
        let path = Path::new(SAMPLES).join("submessage.pst");
        let before = std::fs::read(&path).unwrap();
        let reader = crate::open(&path).unwrap();
        assert_eq!(reader.format(), ArchiveFormat::Pst);
        assert_eq!(reader.unreadable_folders(), 0);

        let folder = reader
            .folders()
            .iter()
            .find(|f| f.name == "submessage")
            .unwrap();
        let items: Vec<_> = reader
            .items(folder.id)
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let Some(ArchiveItem::Mail(mail)) = items.first() else {
            panic!("expected a mail, got {items:?}");
        };
        let parsed = mail_parser::MessageParser::default()
            .parse(&mail.raw)
            .unwrap();
        assert!(parsed.attachments().any(|a| a.message().is_some()));
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[test]
    fn leaves_out_folders_outlook_made_for_itself() {
        assert_eq!(folder_kind("IPF.Contact"), ItemKind::Contact);
        assert_eq!(folder_kind("IPF.Contact.RecipientCache"), ItemKind::Other);
        assert_eq!(folder_kind("IPF.Appointment"), ItemKind::Event);
        assert_eq!(folder_kind("IPF.Appointment.Birthday"), ItemKind::Other);
    }

    #[test]
    fn a_request_to_do_a_task_is_a_mail() {
        assert_eq!(item_kind("IPM.Task"), ItemKind::Task);
        assert_eq!(item_kind("IPM.TaskRequest.Accept"), ItemKind::Mail);
        assert_eq!(item_kind("IPM.StickyNote"), ItemKind::Note);
    }

    /// Prints contacts, appointments, tasks and notes of a file made with Outlook.
    /// Such files hold the address of whoever made them, so there is none
    /// in the repository.
    #[test]
    #[ignore = "needs UNKAI_TEST_PST"]
    fn prints_everything_but_mail() {
        let path = std::env::var("UNKAI_TEST_PST").unwrap();
        let reader = crate::open(Path::new(&path)).unwrap();
        for folder in reader.folders() {
            for item in reader.items(folder.id).unwrap() {
                match item {
                    Ok(
                        ArchiveItem::Contact(text)
                        | ArchiveItem::ContactGroup(text)
                        | ArchiveItem::Event(text)
                        | ArchiveItem::Task(text),
                    ) => println!("{text}"),
                    Ok(ArchiveItem::Note(note)) => println!("{note:#?}"),
                    Ok(other) => println!("{:?}", other.kind()),
                    Err(e) => println!("ERROR {e}"),
                }
            }
        }
    }

    /// Reads a whole file, but prints numbers only.
    #[test]
    #[ignore = "needs UNKAI_TEST_PST"]
    fn counts_everything() {
        let path = std::env::var("UNKAI_TEST_PST").unwrap();
        let reader = crate::open(Path::new(&path)).unwrap();
        println!(
            "{:?}, {} named properties, {} unreadable folder(s)",
            reader.format(),
            PstReader::open(Path::new(&path), reader.format())
                .unwrap()
                .names
                .len(),
            reader.unreadable_folders()
        );
        for folder in reader.folders() {
            let mut kinds = HashMap::<String, usize>::new();
            let (mut bytes, mut missing) = (0, 0);
            for item in reader.items(folder.id).unwrap() {
                let kind = match &item {
                    Ok(item) => format!("{:?}", item.kind()),
                    Err(e) => format!("ERROR {e}"),
                };
                if let Ok(ArchiveItem::Mail(mail)) = item {
                    bytes += mail.raw.len();
                    missing += mail.missing_attachments.len();
                }
                *kinds.entry(kind).or_default() += 1;
            }
            println!(
                "{:?} in {:?}, {:?}: expected {}, got {kinds:?}, {bytes} bytes, {missing} missing",
                folder.id, folder.parent, folder.kind, folder.item_count
            );
        }
    }

    #[test]
    fn an_unreadable_list_is_not_an_empty_folder() {
        assert!(folder_rows(None, true).is_err());
        assert!(folder_rows(None, false).unwrap().is_empty());
    }

    #[test]
    fn recognises_files_by_content() {
        let mut pst = b"!BDN\0\0\0\0SM".to_vec();
        assert_eq!(detect(&pst).unwrap(), Some(ArchiveFormat::Pst));
        pst[9] = b'O';
        assert_eq!(detect(&pst).unwrap(), Some(ArchiveFormat::Ost));
        assert!(matches!(detect(b"!BDN"), Err(ArchiveError::Damaged(_))));
        assert_eq!(detect(b"From x").unwrap(), None);
        assert_eq!(detect(b"").unwrap(), None);
    }

    #[test]
    fn finds_a_usable_address() {
        let email = |a: Option<Address>| a.unwrap().email;
        assert_eq!(
            email(address(s("Eva"), s("SMTP"), s("eva@x.org"), None)),
            "eva@x.org"
        );
        let exchange = s("/O=ORG/OU=EU/CN=RECIPIENTS/CN=EVA.M");
        assert_eq!(
            email(address(s("Eva"), s("EX"), exchange.clone(), s("eva@x.org"))),
            "eva@x.org"
        );
        assert_eq!(
            email(address(s("Eva"), s("EX"), exchange, None)),
            "eva.m@exchange.invalid"
        );
        assert_eq!(
            email(address(s("eva@x.org"), None, None, None)),
            "eva@x.org"
        );
        assert_eq!(address(None, None, None, s(" ")), None);
    }

    #[test]
    fn cleans_up_subjects_and_dates() {
        assert_eq!(subject("\u{1}\u{5}RE: Hi".into()), "RE: Hi");
        assert_eq!(subject("Hi".into()), "Hi");
        let date = file_time(133_444_736_000_000_000).unwrap();
        assert_eq!(date.timestamp(), 1_700_000_000);
        assert_eq!(file_time(0), None);
        // 4501-01-01, "no date".
        assert_eq!(file_time(0x0CB3_4557_A3DD_4000), None);
    }
}
