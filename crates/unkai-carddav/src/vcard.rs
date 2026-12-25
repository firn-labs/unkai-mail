//! vCard → flat struct mapping.
//!
//! `unkai_core::content_line` reads the lines; here we give the
//! properties their meaning.  Changes to an existing card go through
//! [`crate::edit_vcard`], because this struct knows only a part of it.
//!
//! # Field selection
//!
//! Address-autocomplete needs name + email + photo at minimum; we
//! also keep phone numbers and the organisation since they're
//! cheap to grab and useful for the contact card. Birthday, address,
//! categories etc. live in `vcard_raw` for now — the row stays
//! re-extractable when we build a richer contact view later.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;

use unkai_core::UnkaiError;
use unkai_core::content_line::{self, Property, escape, split_value, unescape};
use unkai_core::{image, merge};

use crate::entry::{Entry, unique};

/// The fields we lift out of a vCard. `uid` is required by RFC 6350,
/// so a missing UID makes the vCard unusable for sync (we have no
/// stable identifier) and we surface that as an error rather than
/// fabricating one — the caller will skip and warn.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParsedVcard {
    pub uid: String,
    pub display_name: String,
    pub emails: Vec<VcardEmail>,
    pub phones: Vec<VcardPhone>,
    pub organization: Option<String>,
    pub title: Option<String>,
    pub addresses: Vec<VcardAddress>,
    pub birthday: Option<String>,
    pub urls: Vec<String>,
    pub note: Option<String>,
    pub photo_mime: Option<String>,
    pub photo_data: Option<Vec<u8>>,
    /// `KIND` property (RFC 6350 §6.1.4).  Lower-cased, empty
    /// when absent.  We currently care about `"group"` so the
    /// store can treat group cards as a separate kind, leaving
    /// individual contacts unaffected.
    pub kind: String,
    /// `MEMBER` property values for `KIND:group` cards (RFC
    /// 6350 §6.6.5).  We preserve the URI as written
    /// (`urn:uuid:<uid>` / `mailto:<addr>`) and let callers
    /// resolve them to other vCards.  Empty for non-group cards.
    pub members: Vec<String>,
    /// `CATEGORIES` tag list (RFC 6350 §6.7.1) — what NC's
    /// Contacts UI calls "Kontaktgruppen" and what iOS shows
    /// as Groups.  Comma-separated on the wire; we keep them
    /// as a Vec so callers can mutate individual tags without
    /// re-parsing.  Empty when the vCard has no CATEGORIES.
    pub categories: Vec<String>,
    // ── #143: vCard 4 fields surfaced in the contact form ──────
    /// `N` structured name parts (family / given / additional /
    /// prefix / suffix).  Empty when the card only carried FN.
    pub structured_name: VcardStructuredName,
    /// `NICKNAME` — single value (we collapse comma-separated
    /// lists into the first entry, matching how every client
    /// renders them).
    pub nickname: Option<String>,
    /// `ANNIVERSARY` — same wire shape as BDAY.
    pub anniversary: Option<String>,
    /// `GENDER` — raw vCard string per RFC 6350 §6.2.7.
    pub gender: Option<String>,
    /// `IMPP` — instant-messaging URIs with kind hints.
    pub impp: Vec<VcardImpp>,
    /// `ROLE` — function within the organisation, distinct from
    /// TITLE.
    pub role: Option<String>,
    /// `LANG` — BCP-47 language tags in preference order.
    pub languages: Vec<String>,
    /// `GEO` — vCard `geo:<lat>,<lon>` URI, kept raw.
    pub geo: Option<String>,
    /// `TZ` — IANA tag or UTC offset, kept raw.
    pub timezone: Option<String>,
    /// `KEY` — public-key material (PGP / X.509) either inline
    /// or by URL.  Round-tripped today; UI surface deferred to
    /// a future key-management issue.
    pub keys: Vec<String>,
}

