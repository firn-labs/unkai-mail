//! An Outlook message and its conversion to RFC 822.
//!
//! Independent of the file it came from, so other Outlook formats can
//! reuse it.  The same goes for the conversion of contacts,
//! appointments, tasks and notes in the submodules.

use std::collections::HashSet;

pub mod contact;
pub mod event;
pub mod item;
pub mod note;
mod recurrence;
pub mod task;
mod time_zone;

use chrono::{DateTime, Utc};
use mail_builder::{
    headers::{
        Header, address::Address as MimeAddress, content_type::ContentType, date::Date, text::Text,
    },
    mime::{BodyPart, MimePart},
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Address {
    pub name: String,
    pub email: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecipientKind {
    To,
    Cc,
    Bcc,
}

#[derive(Debug, Clone)]
pub enum Content {
    Bytes(Vec<u8>),
    Message(Box<OutlookMessage>),
}

#[derive(Debug, Clone)]
pub struct Attachment {
    pub name: String,
    pub mime_type: Option<String>,
    pub content_id: Option<String>,
    pub content: Content,
}

#[derive(Debug, Clone, Default)]
pub struct OutlookMessage {
    /// E.g. `IPM.Note`.
    pub class: String,
    /// Original headers.  Only mail that came over the internet has them.
    pub headers: Option<String>,
    pub subject: String,
    pub from: Option<Address>,
    /// The person who sent it on behalf of `from`.
    pub sender: Option<Address>,
    pub recipients: Vec<(RecipientKind, Address)>,
    pub date: Option<DateTime<Utc>>,
    pub message_id: Option<String>,
    pub in_reply_to: Option<String>,
    pub references: Option<String>,
    pub text: Option<String>,
    pub html: Option<String>,
    pub attachments: Vec<Attachment>,
    pub missing_attachments: Vec<String>,
}

impl OutlookMessage {
    /// The complete message in RFC 822 form.
    ///
    /// Original headers are kept as they are.  Only those describing the
    /// body are replaced, because the body is put together anew.
    pub fn to_rfc822(&self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut present = HashSet::new();
        if let Some(headers) = &self.headers {
            copy_headers(headers, &mut out, &mut present);
        }
        self.write_missing_headers(&mut out, &present);
        out.extend_from_slice(b"MIME-Version: 1.0\r\n");

        match self.signed_or_encrypted() {
            Some(body) => out.extend(body),
            None => self.body().write_part(&mut out),
        }
        out
    }

    /// Write every header the original ones don't already cover.
    fn write_missing_headers(&self, out: &mut Vec<u8>, present: &HashSet<String>) {
        let mut add = |name: &str, value: &dyn Fn(&mut Vec<u8>, usize)| {
            if !present.contains(&name.to_ascii_lowercase()) {
                out.extend_from_slice(name.as_bytes());
                out.extend_from_slice(b": ");
                value(out, name.len() + 2);
            }
        };

        if let Some(from) = &self.from {
            add("From", &|out, at| mailbox(from).write_header(out, at));
        }
        if let Some(sender) = &self.sender
            && self.from.as_ref() != Some(sender)
        {
            add("Sender", &|out, at| mailbox(sender).write_header(out, at));
        }
        for (name, kind) in [
            ("To", RecipientKind::To),
            ("Cc", RecipientKind::Cc),
            ("Bcc", RecipientKind::Bcc),
        ] {
            let list: Vec<_> = self
                .recipients
                .iter()
                .filter(|(k, _)| *k == kind)
                .map(|(_, address)| mailbox(address))
                .collect();
            if !list.is_empty() {
                let list = MimeAddress::new_list(list);
                add(name, &|out, at| list.write_header(out, at));
            }
        }
        let subject = one_line(&self.subject);
        add("Subject", &|out, at| {
            Text::new(subject.as_str()).write_header(out, at);
        });
        if let Some(date) = self.date {
            add("Date", &|out, at| {
                Date::new(date.timestamp()).write_header(out, at);
            });
        }
        for (name, ids) in [
            ("Message-ID", &self.message_id),
            ("In-Reply-To", &self.in_reply_to),
            ("References", &self.references),
        ] {
            if let Some(ids) = ids.as_deref().and_then(message_ids) {
                add(name, &|out, _| {
                    out.extend_from_slice(ids.join("\r\n ").as_bytes());
                    out.extend_from_slice(b"\r\n");
                });
            }
        }
    }

    /// Signed and encrypted mail must keep its protected part byte for
    /// byte.  Outlook stores that part as the only attachment.
    fn signed_or_encrypted(&self) -> Option<Vec<u8>> {
        let class = self.class.to_ascii_lowercase();
        if !class.contains(".smime") {
            return None;
        }
        let [attachment] = self.attachments.as_slice() else {
            return None;
        };
        let Content::Bytes(bytes) = &attachment.content else {
            return None;
        };
        if class.ends_with(".multipartsigned") {
            // Headers included: "Content-Type: multipart/signed; …".
            return bytes
                .get(..13)
                .is_some_and(|b| b.eq_ignore_ascii_case(b"Content-Type:"))
                .then(|| bytes.clone());
        }
        let name = one_line(&attachment.name);
        let name = if name.is_empty() {
            "smime.p7m".to_string()
        } else {
            name
        };
        // Says whether it is signed or encrypted.  Mail programs go by
        // this, and Outlook doesn't store it.
        let mut content_type =
            ContentType::new("application/pkcs7-mime").attribute("name", name.clone());
        if let Some(smime_type) = unkai_core::smime::smime_type(bytes) {
            content_type = content_type.attribute("smime-type", smime_type);
        }
        let mut out = Vec::new();
        MimePart::new(content_type, bytes.as_slice())
            .attachment(name)
            .write_part(&mut out);
        Some(out)
    }

    fn body(&self) -> MimePart<'_> {
        // Pictures the HTML refers to belong next to it.
        let (inline, attached): (Vec<_>, Vec<_>) =
            self.attachments
                .iter()
                .partition(|a| match (&a.content_id, &self.html) {
                    (Some(id), Some(html)) => html.contains(&format!("cid:{id}")),
                    _ => false,
                });

        let text = self.text.as_deref().map(|t| MimePart::new("text/plain", t));
        let html = self.html.as_deref().map(|h| {
            let html = MimePart::new("text/html", h);
            if inline.is_empty() {
                return html;
            }
            let mut parts = vec![html];
            parts.extend(inline.iter().map(|a| a.part(true)));
            MimePart::new("multipart/related", parts)
        });
        let body = match (text, html) {
            (Some(text), Some(html)) => MimePart::new("multipart/alternative", vec![text, html]),
            (Some(part), None) | (None, Some(part)) => part,
            (None, None) => MimePart::new("text/plain", ""),
        };
        if attached.is_empty() {
            return body;
        }
        let mut parts = vec![body];
        parts.extend(attached.iter().map(|a| a.part(false)));
        MimePart::new("multipart/mixed", parts)
    }
}

impl Attachment {
    fn part(&self, inline: bool) -> MimePart<'_> {
        let name = one_line(&self.name);
        let bytes = match &self.content {
            Content::Bytes(bytes) => bytes,
            Content::Message(message) => {
                let name = if name.is_empty() { "message" } else { &name };
                return MimePart::new(
                    "message/rfc822",
                    BodyPart::Binary(message.to_rfc822().into()),
                )
                .attachment(format!("{name}.eml"))
                // RFC 2046 forbids base64 here.
                .transfer_encoding("8bit");
            }
        };
        let mime_type = self
            .mime_type
            .as_deref()
            .filter(|t| is_leaf_type(t))
            .unwrap_or_else(|| type_by_extension(&name));
        let mut part = MimePart::new(
            ContentType::new(mime_type).attribute("name", name.clone()),
            bytes.as_slice(),
        );
        if let Some(id) = &self.content_id {
            part = part.cid(one_line(id));
        }
        let disposition = if inline { "inline" } else { "attachment" };
        part.header(
            "Content-Disposition",
            ContentType::new(disposition).attribute("filename", name),
        )
    }
}

