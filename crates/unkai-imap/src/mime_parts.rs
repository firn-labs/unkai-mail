//! Which parts of a message are its body and which are attachments.
//!
//! Everything in Unkai that lists, counts or fetches parts asks this
//! module, because `EmailAttachment.part_id` is a position in
//! [`attachments`] and is stored in the cache and in mail archives.  If
//! the list changed its order, a stored attachment would open another
//! file.  So parts may only be added at the end.
//!
//! mail-parser sorts parts by the rules of RFC 8621 (JMAP).  They differ
//! from what a reader of the mail expects in two cases:
//!
//! - A picture between two texts is part of the body there and not an
//!   attachment.  Unkai can't show it inside the body, so it has to be
//!   in the list or nobody would see it.
//! - The HTML version of a mail counts as an attachment if it has a file
//!   name.  The reader would then show the plain version.

use mail_parser::{Message, MessagePart, PartId, PartKind, PartRole, html_to_text, text_to_html};

/// The attachments of a message, in the order `part_id` counts them.
pub fn attachments<'m>(message: &'m Message<'_>) -> Vec<MessagePart<'m>> {
    let (late, mut parts): (Vec<_>, Vec<_>) = parts(message)
        .filter(is_listed)
        .partition(is_named_inline_text);
    parts.extend(late);
    parts
}

/// The attachment with this `part_id`.
///
/// Old builds stored the position among all parts instead.  Those IDs
/// still work where they are beyond the end of the attachment list.
pub fn attachment<'m>(message: &'m Message<'_>, part_id: u32) -> Option<MessagePart<'m>> {
    let index = part_id as usize;
    attachments(message)
        .get(index)
        .copied()
        .or_else(|| parts(message).nth(index))
}

/// All parts of the message itself, without those of attached messages.
pub fn parts<'m>(message: &'m Message<'_>) -> impl Iterator<Item = MessagePart<'m>> {
    message.root().parts()
}

/// The first part with one of these content types, given in lower case.
pub fn find_by_type<'m>(message: &'m Message<'_>, types: &[&str]) -> Option<MessagePart<'m>> {
    parts(message).find(|part| {
        part.content_type().is_some() && types.contains(&mime_type(part).to_lowercase().as_str())
    })
}

/// The calendar in a message, for example of an invitation.
pub fn find_calendar<'m>(message: &'m Message<'_>) -> Option<MessagePart<'m>> {
    find_by_type(
        message,
        &["text/calendar", "application/ics", "application/ical"],
    )
}

/// `type/subtype` of a part, for icons and for opening the file.
pub fn mime_type(part: &MessagePart<'_>) -> String {
    match part.content_type() {
        Some(ct) => match ct.subtype() {
            Some(subtype) => format!("{}/{subtype}", ct.ctype()),
            None => ct.ctype().to_string(),
        },
        None => "application/octet-stream".to_string(),
    }
}

/// The body as plain text, converted from HTML where there is no text.
pub fn body_text(message: &Message<'_>) -> Option<String> {
    let texts = body_parts(message, false).filter_map(|part| match part.kind() {
        PartKind::Html => part.text().map(|html| html_to_text(&html)),
        PartKind::Text => part.text().map(|text| text.into_owned()),
        _ => None,
    });
    // Mail uses CRLF.  Some webviews draw a lone CR as "back to the start
    // of the line", which puts all lines on top of each other.
    join(texts).map(|text| text.replace("\r\n", "\n").replace('\r', "\n"))
}

/// The body as HTML, converted from plain text where there is no HTML.
pub fn body_html(message: &Message<'_>) -> Option<String> {
    join(
        body_parts(message, true).filter_map(|part| match part.kind() {
            PartKind::Html => part.text().map(|html| html.into_owned()),
            PartKind::Text => part.text().map(|text| text_to_html(&text)),
            _ => None,
        }),
    )
}

fn join(texts: impl Iterator<Item = String>) -> Option<String> {
    let text = texts.collect::<Vec<_>>().join("\n");
    (!text.is_empty()).then_some(text)
}

/// The parts of the HTML or the plain body, in reading order.
fn body_parts<'m>(message: &'m Message<'_>, html: bool) -> impl Iterator<Item = MessagePart<'m>> {
    let is_wanted_version =
        move |part: &MessagePart<'_>| is_named_version(part) && is_html(part) == html;
    // mail-parser filled in the other version here, as it saw none.
    let filled_in: Vec<PartId> = parts(message)
        .filter(is_wanted_version)
        .filter_map(|part| Some(part.parent()?.id()))
        .collect();
    parts(message).filter(move |part| {
        if is_wanted_version(part) {
            return true;
        }
        let in_body = if html {
            part.in_html_body()
        } else {
            part.in_text_body()
        };
        let is_stand_in = is_html(part) != html
            && part
                .parent()
                .is_some_and(|parent| filled_in.contains(&parent.id()));
        in_body && !is_stand_in
    })
}

fn is_html(part: &MessagePart<'_>) -> bool {
    matches!(part.kind(), PartKind::Html)
}

fn is_listed(part: &MessagePart<'_>) -> bool {
    match part.kind() {
        PartKind::Multipart => part.is_attachment(),
        _ if is_named_version(part) || part.role() == PartRole::Dropped => false,
        PartKind::Html => !part.in_html_body(),
        PartKind::Text => !part.in_text_body(),
        PartKind::Binary | PartKind::InlineBinary | PartKind::Message(_) => true,
    }
}