impl ParsedVcard {
    /// Bring the user's edit, from `base` to `mine`, into a card that
    /// changed on the server, see [`merge`].
    pub fn merge(base: Self, mine: Self, theirs: Self) -> Self {
        macro_rules! merged {
            ($how:ident: $field:ident) => {
                merge::$how(base.$field, mine.$field, theirs.$field)
            };
        }
        // The bytes of a photo mean nothing without their type.
        let (photo_mime, photo_data) = merge::value(
            (base.photo_mime, base.photo_data),
            (mine.photo_mime, mine.photo_data),
            (theirs.photo_mime, theirs.photo_data),
        );
        Self {
            uid: theirs.uid,
            display_name: merged!(value: display_name),
            emails: merged!(list: emails),
            phones: merged!(list: phones),
            organization: merged!(value: organization),
            title: merged!(value: title),
            addresses: merged!(list: addresses),
            birthday: merged!(value: birthday),
            urls: merged!(list: urls),
            note: merged!(value: note),
            photo_mime,
            photo_data,
            kind: merged!(value: kind),
            members: merged!(list: members),
            categories: merged!(list: categories),
            structured_name: merged!(value: structured_name),
            nickname: merged!(value: nickname),
            anniversary: merged!(value: anniversary),
            gender: merged!(value: gender),
            impp: merged!(list: impp),
            role: merged!(value: role),
            languages: merged!(list: languages),
            geo: merged!(value: geo),
            timezone: merged!(value: timezone),
            keys: merged!(list: keys),
        }
    }
}

/// One vCard `N` structured-name property.  Mirrors
/// `unkai_core::models::StructuredName` so the carddav crate can
/// stay free of the core models dependency.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct VcardStructuredName {
    pub family: String,
    pub given: String,
    pub additional: String,
    pub prefix: String,
    pub suffix: String,
}

impl VcardStructuredName {
    pub fn is_empty(&self) -> bool {
        self.family.trim().is_empty()
            && self.given.trim().is_empty()
            && self.additional.trim().is_empty()
            && self.prefix.trim().is_empty()
            && self.suffix.trim().is_empty()
    }
}

/// One vCard `IMPP` property — IM URI plus a kind hint pulled
/// from `TYPE=` or inferred from the URI scheme.  Mirrors
/// `unkai_core::models::ContactImpp`.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct VcardImpp {
    pub kind: String,
    pub value: String,
}

/// One vCard `ADR` property. Mirrors `unkai_core::models::ContactAddress`
/// so the carddav crate can stay free of the core models dependency.
/// `Serialize + Deserialize` so it round-trips inside `RawContact`
/// over the Tauri IPC boundary.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct VcardAddress {
    pub kind: String,
    pub street: String,
    pub locality: String,
    pub region: String,
    pub postal_code: String,
    pub country: String,
}

/// One vCard `TEL` property — the number plus a kind hint pulled
/// from `TYPE=`. Mirrors `unkai_core::models::ContactPhone`; same
/// dependency-direction reasoning as `VcardAddress`.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct VcardPhone {
    pub kind: String,
    pub value: String,
}

/// One vCard `EMAIL` property. Same shape as `VcardPhone`; the
/// kind hint comes from `TYPE=home` / `TYPE=work` (with the legacy
/// `INTERNET` collapsed into `"other"`).
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct VcardEmail {
    pub kind: String,
    pub value: String,
}

/// Parse a single vCard string. The input is the raw `BEGIN:VCARD … END:VCARD`
/// block; only the first card is read even if more follow. A missing
/// UID is an error here — the sync paths need a stable identifier and
/// must not fabricate one (see the `ParsedVcard::uid` doc).
pub fn parse_vcard(raw: &str) -> Result<ParsedVcard, UnkaiError> {
    let card = cards(raw)
        .next()
        .ok_or_else(|| UnkaiError::Protocol("no complete vCard".to_string()))?;
    let parsed = card_to_parsed(&card);
    if parsed.uid.is_empty() {
        return Err(UnkaiError::Protocol("vCard missing UID".to_string()));
    }
    Ok(parsed)
}

/// Parse a whole `.vcf` file, which may concatenate any number of
/// `BEGIN:VCARD … END:VCARD` blocks — the standard shape of a
/// multi-contact addressbook export (#484).
///
/// Two deliberate differences from [`parse_vcard`], both because this
/// feeds the *import* flow rather than sync:
///
/// - **Broken parts are left out, not fatal** — one broken record in a
///   500-contact export shouldn't kill the other 499. The call only
///   errors when there is no complete card in the file.
/// - **A missing UID is tolerated** — the card comes back with an
///   empty `uid` and the import caller mints a fresh one before
///   writing. Exports from address-book tools that predate vCard 4
///   routinely omit UID, and unlike sync there is no existing server
///   resource the identifier has to line up with.
pub fn parse_vcards(raw: &str) -> Result<Vec<ParsedVcard>, UnkaiError> {
    let parsed: Vec<_> = cards(raw).map(|card| card_to_parsed(&card)).collect();
    if parsed.is_empty() {
        return Err(UnkaiError::Protocol("no vCards found in file".to_string()));
    }
    Ok(parsed)
}

