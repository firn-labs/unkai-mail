//! Changing a card inside the text the server has.
//!
//! We know only a part of what other programs store in a card: labels,
//! departments, phonetic names, preferred numbers, unknown properties.
//! So an edit touches the lines of what the user changed, and nothing else.

use std::collections::{HashMap, HashSet};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use chrono::Utc;

use unkai_core::content_line::{self, Property, escape, split_value};
use unkai_core::image;

use crate::entry::Entry;
use crate::vcard::{
    ParsedVcard, build_vcard, categories_value, name_value, parse_vcard, photo_uri,
};

/// Turn the card in `raw` into `after`.
///
/// A text that is no card is replaced.
pub fn edit_vcard(raw: &str, after: &ParsedVcard) -> String {
    let Ok(before) = parse_vcard(raw) else {
        return build_vcard(after);
    };
    let mut card = Card::parse(raw);
    card.apply(&before, after);
    card.remove_labels();
    if !card.changed {
        return raw.to_string();
    }
    let now = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    if card.lines.iter().any(|line| line.is(&["REV"])) {
        card.replace(&["REV"], |_| now.clone());
    }
    content_line::join(card.lines.iter().filter(|l| !l.removed).map(|l| &l.text))
}

struct Line {
    /// Unfolded.
    text: String,
    /// `None` if it makes no sense, or belongs to another card.
    property: Option<Property>,
    removed: bool,
}

impl Line {
    fn is(&self, names: &[&str]) -> bool {
        !self.removed
            && self
                .property
                .as_ref()
                .is_some_and(|p| names.contains(&p.name.as_str()))
    }

    /// In lower case.
    fn group(&self) -> Option<String> {
        Some(self.property.as_ref()?.group.as_ref()?.to_ascii_lowercase())
    }

    fn set(&mut self, property: Property) {
        self.text = property.to_string();
        self.property = Some(property);
    }
}

struct Card {
    lines: Vec<Line>,
    changed: bool,
    /// Groups that may lose their label, in lower case, with the number of
    /// lines in them that don't need it.
    unlabelled: HashMap<String, usize>,
}

impl Card {
    /// The text contains a complete card.
    fn parse(raw: &str) -> Self {
        let mut lines: Vec<_> = content_line::lines(raw)
            .filter(|line| !line.trim().is_empty())
            .map(|line| Line {
                property: Property::parse(&line),
                text: line.into_owned(),
                removed: false,
            })
            .collect();
        let marks = |line: &Line, name: &str| {
            line.property
                .as_ref()
                .is_some_and(|p| p.name == name && p.value.trim().eq_ignore_ascii_case("VCARD"))
        };
        // The first END that has a BEGIN, see `cards` in vcard.rs.
        let mut begin = None;
        let mut card = 0..0;
        for (at, line) in lines.iter().enumerate() {
            if marks(line, "BEGIN") {
                begin = Some(at);
            } else if marks(line, "END")
                && let Some(begin) = begin
            {
                card = begin + 1..at;
                break;
            }
        }
        for (at, line) in lines.iter_mut().enumerate() {
            if !card.contains(&at) {
                line.property = None;
            }
        }
        Self {
            lines,
            changed: false,
            unlabelled: HashMap::new(),
        }
    }