/// The plain or HTML version of a mail that mail-parser took for an
/// attachment, because it has a file name or is marked as one.
fn is_named_version(part: &MessagePart<'_>) -> bool {
    part.is_attachment()
        && is_plain_or_html(part)
        && part
            .parent()
            .is_some_and(|parent| parent.is_content_type("multipart", "alternative"))
}

/// A text file the sender marked `inline`.  mail-parser 0.11 showed it in
/// the body only, so stored attachment lists don't have it.
fn is_named_inline_text(part: &MessagePart<'_>) -> bool {
    is_plain_or_html(part)
        && part
            .content_disposition()
            .is_some_and(|cd| cd.is_inline() && cd.attribute("filename").is_some())
        && part
            .content_type()
            .is_none_or(|ct| ct.attribute("name").is_none())
        && part
            .parent()
            .is_some_and(|parent| !parent.is_content_type("multipart", "related"))
}

fn is_plain_or_html(part: &MessagePart<'_>) -> bool {
    is_html(part) || part.content_type().is_none() || part.is_content_type("text", "plain")
}

#[cfg(test)]
mod tests {
    use super::*;
    use mail_parser::MessageParser;

    /// A multipart message from `(headers, body)` pairs.
    fn mail(subtype: &str, parts: &[(&str, &str)]) -> String {
        let mut raw =
            format!("Subject: x\r\nContent-Type: multipart/{subtype}; boundary=b\r\n\r\n");
        for (headers, body) in parts {
            raw += &format!("--b\r\n{headers}\r\n\r\n{body}\r\n");
        }
        raw + "--b--\r\n"
    }

    fn listed(raw: &str) -> Vec<String> {
        let message = MessageParser::default().parse(raw).unwrap();
        attachments(&message)
            .iter()
            .map(|part| part.attachment_name().unwrap_or("-").to_string())
            .collect()
    }

    fn bodies(raw: &str) -> (Option<String>, Option<String>) {
        let message = MessageParser::default().parse(raw).unwrap();
        (body_text(&message), body_html(&message))
    }

    const PLAIN: (&str, &str) = ("Content-Type: text/plain", "plain");
    const PDF: (&str, &str) = (
        "Content-Type: application/pdf\r\nContent-Disposition: attachment; filename=a.pdf",
        "%PDF",
    );

    #[test]
    fn a_photo_between_texts_is_listed() {
        let photo = (
            "Content-Type: image/jpeg; name=photo.jpg\r\nContent-Disposition: inline",
            "jpg",
        );
        let raw = mail("mixed", &[PLAIN, photo, PLAIN, PDF]);
        assert_eq!(listed(&raw), ["photo.jpg", "a.pdf"]);
        assert_eq!(bodies(&raw).0.unwrap(), "plain\nplain");
    }

    #[test]
    fn versions_of_the_body_may_have_a_name() {
        let html = ("Content-Type: text/html; name=page.html", "<b>html</b>");
        let raw = mail("alternative", &[PLAIN, html]);
        assert!(listed(&raw).is_empty());
        assert_eq!(
            bodies(&raw),
            (Some("plain".into()), Some("<b>html</b>".into()))
        );

        let plain = ("Content-Type: text/plain; name=page.txt", "plain");
        let raw = mail(
            "alternative",
            &[("Content-Type: text/html", "<b>html</b>"), plain],
        );
        assert!(listed(&raw).is_empty());
        assert_eq!(
            bodies(&raw),
            (Some("plain".into()), Some("<b>html</b>".into()))
        );
    }

    #[test]
    fn invitations_in_the_body_stay_attachments() {
        let invite = (
            "Content-Type: text/calendar; name=invite.ics",
            "BEGIN:VCALENDAR",
        );
        assert_eq!(
            listed(&mail("alternative", &[PLAIN, invite])),
            ["invite.ics"]
        );
    }

    /// Mails cached before mail-parser 1.0 have the PDF as number 0.
    #[test]
    fn inline_text_files_do_not_move_stored_attachments() {
        let notes = (
            "Content-Type: text/plain\r\nContent-Disposition: inline; filename=notes.txt",
            "notes",
        );
        assert_eq!(
            listed(&mail("mixed", &[PLAIN, notes, PDF])),
            ["a.pdf", "notes.txt"]
        );
    }

    #[test]
    fn attached_mails_keep_their_parts_to_themselves() {
        let inner = "Subject: inner\r\nContent-Type: text/calendar\r\n\r\nBEGIN:VCALENDAR";
        let raw = mail(
            "mixed",
            &[PLAIN, ("Content-Type: message/rfc822", inner), PDF],
        );
        assert_eq!(listed(&raw), ["-", "a.pdf"]);
        let message = MessageParser::default().parse(&raw).unwrap();
        assert!(find_by_type(&message, &["text/calendar"]).is_none());
        assert_eq!(attachment(&message, 1).unwrap().decoded(), &b"%PDF"[..]);
        // Position 3 among all parts: container, text, mail, PDF.
        assert_eq!(attachment(&message, 3).unwrap().decoded(), &b"%PDF"[..]);
        assert!(attachment(&message, 4).is_none());
    }

    #[test]
    fn reads_asian_character_sets() {
        let raw =
            b"Subject: x\r\nContent-Type: text/plain; charset=shift_jis\r\n\r\n\x93\xfa\x96\x7b";
        let message = MessageParser::default().parse(raw).unwrap();
        assert_eq!(body_text(&message).unwrap(), "\u{65e5}\u{672c}");
    }
}