/// The properties of each complete card.
///
/// Cards don't contain each other, so a `BEGIN` also ends a card whose
/// `END` is missing. Otherwise it would swallow the rest of the file.
fn cards(raw: &str) -> impl Iterator<Item = Vec<Property>> {
    let mut lines = content_line::lines(raw);
    let mut open: Option<Vec<Property>> = None;
    std::iter::from_fn(move || {
        loop {
            let Some(property) = Property::parse(&lines.next()?) else {
                continue;
            };
            let is_card = property.value.trim().eq_ignore_ascii_case("VCARD");
            match property.name.as_str() {
                "BEGIN" if is_card => {
                    if open.replace(Vec::new()).is_some() {
                        tracing::warn!("left out a vCard without an end");
                    }
                }
                "END" if is_card => {
                    if let Some(card) = open.take() {
                        return Some(card);
                    }
                }
                _ => {
                    if let Some(card) = &mut open {
                        card.push(property);
                    }
                }
            }
        }
    })
}

/// Walk one parsed card's properties into our flat struct. `uid`
/// stays an empty string when the card has none — the two public
/// entry points above decide whether that's an error (sync) or
/// fixable (import).
///
/// Of a property that should be there once, the last one with a value
/// counts.
fn card_to_parsed(properties: &[Property]) -> ParsedVcard {
    let mut card = ParsedVcard::default();
    for prop in properties {
        let value = prop.value.as_str();
        let set = |field: &mut Option<String>| {
            let new = text(value);
            if !new.is_empty() {
                *field = Some(new);
            }
        };
        match prop.name.as_str() {
            // An empty UID can't identify anything.
            "UID" => card.uid = text(value),
            "FN" => {
                let name = text(value);
                if !name.is_empty() {
                    card.display_name = name;
                }
            }
            "N" => {
                // Family;Given;Additional;Prefix;Suffix, RFC 6350 §6.2.2.
                let mut parts = split_text(value, &[';']).into_iter();
                let mut next = || parts.next().unwrap_or_default();
                let name = VcardStructuredName {
                    family: next(),
                    given: next(),
                    additional: next(),
                    prefix: next(),
                    suffix: next(),
                };
                if !name.is_empty() {
                    card.structured_name = name;
                }
            }
            "EMAIL" => card.emails.extend(Entry::read(prop)),
            "TEL" => card.phones.extend(Entry::read(prop)),
            "ADR" => card.addresses.extend(Entry::read(prop)),
            "IMPP" => card.impp.extend(Entry::read(prop)),
            "URL" => card.urls.extend(Entry::read(prop)),
            "LANG" => card.languages.extend(Entry::read(prop)),
            "KEY" => card.keys.extend(Entry::read(prop)),
            "MEMBER" | "X-ADDRESSBOOKSERVER-MEMBER" => card.members.extend(Entry::read(prop)),
            "ORG" => {
                // ORG is Company;Department;... — first segment is the
                // organisation proper.
                let first = split_text(value, &[';']).swap_remove(0);
                if !first.is_empty() {
                    card.organization = Some(first);
                }
            }
            // The spelling with X- is the one from before vCard 4.0.
            "KIND" | "X-ADDRESSBOOKSERVER-KIND" => card.kind = value.trim().to_ascii_lowercase(),
            // Separated by commas per RFC 6350, by semicolons in some
            // old cards.
            "CATEGORIES" => card.categories.extend(
                split_text(value, &[',', ';'])
                    .into_iter()
                    .filter(|c| !c.is_empty()),
            ),
            "NICKNAME" => {
                // RFC 6350 §6.2.3 allows a list, but everyone shows
                // a single nickname.
                let first = split_text(value, &[','])
                    .into_iter()
                    .find(|s| !s.is_empty());
                card.nickname = first.or(card.nickname.take());
            }
            "PHOTO" => {
                if let Some((media_type, bytes)) = decode_photo(value) {
                    card.photo_mime = Some(media_type.to_string());
                    card.photo_data = Some(bytes);
                }
            }
            "TITLE" => set(&mut card.title),
            "ROLE" => set(&mut card.role),
            "BDAY" => set(&mut card.birthday),
            // Nextcloud's name for it in the vCard 3.0 form it syncs.
            "ANNIVERSARY" | "X-ANNIVERSARY" => set(&mut card.anniversary),
            "NOTE" => set(&mut card.note),
            "GENDER" => set(&mut card.gender),
            "GEO" => set(&mut card.geo),
            "TZ" => set(&mut card.timezone),
            _ => {}
        }
    }
    // Some cards list the same value with and without a TYPE, or in both
    // spellings of a property.
    unique(&mut card.emails);
    unique(&mut card.phones);
    unique(&mut card.addresses);
    unique(&mut card.impp);
    unique(&mut card.urls);
    unique(&mut card.languages);
    unique(&mut card.keys);
    unique(&mut card.members);
    unique(&mut card.categories);

    // FN is what RFC 6350 says clients should display.
    if card.display_name.is_empty() {
        let name = &card.structured_name;
        let full = format!("{} {}", name.given, name.family).trim().to_string();
        card.display_name = Some(full)
            .filter(|name| !name.is_empty())
            .or_else(|| card.emails.first().map(|email| email.value.clone()))
            .unwrap_or_else(|| "(unnamed)".to_string());
    }
    card
}