    fn apply(&mut self, before: &ParsedVcard, after: &ParsedVcard) {
        if before.display_name != after.display_name {
            self.set("FN", &["FN"], Some(escape(&after.display_name)));
        }
        // Without a name of its own in parts, N repeats FN.
        let repeats = |card: &ParsedVcard| {
            card.structured_name.family == card.display_name
                && name_value(card) == format!("{};;;;", escape(&card.display_name))
        };
        if before.structured_name != after.structured_name {
            self.set("N", &["N"], Some(name_value(after)));
        } else if before.display_name != after.display_name && repeats(before) {
            let value = format!("{};;;;", escape(&after.display_name));
            self.set("N", &["N"], Some(value));
        }

        for (name, before, after) in [
            ("TITLE", &before.title, &after.title),
            ("ROLE", &before.role, &after.role),
            ("BDAY", &before.birthday, &after.birthday),
            ("NOTE", &before.note, &after.note),
            ("GENDER", &before.gender, &after.gender),
            ("GEO", &before.geo, &after.geo),
            ("TZ", &before.timezone, &after.timezone),
        ] {
            if before != after {
                self.set(name, &[name], value_of(after));
            }
        }
        if before.anniversary != after.anniversary {
            self.set_anniversary(value_of(&after.anniversary));
        }
        if before.organization != after.organization {
            // Behind it are the departments.
            self.set_part("ORG", ';', value_of(&after.organization));
        }
        if before.nickname != after.nickname {
            self.set_part("NICKNAME", ',', value_of(&after.nickname));
        }
        if before.categories != after.categories {
            let value = (!after.categories.is_empty()).then(|| categories_value(after));
            // They can be spread over several lines.
            self.set("CATEGORIES", &["CATEGORIES"], value);
            self.keep_last("CATEGORIES");
        }
        if before.photo_data != after.photo_data {
            self.set_photo(after.photo_data.as_deref());
        }

        self.set_entries("EMAIL", &after.emails);
        self.set_entries("TEL", &after.phones);
        self.set_entries("ADR", &after.addresses);
        self.set_entries("IMPP", &after.impp);
        self.set_entries("URL", &after.urls);
        self.set_entries("LANG", &after.languages);
        self.set_entries("KEY", &after.keys);
        self.set_group(before, after);
    }

    /// Kind and members, in the spellings the card uses.
    fn set_group(&mut self, before: &ParsedVcard, after: &ParsedVcard) {
        const SPELLINGS: [&str; 2] = ["", "X-ADDRESSBOOKSERVER-"];
        let used = SPELLINGS.map(|prefix| {
            let names = [format!("{prefix}KIND"), format!("{prefix}MEMBER")];
            let names = names.each_ref().map(String::as_str);
            self.lines.iter().any(|line| line.is(&names))
        });
        for (prefix, used_here) in SPELLINGS.into_iter().zip(used) {
            if !used_here && used.contains(&true) {
                continue;
            }
            if before.kind != after.kind {
                let name = format!("{prefix}KIND");
                self.set(&name, &[&name], value_of(&Some(after.kind.clone())));
            }
            if before.members != after.members {
                self.set_entries(&format!("{prefix}MEMBER"), &after.members);
            }
        }
    }

    /// Set the property we show, or remove all of this name.  Parameters
    /// described the old value, so they go.
    fn set(&mut self, name: &str, names: &[&str], value: Option<String>) {
        let Some(value) = value else {
            return self.remove(names);
        };
        self.set_property(
            names,
            Property {
                name: name.to_string(),
                value,
                ..Default::default()
            },
        );
    }

    /// Put `new` in the place of the last property with a value, which is
    /// the one that counts.
    fn set_property(&mut self, names: &[&str], mut new: Property) {
        self.changed = true;
        let shown = self.lines.iter_mut().rfind(|line| {
            line.is(names)
                && line
                    .property
                    .as_ref()
                    .is_some_and(|p| !p.value.trim_matches([' ', ';', ',']).is_empty())
        });
        match shown {
            Some(line) => {
                let old = line.property.as_ref().expect("it has a name");
                new.name = old.name.clone();
                new.group = old.group.clone();
                line.set(new);
            }
            None => {
                self.remove(names);
                self.insert(None, vec![new]);
            }
        }
    }

    /// Change the values of all properties with these names.
    fn replace(&mut self, names: &[&str], value: impl Fn(&str) -> String) {
        for line in self.lines.iter_mut().filter(|line| line.is(names)) {
            if let Some(mut property) = line.property.clone() {
                property.value = value(&property.value);
                property.params.retain(|(name, _)| name != "VALUE");
                line.set(property);
                self.changed = true;
            }
        }
    }

    /// Set the first part that isn't empty, and keep the others.
    fn set_part(&mut self, name: &str, separator: char, value: Option<String>) {
        let Some(value) = value else {
            return self.remove(&[name]);
        };
        let shown = self
            .lines
            .iter()
            .rfind(|line| line.is(&[name]))
            .and_then(|line| line.property.as_ref());
        let old = shown.map_or("", |property| &property.value);
        let mut parts = split_value(old, &[separator]);
        // The first part of ORG is the organization even if it is empty.
        let at = match separator {
            ',' => parts.iter().position(|p| !p.trim().is_empty()),
            _ => None,
        };
        parts[at.unwrap_or(0)] = &value;
        let value = parts.join(&separator.to_string());
        self.set(name, &[name], Some(value));
    }

