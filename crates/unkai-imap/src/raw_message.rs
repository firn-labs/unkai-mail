//! Reading parts of a message whose complete bytes are at hand: just
//! fetched from a server, or stored in a local archive (#658).

use mail_parser::{MessageParser, MimeHeaders};
use unkai_core::UnkaiError;
use unkai_core::models::Email;

use crate::client::{envelope_protection, parse_eml_bytes};

/// Parse a message for storing.  Like [`parse_eml_bytes`], but also
/// tells whether it is signed or encrypted.
pub fn parse_stored_message(
    raw: &[u8],
    account_id: &str,
    folder: &str,
    uid: u32,
) -> Result<Email, UnkaiError> {
    let mut email = parse_eml_bytes(raw, &format!("{folder}:{uid}"), account_id, folder)?;
    email.protection = envelope_protection(raw).map(str::to_string);
    Ok(email)
}

/// The decoded bytes of one attachment.  `part_id` is the one
/// `EmailAttachment` carries.
pub fn attachment(raw: &[u8], part_id: u32) -> Result<Vec<u8>, UnkaiError> {
    let parsed = MessageParser::default()
        .parse(raw)
        .ok_or_else(|| UnkaiError::Protocol("Failed to parse message".into()))?;
    // `attachments()` matches the listing path's indexing.  The
    // parts-array fallback rescues metadata cached by earlier builds
    // whose part_ids referenced that array directly; without it those
    // entries fail to download and the RSVP card breaks.
    parsed
        .attachment(part_id)
        .or_else(|| parsed.parts.get(part_id as usize))
        .map(|part| part.contents().to_vec())
        .ok_or_else(|| UnkaiError::Protocol(format!("The message has no part #{part_id}")))
}

/// The iCalendar payload of an invitation, if there is one.
///
/// Walks all parts rather than only attachments, because a canonical
/// iMIP message carries its `text/calendar` as a body alternative.
pub fn calendar_payload(raw: &[u8]) -> Result<Option<Vec<u8>>, UnkaiError> {
    let parsed = MessageParser::default()
        .parse(raw)
        .ok_or_else(|| UnkaiError::Protocol("Failed to parse message".into()))?;
    let calendar = parsed.parts.iter().find(|part| {
        part.content_type().is_some_and(|ct| {
            let ctype = ct.ctype().to_ascii_lowercase();
            let subtype = ct.subtype().unwrap_or_default().to_ascii_lowercase();
            matches!(
                (ctype.as_str(), subtype.as_str()),
                ("text", "calendar") | ("application", "ics" | "ical")
            )
        })
    });
    Ok(calendar.map(|part| part.contents().to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const INVITE: &str = "From: a@example.com\r\nSubject: Meet\r\nMIME-Version: 1.0\r\n\
        Content-Type: multipart/mixed; boundary=m\r\n\r\n\
        --m\r\nContent-Type: multipart/alternative; boundary=a\r\n\r\n\
        --a\r\nContent-Type: text/plain\r\n\r\nhello\r\n\
        --a\r\nContent-Type: text/calendar; method=REQUEST\r\n\r\nBEGIN:VCALENDAR\r\n--a--\r\n\
        --m\r\nContent-Type: application/pdf; name=a.pdf\r\n\
        Content-Disposition: attachment; filename=a.pdf\r\n\
        Content-Transfer-Encoding: base64\r\n\r\nJVBERg==\r\n--m--\r\n";

    #[test]
    fn finds_attachments_by_their_listed_id() {
        let email = parse_stored_message(INVITE.as_bytes(), "a", "In:box", 7).unwrap();
        assert_eq!(email.id, "In:box:7");
        let pdf = email
            .attachments
            .iter()
            .find(|a| a.filename == "a.pdf")
            .unwrap();
        let bytes = attachment(INVITE.as_bytes(), pdf.part_id).unwrap();
        assert_eq!(bytes, b"%PDF");
        assert!(attachment(INVITE.as_bytes(), 99).is_err());
    }

    #[test]
    fn finds_an_invitation_inside_the_body() {
        let ics = calendar_payload(INVITE.as_bytes()).unwrap().unwrap();
        assert!(ics.starts_with(b"BEGIN:VCALENDAR"));
        assert_eq!(calendar_payload(b"Subject: x\r\n\r\ny").unwrap(), None);
    }

    #[test]
    fn recognises_protected_mail() {
        let with_type = |content_type: &str| {
            let raw = format!(
                "Subject: x\r\nContent-Type: {content_type}\r\n\r\n\
                 --b\r\nContent-Type: application/octet-stream\r\n\r\nx\r\n--b--\r\n"
            );
            parse_stored_message(raw.as_bytes(), "a", "f", 1)
                .unwrap()
                .protection
        };
        for (content_type, expected) in [
            ("text/plain", None),
            ("multipart/mixed; boundary=b", None),
            (
                "multipart/signed; protocol=\"application/pgp-signature\"; boundary=b",
                Some("signed"),
            ),
            (
                "multipart/signed; protocol=\"application/pkcs7-signature\"; boundary=b",
                Some("signed"),
            ),
            (
                "multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=b",
                Some("encrypted"),
            ),
            (
                "application/pkcs7-mime; smime-type=enveloped-data",
                Some("encrypted"),
            ),
        ] {
            assert_eq!(
                with_type(content_type).as_deref(),
                expected,
                "{content_type}"
            );
        }
    }
}