/// A property value without its escaping.
pub(crate) fn text(value: &str) -> String {
    unescape(value.trim())
}

/// Split a structured value or a list.  Returns at least one part.
pub(crate) fn split_text(value: &str, separators: &[char]) -> Vec<String> {
    split_value(value, separators)
        .into_iter()
        .map(text)
        .collect()
}

/// Read a PHOTO property.  vCard 4 has a data URI, `data:image/jpeg;base64,…`,
/// and vCard 3 only the base64 text.
///
/// The bytes tell what they are, not the card.  Links and formats we
/// don't know are left out.
fn decode_photo(value: &str) -> Option<(&'static str, Vec<u8>)> {
    let base64 = match value.trim().strip_prefix("data:") {
        Some(uri) => uri.split_once(',')?.1,
        None => value,
    };
    let clean: String = base64.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = BASE64.decode(clean).ok()?;
    Some((image::media_type(&bytes)?, bytes))
}

/// The value of a photo as a data URI.
pub(crate) fn photo_uri(bytes: &[u8]) -> String {
    let media_type = image::media_type(bytes).unwrap_or("application/octet-stream");
    format!("data:{media_type};base64,{}", BASE64.encode(bytes))
}

/// The value of `N`, which RFC 6350 requires. Without its parts the whole
/// name goes to the family name, which everyone can read.
pub(crate) fn name_value(card: &ParsedVcard) -> String {
    let name = &card.structured_name;
    if name.is_empty() {
        return format!("{};;;;", escape(&card.display_name));
    }
    [
        &name.family,
        &name.given,
        &name.additional,
        &name.prefix,
        &name.suffix,
    ]
    .map(|part| escape(part))
    .join(";")
}

/// Render a new card.  An existing one is changed with
/// [`crate::edit_vcard`], or everything we don't know would be lost.
///
/// We emit **vCard 4.0** because it's the format Nextcloud itself
/// generates today and it has the cleanest PHOTO encoding (a
/// `data:` URI rather than the awkward vCard-3 base64-with-params
/// form).
pub fn build_vcard(card: &ParsedVcard) -> String {
    fn entries<T: Entry>(lines: &mut Vec<String>, name: &str, list: &[T]) {
        lines.extend(list.iter().map(|entry| entry.line(name).to_string()));
    }
    fn field(lines: &mut Vec<String>, name: &str, value: &Option<String>) {
        if let Some(value) = value.as_deref().filter(|v| !v.trim().is_empty()) {
            lines.push(format!("{name}:{}", escape(value)));
        }
    }
    let mut lines = vec!["BEGIN:VCARD".to_string(), "VERSION:4.0".to_string()];
    let out = &mut lines;
    out.push(format!("UID:{}", escape(&card.uid)));
    out.push(format!("FN:{}", escape(&card.display_name)));
    out.push(format!("N:{}", name_value(card)));
    field(out, "NICKNAME", &card.nickname);
    entries(out, "EMAIL", &card.emails);
    entries(out, "TEL", &card.phones);
    field(out, "ORG", &card.organization);
    field(out, "TITLE", &card.title);
    entries(out, "ADR", &card.addresses);
    field(out, "BDAY", &card.birthday);
    field(out, "ANNIVERSARY", &card.anniversary);
    field(out, "GENDER", &card.gender);
    field(out, "ROLE", &card.role);
    entries(out, "IMPP", &card.impp);
    entries(out, "LANG", &card.languages);
    field(out, "GEO", &card.geo);
    field(out, "TZ", &card.timezone);
    entries(out, "KEY", &card.keys);
    entries(out, "URL", &card.urls);
    field(out, "NOTE", &card.note);
    if !card.categories.is_empty() {
        out.push(format!("CATEGORIES:{}", categories_value(card)));
    }
    if let Some(bytes) = &card.photo_data {
        out.push(format!("PHOTO:{}", photo_uri(bytes)));
    }
    // Groups in both spellings, because some programs only know the one
    // from before vCard 4.0 (#133 / #113).
    if !card.kind.is_empty() {
        out.push(format!("KIND:{}", escape(&card.kind)));
        if card.kind.eq_ignore_ascii_case("group") {
            out.push(format!("X-ADDRESSBOOKSERVER-KIND:{}", escape(&card.kind)));
            entries(out, "MEMBER", &card.members);
            entries(out, "X-ADDRESSBOOKSERVER-MEMBER", &card.members);
        }
    }
    out.push("END:VCARD".to_string());
    content_line::join(lines)
}