    fn set_anniversary(&mut self, value: Option<String>) {
        // Another form of the same date, which has a label for its name.
        let labelled: HashSet<String> = self
            .lines
            .iter()
            .filter(|line| line.is(&["X-ABLABEL"]))
            .filter(|line| line.text.to_ascii_lowercase().contains("anniversary"))
            .filter_map(Line::group)
            .collect();
        for at in 0..self.lines.len() {
            let line = &mut self.lines[at];
            let in_group = line.group().is_some_and(|group| labelled.contains(&group));
            if !in_group || !line.is(&["X-ABDATE"]) {
                continue;
            }
            match &value {
                Some(value) => {
                    let mut property = line.property.clone().unwrap_or_default();
                    property.value = value.clone();
                    property.params.clear();
                    line.set(property);
                }
                None => self.remove_at(at),
            }
        }
        self.set("ANNIVERSARY", &["ANNIVERSARY", "X-ANNIVERSARY"], value);
    }

    fn set_photo(&mut self, bytes: Option<&[u8]>) {
        let Some(bytes) = bytes else {
            return self.remove(&["PHOTO"]);
        };
        let is_4 = self.lines.iter().any(|line| {
            line.is(&["VERSION"])
                && line
                    .property
                    .as_ref()
                    .is_some_and(|p| p.value.trim().starts_with('4'))
        });
        let mut photo = Property {
            name: "PHOTO".into(),
            ..Default::default()
        };
        if is_4 {
            photo.value = photo_uri(bytes);
        } else {
            photo.value = BASE64.encode(bytes);
            photo.params.push(("ENCODING".into(), vec!["b".into()]));
            if let Some((_, format)) = image::media_type(bytes).and_then(|t| t.split_once('/')) {
                let format = format.to_ascii_uppercase();
                photo.params.push(("TYPE".into(), vec![format]));
            }
        }
        self.set_property(&["PHOTO"], photo);
        self.keep_last("PHOTO");
    }

    /// Make the entries of one name the ones in `after`.
    fn set_entries<T: Entry>(&mut self, name: &str, after: &[T]) {
        let names = [name];
        let mut wanted: HashMap<String, &T> = HashMap::new();
        for entry in after {
            wanted.entry(entry.key()).or_insert(entry);
        }
        // Lines of entries that are gone, with their place in the list.
        let mut gone: Vec<(usize, usize)> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for at in 0..self.lines.len() {
            if !self.lines[at].is(&names) {
                continue;
            }
            let Some(entry) = self.lines[at].property.as_ref().and_then(T::read) else {
                continue;
            };
            let key = entry.key();
            let is_new = !seen.contains(&key);
            match wanted.get(&key) {
                Some(new) if is_new && new.kind() != entry.kind() && !new.kind().is_empty() => {
                    self.change_entry(at, *new);
                }
                Some(_) => {}
                None if is_new => gone.push((at, seen.len())),
                None => self.remove_at(at),
            }
            seen.insert(key);
        }
        // An entry in the place of one that is gone is that one, corrected.
        for (at, place) in gone {
            match after.get(place) {
                Some(new) if seen.insert(new.key()) => self.change_entry(at, new),
                _ => self.remove_at(at),
            }
        }
        let new: Vec<_> = after
            .iter()
            .filter(|entry| !entry.key().is_empty() && seen.insert(entry.key()))
            .map(|entry| entry.line(name))
            .collect();
        let last = self.lines.iter().rposition(|line| line.is(&names));
        self.insert(last, new);
    }

    fn change_entry<T: Entry>(&mut self, at: usize, entry: &T) {
        self.changed = true;
        let Some(mut property) = self.lines[at].property.clone() else {
            return;
        };
        let old_kind = T::read(&property).map(|old| old.kind().to_string());
        property.value = entry.value(&property.value);
        if old_kind.as_deref() != Some(entry.kind()) {
            entry.set_kind(&mut property);
            // A label of its own would hide the new kind.
            if let Some(group) = self.lines[at].group() {
                *self.unlabelled.entry(group).or_default() += 1;
            }
        }
        self.lines[at].set(property);
    }

