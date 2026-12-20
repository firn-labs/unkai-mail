//! Outlook contacts and contact groups as vCards.

use chrono::{DateTime, Duration, NaiveDate, Utc};
use unkai_carddav::vcard::{
    ParsedVcard, VcardAddress, VcardEmail, VcardImpp, VcardPhone, VcardStructuredName, build_vcard,
};

use super::item::{Bytes, Item, Prop, Set, stable_uuid};

const DISPLAY_NAME: Prop = Prop::Tag(0x3001);
const COMPANY: Prop = Prop::Tag(0x3A16);
const KEYWORDS: Prop = Prop::Text(Set::PublicStrings, "Keywords");

const PHONES: &[(u16, &str)] = &[
    (0x3A1C, "cell"),
    (0x3A08, "work"),
    (0x3A1B, "work"),
    (0x3A57, "work"),
    (0x3A09, "home"),
    (0x3A2F, "home"),
    (0x3A1A, "other"),
    (0x3A1F, "other"),
    (0x3A1E, "other"),
    (0x3A1D, "other"),
    (0x3A02, "other"),
    (0x3A2E, "other"),
    (0x3A21, "other"),
    (0x3A24, "fax"),
    (0x3A25, "fax"),
    (0x3A23, "fax"),
];

/// Type, address, and the name it was shown with.
const EMAILS: [[u32; 3]; 3] = [
    [0x8082, 0x8083, 0x8084],
    [0x8092, 0x8093, 0x8094],
    [0x80A2, 0x80A3, 0x80A4],
];

/// Street, city, region, postal code, country.
const HOME_ADDRESS: [u16; 5] = [0x3A5D, 0x3A59, 0x3A5C, 0x3A5B, 0x3A5A];
const OTHER_ADDRESS: [u16; 5] = [0x3A63, 0x3A5F, 0x3A62, 0x3A61, 0x3A60];
const WORK_ADDRESS: [u32; 5] = [0x8045, 0x8046, 0x8047, 0x8048, 0x8049];

pub fn contact_to_vcard(item: &dyn Item, note: Option<String>, photo: Option<&[u8]>) -> String {
    let tag = |id| item.string(Prop::Tag(id));
    let named = |id| item.string(Prop::Named(Set::Address, id));
    let emails: Vec<VcardEmail> = EMAILS
        .iter()
        .filter_map(|[kind, address, shown]| {
            // Exchange stores internal names, which reach nobody outside.
            let is_exchange = named(*kind).is_some_and(|k| k.eq_ignore_ascii_case("EX"));
            named(if is_exchange { *shown } else { *address })
        })
        .map(|address| address.trim().to_string())
        .filter(|address| address.contains('@'))
        .map(|value| VcardEmail {
            kind: "other".into(),
            value,
        })
        .collect();
    let addresses = [
        ("work", WORK_ADDRESS.map(named)),
        ("home", HOME_ADDRESS.map(tag)),
        ("other", OTHER_ADDRESS.map(tag)),
    ]
    .into_iter()
    .filter(|(_, parts)| parts.iter().any(Option::is_some))
    .map(|(kind, parts)| {
        let [street, locality, region, postal_code, country] =
            parts.map(|part| part.unwrap_or_default().replace("\r\n", "\n"));
        VcardAddress {
            kind: kind.into(),
            street,
            locality,
            region,
            postal_code,
            country,
        }
    })
    .collect();
    let mut urls: Vec<String> = Vec::new();
    for url in [named(0x802B), tag(0x3A51), tag(0x3A50)]
        .into_iter()
        .flatten()
    {
        if !urls.contains(&url) {
            urls.push(url);
        }
    }
    let photo = photo.and_then(|data| Some((image_type(data)?, data.to_vec())));

    build_vcard(&ParsedVcard {
        uid: uid(item),
        display_name: item
            .string(DISPLAY_NAME)
            .or_else(|| named(0x8005))
            .or_else(|| item.string(COMPANY))
            .or_else(|| emails.first().map(|e| e.value.clone()))
            .unwrap_or_default(),
        structured_name: VcardStructuredName {
            family: tag(0x3A11).unwrap_or_default(),
            given: tag(0x3A06).unwrap_or_default(),
            additional: tag(0x3A44).unwrap_or_default(),
            prefix: tag(0x3A45).unwrap_or_default(),
            suffix: tag(0x3A05).unwrap_or_default(),
        },
        emails,
        phones: PHONES
            .iter()
            .filter_map(|(id, kind)| {
                Some(VcardPhone {
                    kind: kind.to_string(),
                    value: tag(*id)?,
                })
            })
            .collect(),
        organization: item.string(COMPANY),
        title: tag(0x3A17),
        // The profession, or else the department.
        role: tag(0x3A46).or_else(|| tag(0x3A18)),
        nickname: tag(0x3A4F),
        addresses,
        birthday: date(item, 0x80DE, 0x3A42),
        anniversary: date(item, 0x80DF, 0x3A41),
        urls,
        impp: named(0x8062)
            .map(|value| VcardImpp {
                kind: "other".into(),
                value,
            })
            .into_iter()
            .collect(),
        note: clean_text(note),
        categories: item.strings(KEYWORDS),
        photo_mime: photo.as_ref().map(|(mime, _)| mime.to_string()),
        photo_data: photo.map(|(_, data)| data),
        ..Default::default()
    })
}

