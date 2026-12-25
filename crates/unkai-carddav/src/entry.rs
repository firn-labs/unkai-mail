//! Properties a card can have several times: addresses, numbers, links.
//!
//! Reading, writing and editing a card all go through [`Entry`], so they
//! agree on what belongs to an entry.

use std::collections::HashSet;

use unkai_core::content_line::{Property, escape, split_value};

use crate::vcard::{VcardAddress, VcardEmail, VcardImpp, VcardPhone, split_text, text};

pub(crate) trait Entry: Sized {
    /// The values of `TYPE` that make its kind.
    const KINDS: &'static [&'static str] = &[];

    /// `None` if there is nothing in it.
    fn read(property: &Property) -> Option<Self>;

    /// Two entries with the same key are the same one.
    fn key(&self) -> String;

    /// One of [`Self::KINDS`] or `"other"`; empty if entries of this type
    /// have no kind.
    fn kind(&self) -> &str {
        ""
    }

    /// Its value for a property that had the value `old`.
    fn value(&self, old: &str) -> String {
        let _ = old;
        escape(&self.key())
    }

    /// A new property.
    fn line(&self, name: &str) -> Property {
        let kind = self.kind();
        Property {
            name: name.to_string(),
            params: Vec::from_iter(
                (!kind.is_empty()).then(|| ("TYPE".to_string(), vec![kind.to_string()])),
            ),
            value: self.value(""),
            ..Default::default()
        }
    }

    /// Give an existing property the kind of this entry.  Whatever else is
    /// in `TYPE`, such as `pref`, stays.
    fn set_kind(&self, property: &mut Property) {
        let is_kind = |t: &str| Self::KINDS.iter().any(|kind| t.eq_ignore_ascii_case(kind));
        let mut types: Vec<_> = types_of(property)
            .filter(|t| !t.is_empty() && !is_kind(t))
            .map(str::to_string)
            .collect();
        if is_kind(self.kind()) {
            types.insert(0, self.kind().to_string());
        }
        property.params.retain(|(name, _)| name != "TYPE");
        if !types.is_empty() {
            property.params.push(("TYPE".to_string(), types));
        }
    }
}

/// Drop entries that are there again.
pub(crate) fn unique<T: Entry>(list: &mut Vec<T>) {
    let mut seen = HashSet::new();
    list.retain(|entry| seen.insert(entry.key()));
}

/// The types of a property.  A list can also be a single quoted value,
/// as in `TYPE="home,pref"`.
fn types_of(property: &Property) -> impl Iterator<Item = &str> {
    property
        .param_values("TYPE")
        .flat_map(|types| types.split(','))
        .map(str::trim)
}

/// The first type that is a kind.
fn kind_of<T: Entry>(property: &Property) -> Option<String> {
    types_of(property)
        .map(str::to_ascii_lowercase)
        .find(|t| T::KINDS.contains(&t.as_str()))
}

fn kind_or_other<T: Entry>(property: &Property) -> String {
    kind_of::<T>(property).unwrap_or_else(|| "other".to_string())
}

fn some_text(property: &Property) -> Option<String> {
    Some(text(&property.value)).filter(|value| !value.is_empty())
}

/// Links, languages, keys and members.
impl Entry for String {
    fn read(property: &Property) -> Option<Self> {
        some_text(property)
    }

    fn key(&self) -> String {
        self.clone()
    }
}

/// `INTERNET`, which vCard 3 puts on every address, tells nothing and
/// counts as `other`.
impl Entry for VcardEmail {
    const KINDS: &'static [&'static str] = &["home", "work"];

    fn read(property: &Property) -> Option<Self> {
        Some(Self {
            kind: kind_or_other::<Self>(property),
            value: some_text(property)?,
        })
    }

    fn key(&self) -> String {
        self.value.clone()
    }

    fn kind(&self) -> &str {
        &self.kind
    }
}

impl Entry for VcardPhone {
    const KINDS: &'static [&'static str] = &["home", "work", "cell", "fax"];

    fn read(property: &Property) -> Option<Self> {
        Some(Self {
            kind: kind_or_other::<Self>(property),
            value: some_text(property)?,
        })
    }

    fn key(&self) -> String {
        self.value.clone()
    }

    fn kind(&self) -> &str {
        &self.kind
    }
}

impl Entry for VcardImpp {
    const KINDS: &'static [&'static str] =
        &["matrix", "xmpp", "telegram", "signal", "skype", "whatsapp"];

    fn read(property: &Property) -> Option<Self> {
        let value = some_text(property)?;
        let kind = kind_of::<Self>(property).unwrap_or_else(|| messenger_of(&value).to_string());
        Some(Self { kind, value })
    }

    fn key(&self) -> String {
        self.value.clone()
    }

    fn kind(&self) -> &str {
        &self.kind
    }
}

/// For cards that don't name the messenger.
fn messenger_of(uri: &str) -> &'static str {
    let uri = uri.to_ascii_lowercase();
    if uri.starts_with("matrix:") {
        "matrix"
    } else if uri.starts_with("xmpp:") {
        "xmpp"
    } else if uri.starts_with("tg://") || uri.contains("t.me/") {
        "telegram"
    } else if uri.contains("signal.me") {
        "signal"
    } else if uri.starts_with("skype:") {
        "skype"
    } else if uri.contains("wa.me/") || uri.contains("whatsapp.com") {
        "whatsapp"
    } else {
        "other"
    }
}

/// PO box;Extended;Street;Locality;Region;Postal code;Country.  We don't
/// show the first two, but keep them.
impl Entry for VcardAddress {
    const KINDS: &'static [&'static str] = &["home", "work"];

    fn read(property: &Property) -> Option<Self> {
        let mut parts = split_text(&property.value, &[';']).into_iter().skip(2);
        let mut next = || parts.next().unwrap_or_default();
        let address = Self {
            kind: kind_or_other::<Self>(property),
            street: next(),
            locality: next(),
            region: next(),
            postal_code: next(),
            country: next(),
        };
        let is_empty = address.parts().iter().all(|part| part.is_empty());
        (!is_empty).then_some(address)
    }

    /// With the kind: home and work can be the same place.
    fn key(&self) -> String {
        format!("{};{}", self.kind, self.value(""))
    }

    fn kind(&self) -> &str {
        &self.kind
    }

    fn value(&self, old: &str) -> String {
        let old = split_value(old, &[';']);
        let mut parts: Vec<_> = (0..2)
            .map(|at| old.get(at).unwrap_or(&"").to_string())
            .collect();
        parts.extend(self.parts().map(|part| escape(part)));
        parts.join(";")
    }
}

impl VcardAddress {
    fn parts(&self) -> [&String; 5] {
        [
            &self.street,
            &self.locality,
            &self.region,
            &self.postal_code,
            &self.country,
        ]
    }
}