/// Outlook may start a subject with two marker characters that give the
/// length of its "RE: " prefix.
pub fn subject(text: String) -> String {
    match text.strip_prefix('\u{1}') {
        Some(rest) => rest.chars().skip(1).collect(),
        None => text,
    }
}

/// Outlook often stores no type.  Without one, pictures inside a mail
/// would not be shown.
fn type_by_extension(name: &str) -> &'static str {
    let extension = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    match extension.as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("bmp") => "image/bmp",
        Some("webp") => "image/webp",
        Some("tif" | "tiff") => "image/tiff",
        Some("pdf") => "application/pdf",
        Some("txt" | "log") => "text/plain",
        Some("csv") => "text/csv",
        Some("ics") => "text/calendar",
        Some("vcf") => "text/vcard",
        Some("zip") => "application/zip",
        _ => "application/octet-stream",
    }
}

/// A plain `type/subtype` that can carry attachment bytes.
fn is_leaf_type(value: &str) -> bool {
    let token = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-.+_".contains(&b))
    };
    value.split_once('/').is_some_and(|(kind, sub)| {
        token(kind)
            && token(sub)
            && !kind.eq_ignore_ascii_case("multipart")
            && !kind.eq_ignore_ascii_case("message")
    })
}

fn mailbox(address: &Address) -> MimeAddress<'_> {
    let name = one_line(&address.name);
    let name = (!name.is_empty() && name != address.email).then_some(name);
    MimeAddress::new_address(name, one_line(&address.email))
}