/// The members are `mailto:` addresses, because that is all that is
/// certain about them.  Not every member is a contact.
pub fn group_to_vcard(item: &dyn Item, note: Option<String>) -> String {
    let named = |id| Prop::Named(Set::Address, id);
    let mut members: Vec<String> = Vec::new();
    for entry in item.binaries(named(0x8054)) {
        let Some(address) = member_address(entry) else {
            continue;
        };
        let member = format!("mailto:{address}");
        if !members.contains(&member) {
            members.push(member);
        }
    }
    build_vcard(&ParsedVcard {
        uid: uid(item),
        display_name: item
            .string(named(0x8053))
            .or_else(|| item.string(DISPLAY_NAME))
            .unwrap_or_default(),
        kind: "group".into(),
        members,
        note: clean_text(note),
        categories: item.strings(KEYWORDS),
        ..Default::default()
    })
}

/// Empty if there is nothing to make one from.
fn uid(item: &dyn Item) -> String {
    stable_uuid(item).map_or(String::new(), |id| id.to_string())
}

pub fn clean_text(text: Option<String>) -> Option<String> {
    // Some texts end with a NUL, which no server accepts.
    let is_text = |c: &char| !c.is_control() || matches!(c, '\n' | '\t');
    text.map(|t| {
        t.replace("\r\n", "\n")
            .chars()
            .filter(is_text)
            .collect::<String>()
    })
    .map(|t| t.trim().to_string())
    .filter(|t| !t.is_empty())
}

/// Newer versions of Outlook store the plain date.  Older ones only have
/// the moment the day starts where the user was.
fn date(item: &dyn Item, local: u32, utc: u16) -> Option<String> {
    let date = match item.time(Prop::Named(Set::Address, local)) {
        Some(time) => time.date_naive(),
        None => nearest_day(item.time(Prop::Tag(utc))?),
    };
    Some(date.format("%Y-%m-%d").to_string())
}

/// The day that starts at about this time, in an unknown time zone.
pub fn nearest_day(start: DateTime<Utc>) -> NaiveDate {
    (start + Duration::hours(12)).date_naive()
}

/// The address in a one-off entry ID: a name, a type and an address.
fn member_address(entry: &[u8]) -> Option<String> {
    const ONE_OFF: [u8; 16] = [
        0x81, 0x2B, 0x1F, 0xA4, 0xBE, 0xA3, 0x10, 0x19, 0x9D, 0x6E, 0x00, 0xDD, 0x01, 0x0F, 0x54,
        0x02,
    ];
    let mut bytes = Bytes(entry);
    bytes.take(4)?;
    if bytes.take(16)? != ONE_OFF {
        return None;
    }
    bytes.take(2)?;
    let is_unicode = bytes.u16()? & 0x8000 != 0;
    let text = if is_unicode {
        bytes.utf16(bytes.0.len() / 2)?
    } else {
        // Addresses are ASCII, and names aren't needed.
        String::from_utf8_lossy(bytes.0).into_owned()
    };
    let address = text.split('\0').nth(2)?.trim();
    address.contains('@').then(|| address.to_string())
}

fn image_type(data: &[u8]) -> Option<&'static str> {
    let types: [(&[u8], _); 4] = [
        (b"\xFF\xD8\xFF", "image/jpeg"),
        (b"\x89PNG", "image/png"),
        (b"GIF8", "image/gif"),
        (b"BM", "image/bmp"),
    ];
    types
        .iter()
        .find(|(start, _)| data.starts_with(start))
        .map(|(_, mime)| *mime)
}

#[cfg(test)]
mod tests {
    use super::super::item::tests::{FakeItem, Value};
    use super::*;
    use unkai_carddav::parse_vcard;

    #[test]
    fn exchange_addresses_are_replaced_or_left_out() {
        let named = |id| Prop::Named(Set::Address, id);
        let item = FakeItem::new(&[
            (named(0x8082), Value::Text("EX")),
            (named(0x8083), Value::Text("/O=ORG/CN=EVA")),
            (named(0x8084), Value::Text("eva@example.com")),
            (named(0x8092), Value::Text("EX")),
            (named(0x8093), Value::Text("/O=ORG/CN=TOM")),
            (named(0x8094), Value::Text("Tom")),
            (Prop::Tag(0x3A42), Value::Time("1985-12-09T23:00:00Z")),
        ]);
        let card = contact_to_vcard(&item, None, None);
        assert_eq!(card.matches("EMAIL").count(), 1);
        assert!(card.contains(":eva@example.com") && !card.contains("ORG"));
        assert!(card.contains("FN:eva@example.com"));
        assert!(card.contains("BDAY:1985-12-10"));
    }

    #[test]
    fn groups_list_their_members() {
        let entry = |address: &str| {
            let mut data = vec![0; 4];
            data.extend([
                0x81, 0x2B, 0x1F, 0xA4, 0xBE, 0xA3, 0x10, 0x19, 0x9D, 0x6E, 0x00, 0xDD, 0x01, 0x0F,
                0x54, 0x02, 0, 0, 1, 0x90,
            ]);
            data.extend(
                format!("Näme\0SMTP\0{address}\0")
                    .encode_utf16()
                    .flat_map(u16::to_le_bytes),
            );
            data
        };
        let named = |id| Prop::Named(Set::Address, id);
        let entries = vec![entry("a@example.com"), vec![1, 2], entry("nobody")];
        let item = FakeItem::new(&[
            (named(0x8053), Value::Text("Team")),
            (Prop::Tag(0x300B), Value::Data((0..16).collect())),
            (named(0x8054), Value::Datas(entries)),
        ]);
        let card = parse_vcard(&group_to_vcard(&item, None)).unwrap();
        assert_eq!(card.uid, "00010203-0405-0607-0809-0a0b0c0d0e0f");
        assert_eq!((&*card.kind, &*card.display_name), ("group", "Team"));
        assert_eq!(card.members, ["mailto:a@example.com"]);
    }
}
