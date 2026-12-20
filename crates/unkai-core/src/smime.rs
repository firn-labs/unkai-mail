//! Telling S/MIME objects apart without decoding them (#658).

/// 1.2.840.113549.1.7.2
const SIGNED_DATA: &[u8] = b"\x06\x09\x2a\x86\x48\x86\xf7\x0d\x01\x07\x02";
/// 1.2.840.113549.1.7.3
const ENVELOPED_DATA: &[u8] = b"\x06\x09\x2a\x86\x48\x86\xf7\x0d\x01\x07\x03";
/// 1.2.840.113549.1.9.16.1.23
const AUTH_ENVELOPED_DATA: &[u8] = b"\x06\x0b\x2a\x86\x48\x86\xf7\x0d\x01\x09\x10\x01\x17";

/// The `smime-type` (RFC 8551 §3.2.2) of a CMS object, read from the
/// type at its start.
///
/// For mail whose Content-Type lacks that parameter, and for Outlook
/// files, which store only the object itself.
pub fn smime_type(cms: &[u8]) -> Option<&'static str> {
    let (&tag, rest) = cms.split_first()?;
    let (&length, rest) = rest.split_first()?;
    if tag != 0x30 {
        return None;
    }
    // Above 0x80 the length itself follows in that many bytes.  0x80
    // means "until the end marker", nothing follows.
    let content = match length {
        0x81..=0x88 => rest.get(usize::from(length - 0x80)..)?,
        _ => rest,
    };
    [
        (SIGNED_DATA, "signed-data"),
        (ENVELOPED_DATA, "enveloped-data"),
        (AUTH_ENVELOPED_DATA, "authEnveloped-data"),
    ]
    .into_iter()
    .find_map(|(oid, name)| content.starts_with(oid).then_some(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_type_after_any_length_form() {
        for length in [&b"\x20"[..], b"\x80", b"\x81\xc8", b"\x82\x04\x00"] {
            let cms = [b"\x30", length, ENVELOPED_DATA, b"\xa0"].concat();
            assert_eq!(smime_type(&cms), Some("enveloped-data"));
        }
        let signed = [b"\x30\x80", SIGNED_DATA].concat();
        assert_eq!(smime_type(&signed), Some("signed-data"));
    }

    #[test]
    fn ignores_other_data() {
        for data in [
            &b""[..],
            b"\x30",
            b"\x30\x84\x00",
            b"Content-Type: text/plain",
        ] {
            assert_eq!(smime_type(data), None);
        }
    }
}