    fn insert(&mut self, after: Option<usize>, new: Vec<Property>) {
        if new.is_empty() {
            return;
        }
        self.changed = true;
        let last = || self.lines.iter().rposition(|line| line.property.is_some());
        let at = after.or_else(last).map_or(self.lines.len(), |at| at + 1);
        let new = new.into_iter().map(|property| Line {
            text: property.to_string(),
            property: Some(property),
            removed: false,
        });
        self.lines.splice(at..at, new);
    }

    fn remove(&mut self, names: &[&str]) {
        for at in 0..self.lines.len() {
            if self.lines[at].is(names) {
                self.remove_at(at);
            }
        }
    }

    fn keep_last(&mut self, name: &str) {
        let Some(last) = self.lines.iter().rposition(|line| line.is(&[name])) else {
            return;
        };
        for at in 0..last {
            if self.lines[at].is(&[name]) {
                self.remove_at(at);
            }
        }
    }

    fn remove_at(&mut self, at: usize) {
        self.changed = true;
        self.lines[at].removed = true;
        if let Some(group) = self.lines[at].group() {
            self.unlabelled.entry(group).or_default();
        }
    }

    /// Remove the labels nothing needs any more.
    fn remove_labels(&mut self) {
        const LABELS: [&str; 2] = ["X-ABLABEL", "X-ABADR"];
        if self.unlabelled.is_empty() {
            return;
        }
        let mut in_use: HashMap<String, usize> = HashMap::new();
        for line in self.lines.iter().filter(|l| !l.removed && !l.is(&LABELS)) {
            if let Some(group) = line.group() {
                *in_use.entry(group).or_default() += 1;
            }
        }
        for line in self.lines.iter_mut().filter(|line| line.is(&LABELS)) {
            let Some(group) = line.group() else { continue };
            if let Some(without) = self.unlabelled.get(&group) {
                line.removed = in_use.get(&group).unwrap_or(&0) <= without;
            }
        }
    }
}