/// Line breaks inside a value would start a new header.
fn one_line(value: &str) -> String {
    let clean: String = value
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    clean.trim().to_string()
}

/// The IDs in a header value, each as `<…>`.
fn message_ids(value: &str) -> Option<Vec<String>> {
    let ids: Vec<String> = value
        .split_whitespace()
        .flat_map(|chunk| chunk.split_inclusive('>'))
        .map(|id| id.trim_matches(['<', '>', ',']))
        .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_graphic()))
        .map(|id| format!("<{id}>"))
        .collect();
    (!ids.is_empty()).then_some(ids)
}

/// Copy the original headers without those that describe the body.
/// Records the names of the copied ones in lower case.
fn copy_headers(headers: &str, out: &mut Vec<u8>, present: &mut HashSet<String>) {
    let mut keep = false;
    for line in headers.lines() {
        if line.trim().is_empty() {
            // A blank line would end the head.
            continue;
        }
        if !line.starts_with([' ', '\t']) {
            // Skips anything that isn't a header, such as Exchange's
            // "Microsoft Mail Internet Headers Version 2.0".
            let name = line
                .split_once(':')
                .map(|(name, _)| name.trim_end().to_ascii_lowercase())
                .filter(|name| !name.is_empty() && name.bytes().all(|b| b.is_ascii_graphic()))
                .filter(|name| !name.starts_with("content-") && name != "mime-version");
            keep = name.is_some();
            present.extend(name);
        }
        if keep {
            out.extend(line.bytes().filter(|b| *b != b'\r' && *b != 0));
            out.extend_from_slice(b"\r\n");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mail_parser::{MessageParser, MimeHeaders};

    fn address(name: &str, email: &str) -> Address {
        Address {
            name: name.into(),
            email: email.into(),
        }
    }

    fn message() -> OutlookMessage {
        OutlookMessage {
            class: "IPM.Note".into(),
            subject: "Grüße aus München".into(),
            from: Some(address("Müller, Eva", "eva@example.com")),
            recipients: vec![
                (RecipientKind::To, address("Bob", "bob@example.com")),
                (RecipientKind::Cc, address("", "carol@example.com")),
                (RecipientKind::Bcc, address("Dan", "dan@example.com")),
            ],
            date: DateTime::from_timestamp(1_700_000_000, 0),
            message_id: Some("<a@example.com>".into()),
            references: Some("<1@x> <2@x>\r\n\t<3@x>".into()),
            text: Some("Hallo Größe".into()),
            html: Some("<p>Hallo <img src=\"cid:logo@1\"></p>".into()),
            ..Default::default()
        }
    }

    fn attachment(name: &str, mime: &str, cid: Option<&str>, data: &[u8]) -> Attachment {
        Attachment {
            name: name.into(),
            mime_type: Some(mime.into()),
            content_id: cid.map(Into::into),
            content: Content::Bytes(data.to_vec()),
        }
    }

    #[test]
    fn builds_headers_bodies_and_attachments() {
        let mut m = message();
        m.attachments = vec![
            attachment("logo.png", "image/png", Some("logo@1"), b"\x89PNG"),
            attachment("Prüfbericht.pdf", "application/pdf", None, b"%PDF"),
        ];
        let raw = m.to_rfc822();
        let p = MessageParser::default().parse(&raw).unwrap();

        assert_eq!(p.subject(), Some("Grüße aus München"));
        let from = p.from().unwrap().first().unwrap();
        assert_eq!(from.name(), Some("Müller, Eva"));
        assert_eq!(from.address(), Some("eva@example.com"));
        let bcc = p.bcc().unwrap().first().unwrap();
        assert_eq!(bcc.address(), Some("dan@example.com"));
        assert_eq!(p.date().unwrap().to_timestamp(), 1_700_000_000);
        assert_eq!(p.message_id(), Some("a@example.com"));
        assert_eq!(p.references().as_text_list().unwrap().len(), 3);
        assert_eq!(p.body_text(0).unwrap(), "Hallo Größe");
        assert!(p.body_html(0).unwrap().contains("cid:logo@1"));
        let files: Vec<_> = p.attachments().collect();
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].content_id(), Some("logo@1"));
        assert_eq!(files[0].contents(), b"\x89PNG");
        assert_eq!(files[1].attachment_name(), Some("Prüfbericht.pdf"));
        assert_eq!(files[1].contents(), b"%PDF");
    }

    #[test]
    fn guesses_missing_types() {
        assert_eq!(type_by_extension("Logo.PNG"), "image/png");
        assert_eq!(type_by_extension("png"), "application/octet-stream");
    }

    #[test]
    fn keeps_text_attachments_byte_for_byte() {
        let mut m = message();
        m.html = None;
        m.attachments = vec![attachment("a.csv", "text/csv", None, b"a\nb\r\nc \xfc\x00")];
        let raw = String::from_utf8(m.to_rfc822()).unwrap();
        // The same bytes in base64.
        assert!(raw.contains("YQpiDQpjIPwA"), "{raw}");
    }

    #[test]
    fn keeps_original_headers_and_replaces_body_headers() {
        let mut m = message();
        m.html = None;
        m.headers = Some(
            "Microsoft Mail Internet Headers Version 2.0\r\n\
             Received: from a\r\n\tby b; Mon\r\n \r\n\
             Subject: original\r\n\
             Content-Type: multipart/mixed;\r\n\tboundary=\"gone\"\r\n\
             MIME-Version: 1.0 (old)\r\n\
             X-Last: yes\r\n\r\n"
                .into(),
        );
        let raw = String::from_utf8(m.to_rfc822()).unwrap();
        assert!(raw.starts_with(
            "Received: from a\r\n\tby b; Mon\r\nSubject: original\r\nX-Last: yes\r\n"
        ));
        assert!(!raw.contains("gone") && !raw.contains("(old)") && !raw.contains("Microsoft"));
        assert_eq!(raw.matches("Subject:").count(), 1);
        assert!(raw.contains("\r\nFrom: "));
        let p = MessageParser::default().parse(raw.as_bytes()).unwrap();
        assert_eq!(p.body_text(0).unwrap(), "Hallo Größe");
    }

    #[test]
    fn values_cannot_inject_headers() {
        let mut m = message();
        m.subject = "Hi\r\nX-Evil: 1".into();
        m.from = Some(address("A\r\nX-Evil: 2", "a@x\r\nX-Evil: 3"));
        m.message_id = Some("<a\r\nX-Evil: 4>".into());
        m.attachments = vec![attachment(
            "f\r\nX-Evil: 5",
            "a/b\r\nX-Evil: 6",
            Some("c\r\nX-Evil: 7"),
            b"x",
        )];
        let raw = String::from_utf8(m.to_rfc822()).unwrap();
        assert!(!raw.contains("\nX-Evil"), "{raw}");
    }

    #[test]
    fn nests_attached_messages() {
        let mut outer = message();
        outer.attachments = vec![Attachment {
            name: "Weiter".into(),
            mime_type: None,
            content_id: None,
            content: Content::Message(Box::new(message())),
        }];
        let raw = outer.to_rfc822();
        let p = MessageParser::default().parse(&raw).unwrap();
        let inner = p.attachment(0).unwrap().message().unwrap();
        assert_eq!(inner.subject(), Some("Grüße aus München"));
    }

    #[test]
    fn keeps_signed_and_encrypted_mail_intact() {
        let signed =
            b"Content-Type: multipart/signed; boundary=\"b\"\r\n\r\n--b\r\n\r\nhi\r\n--b--\r\n";
        let mut m = message();
        m.class = "IPM.Note.SMIME.MultipartSigned".into();
        m.attachments = vec![attachment("smime.p7m", "multipart/signed", None, signed)];
        assert!(m.to_rfc822().ends_with(signed));

        m.class = "IPM.Note.SMIME".into();
        m.attachments = vec![attachment("smime.p7m", "", None, b"\x30\x82\x01")];
        let raw = String::from_utf8(m.to_rfc822()).unwrap();
        assert!(raw.contains("Content-Type: application/pkcs7-mime"));
        assert!(raw.contains("MIIB"), "{raw}");

        let encrypted = b"\x30\x80\x06\x09\x2a\x86\x48\x86\xf7\x0d\x01\x07\x03\xa0\x80";
        m.attachments = vec![attachment("smime.p7m", "", None, encrypted)];
        let raw = m.to_rfc822();
        let p = MessageParser::default().parse(&raw).unwrap();
        let content_type = p.content_type().unwrap();
        assert_eq!(content_type.attribute("smime-type"), Some("enveloped-data"));
    }
}