pub(crate) fn categories_value(card: &ParsedVcard) -> String {
    let escaped: Vec<_> = card.categories.iter().map(|c| escape(c)).collect();
    escaped.join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_minimal_vcard() {
        let raw = "BEGIN:VCARD\r\n\
                   VERSION:3.0\r\n\
                   UID:abc-123\r\n\
                   FN:Alice Example\r\n\
                   EMAIL;TYPE=INTERNET:alice@example.com\r\n\
                   TEL;TYPE=CELL:+1 555 0100\r\n\
                   ORG:Example Corp;Engineering\r\n\
                   END:VCARD\r\n";
        let p = parse_vcard(raw).unwrap();
        assert_eq!(p.uid, "abc-123");
        assert_eq!(p.display_name, "Alice Example");
        assert_eq!(p.emails.len(), 1);
        // INTERNET collapses to "other" — vCard 3 puts INTERNET on
        // every email and it carries no useful info.
        assert_eq!(p.emails[0].kind, "other");
        assert_eq!(p.emails[0].value, "alice@example.com");
        assert_eq!(p.phones.len(), 1);
        assert_eq!(p.phones[0].kind, "cell");
        assert_eq!(p.phones[0].value, "+1 555 0100");
        assert_eq!(p.organization.as_deref(), Some("Example Corp"));
        assert!(p.photo_data.is_none());
    }

    #[test]
    fn languages_and_note_round_trip_through_build_and_parse() {
        // #522 regression net: LANG entries and NOTE must survive a
        // build → parse cycle, since the update path re-parses the
        // vCard it just built to hydrate the cache row.
        let card = ParsedVcard {
            uid: "rt-1".into(),
            display_name: "Alice Example".into(),
            languages: vec!["en".into(), "de".into()],
            note: Some("hello".into()),
            ..Default::default()
        };
        let raw = build_vcard(&card);
        let p = parse_vcard(&raw).unwrap();
        assert_eq!(p.languages, vec!["en".to_string(), "de".to_string()]);
        assert_eq!(p.note.as_deref(), Some("hello"));
    }

    #[test]
    fn falls_back_to_n_when_fn_absent() {
        let raw = "BEGIN:VCARD\r\n\
                   VERSION:3.0\r\n\
                   UID:nofn\r\n\
                   N:Smith;Bob;;;\r\n\
                   END:VCARD\r\n";
        let p = parse_vcard(raw).unwrap();
        assert_eq!(p.display_name, "Bob Smith");
    }

    #[test]
    fn missing_uid_is_an_error() {
        let raw = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:X\r\nEND:VCARD\r\n";
        assert!(parse_vcard(raw).is_err());
    }

    // ── parse_vcards — the multi-card import entry point (#484) ──

    #[test]
    fn parses_multiple_concatenated_cards() {
        let raw = "BEGIN:VCARD\r\n\
                   VERSION:3.0\r\n\
                   UID:one\r\n\
                   FN:Alice Example\r\n\
                   END:VCARD\r\n\
                   BEGIN:VCARD\r\n\
                   VERSION:4.0\r\n\
                   UID:two\r\n\
                   FN:Bob Example\r\n\
                   EMAIL:bob@example.com\r\n\
                   END:VCARD\r\n";
        let cards = parse_vcards(raw).unwrap();
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0].uid, "one");
        assert_eq!(cards[0].display_name, "Alice Example");
        assert_eq!(cards[1].uid, "two");
        assert_eq!(cards[1].emails[0].value, "bob@example.com");
    }

    #[test]
    fn import_keeps_cards_without_uid() {
        // Unlike the sync path, import tolerates a missing UID — the
        // caller mints one. The card must come back, uid empty.
        let raw = "BEGIN:VCARD\r\n\
                   VERSION:3.0\r\n\
                   FN:No Uid\r\n\
                   END:VCARD\r\n";
        let cards = parse_vcards(raw).unwrap();
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].uid, "");
        assert_eq!(cards[0].display_name, "No Uid");
    }

    #[test]
    fn empty_input_is_an_error_for_import() {
        assert!(parse_vcards("").is_err());
        assert!(parse_vcards("this is not a vcard at all").is_err());
    }

    #[test]
    fn build_then_parse_round_trips_unescaped_fields() {
        // The common case: no characters that need escaping.
        let original = ParsedVcard {
            uid: "abc-123".into(),
            display_name: "Alice Example".into(),
            emails: vec![
                VcardEmail {
                    kind: "home".into(),
                    value: "alice@example.com".into(),
                },
                VcardEmail {
                    kind: "work".into(),
                    value: "alice@work.com".into(),
                },
            ],
            phones: vec![
                VcardPhone {
                    kind: "cell".into(),
                    value: "+1 555 0100".into(),
                },
                VcardPhone {
                    kind: "work".into(),
                    value: "+1 555 0200".into(),
                },
            ],
            organization: Some("Example Corp".into()),
            ..Default::default()
        };
        let raw = build_vcard(&original);
        assert!(raw.starts_with("BEGIN:VCARD\r\nVERSION:4.0\r\n"));

        let parsed = parse_vcard(&raw).expect("re-parse");
        assert_eq!(parsed.uid, "abc-123");
        assert_eq!(parsed.display_name, "Alice Example");
        assert_eq!(parsed.emails.len(), 2);
        assert_eq!(parsed.emails[0].kind, "home");
        assert_eq!(parsed.emails[0].value, "alice@example.com");
        assert_eq!(parsed.emails[1].kind, "work");
        assert_eq!(parsed.emails[1].value, "alice@work.com");
        assert_eq!(parsed.phones.len(), 2);
        assert_eq!(parsed.phones[0].kind, "cell");
        assert_eq!(parsed.phones[0].value, "+1 555 0100");
        assert_eq!(parsed.phones[1].kind, "work");
        assert_eq!(parsed.phones[1].value, "+1 555 0200");
        assert_eq!(parsed.organization.as_deref(), Some("Example Corp"));
    }

    #[test]
    fn special_characters_survive_every_edit() {
        let odd = |name: &str| Some(format!("{name}; a, b\\n\\; c\nnext \\"));
        let field = |name: &str| odd(name).unwrap();
        let card = ParsedVcard {
            uid: "u".into(),
            display_name: field("fn"),
            organization: odd("org"),
            title: odd("title"),
            note: odd("note"),
            nickname: odd("nick"),
            role: odd("role"),
            categories: vec![field("one"), field("two")],
            structured_name: VcardStructuredName {
                family: field("family"),
                given: field("given"),
                suffix: field("suffix"),
                ..Default::default()
            },
            addresses: vec![VcardAddress {
                kind: "work".into(),
                street: field("street"),
                locality: field("town"),
                country: field("country"),
                ..Default::default()
            }],
            keys: vec!["data:application/pgp-keys;base64,AAAA".into()],
            ..Default::default()
        };
        let once = build_vcard(&card);
        let parsed = parse_vcard(&once).unwrap();
        assert_eq!(parsed.organization, card.organization);
        assert_eq!(parsed.note, card.note);
        assert_eq!(parsed.categories, card.categories);
        assert_eq!(parsed.structured_name.family, field("family"));
        assert_eq!(parsed.structured_name.suffix, field("suffix"));
        assert_eq!(parsed.addresses[0].country, field("country"));
        assert_eq!(parsed.keys, card.keys);
        assert_eq!(build_vcard(&parsed), once);
    }

    #[test]
    fn reads_the_anniversary_of_a_converted_card() {
        // As Nextcloud delivers a vCard 4.0 during a sync.
        let raw = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u\r\nFN:Ada\r\n\
                   ITEM1.X-ABDATE;VALUE=DATE-AND-OR-TIME:2011-06-04\r\n\
                   ITEM1.X-ABLABEL:_$!<Anniversary>!$_\r\n\
                   X-ANNIVERSARY;VALUE=DATE-AND-OR-TIME:2011-06-04\r\nEND:VCARD\r\n";
        let card = parse_vcard(raw).unwrap();
        assert_eq!(card.anniversary.as_deref(), Some("2011-06-04"));
    }

    #[test]
    fn build_escapes_special_characters() {
        // Build-side correctness: special chars in input must end up
        // as escape sequences in the wire format.
        let card = ParsedVcard {
            uid: "u".into(),
            display_name: "Smith; Jr., \"Bob\"".into(),
            organization: Some("A, B; C".into()),
            ..Default::default()
        };
        let raw = build_vcard(&card);
        // Quotes are not vCard-special; only `;` and `,` are escaped.
        assert!(raw.contains("FN:Smith\\; Jr.\\, \"Bob\""));
        assert!(raw.contains("ORG:A\\, B\\; C"));
    }

    #[test]
    fn build_folds_long_photo_line() {
        // A 200-byte payload is well past one line — make sure the
        // output has no physical line longer than 75 octets and that
        // continuation lines start with a single space.
        let card = ParsedVcard {
            uid: "p".into(),
            display_name: "Big Photo".into(),
            photo_mime: Some("image/png".into()),
            photo_data: Some(vec![0u8; 200]),
            ..Default::default()
        };
        let raw = build_vcard(&card);
        for line in raw.split("\r\n").filter(|l| !l.is_empty()) {
            assert!(
                line.len() <= 75,
                "line longer than 75 bytes: {} ({line:?})",
                line.len()
            );
        }
        // At least one folded continuation line present.
        assert!(raw.contains("\r\n "));
    }

    #[test]
    fn parses_extended_fields() {
        let raw = "BEGIN:VCARD\r\n\
                   VERSION:4.0\r\n\
                   UID:ext-1\r\n\
                   FN:Erika Mustermann\r\n\
                   TITLE:CTO\r\n\
                   BDAY:1985-10-31\r\n\
                   URL:https://example.com\r\n\
                   URL:https://example.com/blog\r\n\
                   NOTE:Met at the conference\r\n\
                   ADR;TYPE=work:;;Hauptstr. 1;Berlin;BE;10115;DE\r\n\
                   ADR;TYPE=home:;;Side St 7;Munich;BY;80331;DE\r\n\
                   END:VCARD\r\n";
        let p = parse_vcard(raw).unwrap();
        assert_eq!(p.title.as_deref(), Some("CTO"));
        assert_eq!(p.birthday.as_deref(), Some("1985-10-31"));
        assert_eq!(p.urls.len(), 2);
        assert_eq!(p.note.as_deref(), Some("Met at the conference"));
        assert_eq!(p.addresses.len(), 2);
        assert_eq!(p.addresses[0].kind, "work");
        assert_eq!(p.addresses[0].street, "Hauptstr. 1");
        assert_eq!(p.addresses[0].locality, "Berlin");
        assert_eq!(p.addresses[1].kind, "home");
    }

    /// Regression: properties with a group (`item1.ADR`, `item2.TEL`, …)
    /// were silently dropped.
    #[test]
    fn parses_group_qualified_properties() {
        let raw = "BEGIN:VCARD\r\n\
                   VERSION:3.0\r\n\
                   UID:grp-1\r\n\
                   FN:Test User\r\n\
                   item1.ADR;type=HOME;type=pref:;;Teststraße 6;Nenningen;;;Deutschland\r\n\
                   item2.TEL;type=CELL:+49 555 0100\r\n\
                   item3.EMAIL;type=INTERNET:user@example.com\r\n\
                   item4.URL:https://example.com\r\n\
                   END:VCARD\r\n";
        let p = parse_vcard(raw).unwrap();
        assert_eq!(
            p.addresses.len(),
            1,
            "ADR should parse despite group prefix"
        );
        assert_eq!(p.addresses[0].street, "Teststraße 6");
        assert_eq!(p.addresses[0].locality, "Nenningen");
        assert_eq!(p.addresses[0].country, "Deutschland");
        assert_eq!(p.addresses[0].kind, "home");
        assert_eq!(p.phones.len(), 1, "TEL should parse despite group prefix");
        assert_eq!(p.phones[0].value, "+49 555 0100");
        assert_eq!(p.emails.len(), 1, "EMAIL should parse despite group prefix");
        assert_eq!(p.emails[0].value, "user@example.com");
        assert_eq!(p.urls.len(), 1, "URL should parse despite group prefix");
    }

    #[test]
    fn extended_fields_round_trip() {
        let original = ParsedVcard {
            uid: "rt-1".into(),
            display_name: "Erika Mustermann".into(),
            title: Some("CTO".into()),
            birthday: Some("1985-10-31".into()),
            urls: vec!["https://example.com".into()],
            note: Some("hi".into()),
            addresses: vec![VcardAddress {
                kind: "work".into(),
                street: "Hauptstr. 1".into(),
                locality: "Berlin".into(),
                region: "BE".into(),
                postal_code: "10115".into(),
                country: "DE".into(),
            }],
            ..Default::default()
        };
        let raw = build_vcard(&original);
        let parsed = parse_vcard(&raw).expect("re-parse");
        assert_eq!(parsed.title.as_deref(), Some("CTO"));
        assert_eq!(parsed.birthday.as_deref(), Some("1985-10-31"));
        assert_eq!(parsed.urls, vec!["https://example.com"]);
        assert_eq!(parsed.note.as_deref(), Some("hi"));
        assert_eq!(parsed.addresses.len(), 1);
        assert_eq!(parsed.addresses[0].kind, "work");
        assert_eq!(parsed.addresses[0].street, "Hauptstr. 1");
        assert_eq!(parsed.addresses[0].country, "DE");
    }

    #[test]
    fn decodes_data_uri_photo() {
        // 1x1 GIF, base64.
        let raw = "BEGIN:VCARD\r\n\
                   VERSION:4.0\r\n\
                   UID:p1\r\n\
                   FN:With Photo\r\n\
                   PHOTO:data:image/gif;base64,R0lGODlhAQABAAAAACw=\r\n\
                   END:VCARD\r\n";
        let p = parse_vcard(raw).unwrap();
        assert_eq!(p.photo_mime.as_deref(), Some("image/gif"));
        assert!(!p.photo_data.unwrap().is_empty());
    }

    #[test]
    fn a_broken_card_does_not_take_others_with_it() {
        let good = |uid: &str| format!("BEGIN:VCARD\r\nUID:{uid}\r\nFN:{uid}\r\nEND:VCARD\r\n");
        let raw = format!(
            "{}BEGIN:VCARD\r\nFN:No end\r\n{}begin:vcard\nno property\nuid:3\nend:vcard\n",
            good("1"),
            good("2")
        );
        let uids: Vec<_> = parse_vcards(&raw)
            .unwrap()
            .into_iter()
            .map(|card| card.uid)
            .collect();
        assert_eq!(uids, ["1", "2", "3"]);
        // A cut off download must not replace the contact.
        assert!(parse_vcard("BEGIN:VCARD\r\nUID:1\r\nFN:Ada\r\n").is_err());
    }

    #[test]
    fn a_photo_is_what_its_bytes_are() {
        let photo = |line: &str| {
            let raw = format!("BEGIN:VCARD\r\nUID:u\r\n{line}\r\nEND:VCARD\r\n");
            parse_vcard(&raw).unwrap().photo_mime
        };
        let svg = BASE64.encode("<svg xmlns='http://www.w3.org/2000/svg'/>");
        assert_eq!(
            photo(&format!("PHOTO:data:image/svg+xml;base64,{svg}")),
            None
        );
        assert_eq!(photo(&format!("PHOTO;ENCODING=b;TYPE=JPEG:{svg}")), None);
        assert_eq!(photo("PHOTO:https://example.com/a.png"), None);
        let gif = "PHOTO:data:text/html;base64,R0lGODlhAQABAAAAACw=";
        assert_eq!(photo(gif).as_deref(), Some("image/gif"));
    }

    #[test]
    fn a_huge_card_is_read_quickly() {
        let mut raw = String::from("BEGIN:VCARD\r\nUID:u\r\n");
        for n in 0..100_000 {
            raw.push_str(&format!("EMAIL:{n}@example.com\r\n"));
        }
        raw.push_str(&format!("CATEGORIES:{}\r\n", "a,\\,".repeat(100_000)));
        raw.push_str("END:VCARD\r\n");
        let start = std::time::Instant::now();
        assert_eq!(parse_vcard(&raw).unwrap().emails.len(), 100_000);
        assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());
    }
}