/// The escaped value of a field, `None` if it is empty.
fn value_of(field: &Option<String>) -> Option<String> {
    let value = field.as_deref().filter(|v| !v.trim().is_empty())?;
    Some(escape(value))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vcard::{VcardAddress, VcardEmail, VcardImpp, VcardPhone, VcardStructuredName};

    const FULL: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nPRODID:x\r\nUID:u1\r\n\
        REV:20200101T000000Z\r\nFN:Ada Lovelace\r\nN:Lovelace;Ada;;;\r\n\
        X-PHONETIC-LAST-NAME:Lavless\r\nORG:Engines;Research;Numbers\r\n\
        NICKNAME:Countess,A\r\nTITLE;LANGUAGE=en:Analyst\r\n\
        item1.TEL;type=HOME;type=pref:+44 1\r\nitem1.X-ABLabel:Summer house\r\n\
        TEL;TYPE=CELL,VOICE:+44 2\r\n\
        item2.EMAIL;TYPE=INTERNET:ada@example.com\r\nitem2.X-ABLabel:Club\r\n\
        ADR;TYPE=WORK:Box 7;2nd floor;Side St 1;London;;N1;UK\r\n\
        BDAY;VALUE=date;X-OMIT-YEAR=1604:1604-12-10\r\n\
        item3.X-ABDATE:2011-06-04\r\nitem3.X-ABLABEL:_$!<Anniversary>!$_\r\n\
        X-ANNIVERSARY:2011-06-04\r\nCATEGORIES:Friends\r\nCATEGORIES:Work\r\n\
        PHOTO;VALUE=uri:https://example.com/ada.jpg\r\nRELATED:urn:uuid:42\r\nEND:VCARD\r\n";

    /// Edit the card and check that reading it gives what the user wanted.
    fn edit(raw: &str, change: impl FnOnce(&mut ParsedVcard)) -> String {
        let mut after = parse_vcard(raw).unwrap();
        change(&mut after);
        let edited = edit_vcard(raw, &after);
        assert_eq!(parse_vcard(&edited).unwrap(), after, "{edited}");
        edited
    }

    /// The lines that are different, without REV.
    fn changes(old: &str, new: &str) -> (Vec<String>, Vec<String>) {
        let lines = |text: &str| -> Vec<String> {
            content_line::lines(text)
                .filter(|l| !l.is_empty() && !l.starts_with("REV"))
                .map(|l| l.into_owned())
                .collect()
        };
        let (old, new) = (lines(old), lines(new));
        let only = |a: &[String], b: &[String]| -> Vec<String> {
            a.iter().filter(|l| !b.contains(l)).cloned().collect()
        };
        (only(&old, &new), only(&new, &old))
    }

    #[test]
    fn nothing_changed_means_the_same_text() {
        assert_eq!(edit(FULL, |_| {}), FULL);
    }

    #[test]
    fn only_the_changed_line_is_different() {
        let edited = edit(FULL, |card| card.note = Some("a, b\nc".into()));
        assert_eq!(
            changes(FULL, &edited),
            (vec![], vec!["NOTE:a\\, b\\nc".into()])
        );
        assert!(!edited.contains("REV:2020"));

        let edited = edit(FULL, |card| card.organization = Some("Mills".into()));
        assert_eq!(changes(FULL, &edited).1, ["ORG:Mills;Research;Numbers"]);

        let edited = edit(FULL, |card| card.nickname = Some("Al".into()));
        assert_eq!(changes(FULL, &edited).1, ["NICKNAME:Al,A"]);

        let edited = edit(FULL, |card| card.birthday = Some("1815-12-10".into()));
        assert_eq!(changes(FULL, &edited).1, ["BDAY:1815-12-10"]);
    }

    #[test]
    fn a_corrected_entry_keeps_its_label() {
        let edited = edit(FULL, |card| card.phones[0].value = "+44 11".into());
        assert_eq!(
            changes(FULL, &edited).1,
            ["item1.TEL;TYPE=HOME;TYPE=pref:+44 11"]
        );
        let edited = edit(FULL, |card| card.addresses[0].street = "New St 2".into());
        assert_eq!(
            changes(FULL, &edited).1,
            ["ADR;TYPE=WORK:Box 7;2nd floor;New St 2;London;;N1;UK"]
        );
    }

    #[test]
    fn a_new_kind_replaces_the_label() {
        let edited = edit(FULL, |card| card.phones[0].kind = "work".into());
        let (old, new) = changes(FULL, &edited);
        assert_eq!(old.len(), 2);
        assert_eq!(new, ["item1.TEL;TYPE=work,pref:+44 1"]);
        let edited = edit(FULL, |card| card.phones[1].kind = "other".into());
        assert_eq!(changes(FULL, &edited).1, ["TEL;TYPE=VOICE:+44 2"]);
    }

    #[test]
    fn removed_entries_take_their_label_with_them() {
        let edited = edit(FULL, |card| {
            card.phones.remove(0);
            card.emails.clear();
        });
        let (old, new) = changes(FULL, &edited);
        assert_eq!(old.len(), 4, "{old:?}");
        assert!(new.is_empty());
    }

    #[test]
    fn new_entries_follow_the_others() {
        let edited = edit(FULL, |card| {
            card.phones.push(VcardPhone {
                kind: "fax".into(),
                value: "+44 3".into(),
            });
            card.impp.push(VcardImpp {
                kind: "matrix".into(),
                value: "matrix:u/ada".into(),
            });
            // The same place can be home and work.
            let mut home = card.addresses[0].clone();
            home.kind = "home".into();
            card.addresses.push(home);
        });
        assert!(edited.contains("+44 2\r\nTEL;TYPE=fax:+44 3\r\n"));
    }

    #[test]
    fn the_name_and_its_parts_stay_together() {
        let raw = "BEGIN:VCARD\r\nVERSION:4.0\r\nUID:u\r\nFN:Ada\r\nN:Ada;;;;\r\nEND:VCARD\r\n";
        let mut after = parse_vcard(raw).unwrap();
        after.display_name = "Ada L".into();
        let edited = edit_vcard(raw, &after);
        assert!(edited.contains("FN:Ada L\r\nN:Ada L;;;;\r\n"));

        edit(FULL, |card| {
            card.structured_name = VcardStructuredName {
                family: "King; a".into(),
                given: "Ada".into(),
                ..Default::default()
            };
        });
    }

    #[test]
    fn both_forms_of_the_anniversary_change() {
        let edited = edit(FULL, |card| card.anniversary = Some("2012-01-01".into()));
        assert_eq!(edited.matches("2012-01-01").count(), 2);
        let edited = edit(FULL, |card| card.anniversary = None);
        assert!(!edited.to_lowercase().contains("anniversary") && !edited.contains("2011"));
    }

    #[test]
    fn categories_end_up_on_one_line() {
        let edited = edit(FULL, |card| {
            card.categories = vec!["Work".into(), "a,b".into()];
        });
        assert_eq!(edited.matches("CATEGORIES").count(), 1);
        let edited = edit(FULL, |card| card.categories.clear());
        assert!(!edited.contains("CATEGORIES"));
    }

    #[test]
    fn a_photo_is_written_for_the_version_of_the_card() {
        let gif = b"GIF89a data".to_vec();
        let set = |card: &mut ParsedVcard| {
            card.photo_mime = Some("image/gif".into());
            card.photo_data = Some(gif.clone());
        };
        let edited = edit(FULL, set);
        assert!(edited.contains("PHOTO;ENCODING=b;TYPE=GIF:"));
        // The link to the old one.
        assert!(!edited.contains("ada.jpg"));
        let edited = edit(&FULL.replace("VERSION:3.0", "VERSION:4.0"), set);
        assert!(edited.contains("PHOTO:data:image/gif;base64,"));
        let edited = edit(&edited, |card| {
            card.photo_mime = None;
            card.photo_data = None;
        });
        assert!(!edited.contains("PHOTO"));
    }

    #[test]
    fn groups_keep_their_spelling() {
        let group = |kind: &str, member: &str| {
            format!(
                "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:g\r\nFN:G\r\n{kind}:group\r\n\
                 {member}:urn:uuid:1\r\n{member}:urn:uuid:2\r\nEND:VCARD\r\n"
            )
        };
        let old = group("X-ADDRESSBOOKSERVER-KIND", "X-ADDRESSBOOKSERVER-MEMBER");
        let edited = edit(&old, |card| {
            card.members = vec!["urn:uuid:2".into(), "urn:uuid:3".into()];
        });
        assert!(!edited.contains("\nMEMBER") && !edited.contains("uuid:1"));

        let both = build_vcard(&ParsedVcard {
            uid: "g".into(),
            display_name: "G".into(),
            kind: "group".into(),
            members: vec!["urn:uuid:1".into(), "urn:uuid:2".into()],
            ..Default::default()
        });
        let edited = edit(&both, |card| card.members.truncate(1));
        assert!(!edited.contains("uuid:2"));
        let edited = edit(&both, |card| card.members.push("urn:uuid:3".into()));
        assert_eq!(edited.matches("uuid:3").count(), 2);
    }

    #[test]
    fn a_stranger_cannot_add_a_property() {
        edit(FULL, |card| {
            card.title = Some("x\r\nEMAIL:evil@example.com".replace('\r', ""));
            card.emails.push(VcardEmail {
                kind: "home".into(),
                value: "a\nTEL:1".into(),
            });
            card.addresses.push(VcardAddress {
                kind: "home".into(),
                street: "a;b\nTEL:2".into(),
                ..Default::default()
            });
        });
    }

    #[test]
    fn a_huge_card_is_edited_quickly() {
        let mut raw = String::from("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u\r\nFN:A\r\n");
        for n in 0..50_000 {
            raw.push_str(&format!(
                "i{n}.EMAIL:{n}@example.com\r\ni{n}.X-ABLABEL:x\r\n"
            ));
        }
        raw.push_str("END:VCARD\r\n");
        let start = std::time::Instant::now();
        edit(&raw, |card| card.emails.clear());
        edit(&raw, |card| {
            for email in &mut card.emails {
                email.value.push('x');
            }
        });
        let after = ParsedVcard {
            emails: parse_vcard(&raw).unwrap().emails,
            ..parse_vcard(FULL).unwrap()
        };
        edit_vcard(FULL, &after);
        assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
    }
}
