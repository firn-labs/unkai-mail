//! Access to the properties of an Outlook item, whatever file it is in.

use chrono::{DateTime, Utc};

/// Groups of named properties.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Set {
    Address,
    Appointment,
    Common,
    Meeting,
    Task,
    /// Properties with a text instead of a number, e.g. `Keywords`.
    PublicStrings,
}

/// The categories of an item.
pub const KEYWORDS: Prop = Prop::Text(Set::PublicStrings, "Keywords");
pub const CREATED: Prop = Prop::Tag(0x3007);
pub const MODIFIED: Prop = Prop::Tag(0x3008);
/// Anything but 0 is private in some way.
const SENSITIVITY: Prop = Prop::Tag(0x0036);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Prop {
    /// The same number in every file.
    Tag(u16),
    /// Each file has its own number for these.
    Named(Set, u32),
    Text(Set, &'static str),
}

/// Missing and empty values are both `None`.
pub trait Item {
    fn string(&self, prop: Prop) -> Option<String>;
    fn strings(&self, prop: Prop) -> Vec<String>;
    fn integer(&self, prop: Prop) -> Option<i32>;
    fn float(&self, prop: Prop) -> Option<f64>;
    fn boolean(&self, prop: Prop) -> Option<bool>;
    fn time(&self, prop: Prop) -> Option<DateTime<Utc>>;
    fn binary(&self, prop: Prop) -> Option<&[u8]>;
    fn binaries(&self, prop: Prop) -> Vec<&[u8]>;
}

/// Others who can see the calendar or list shouldn't see the details.
pub fn is_private(item: &dyn Item) -> bool {
    matches!(item.integer(SENSITIVITY), Some(1..=3))
}

/// An ID that stays the same when the file is read again.  Outlook gives
/// every item a search key, and copies of the item keep it.
pub fn stable_uuid(item: &dyn Item) -> Option<String> {
    const SEARCH_KEY: Prop = Prop::Tag(0x300B);
    let key = item.binary(SEARCH_KEY).filter(|key| key.len() == 16)?;
    let hex: String = key.iter().map(|b| format!("{b:02x}")).collect();
    Some(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}

/// Reads little-endian numbers.  Everything is `None` after the end.
pub struct Bytes<'a>(pub &'a [u8]);

impl<'a> Bytes<'a> {
    pub fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        Some(head)
    }

    pub fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }

    pub fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    pub fn i32(&mut self) -> Option<i32> {
        self.u32().map(|n| n as i32)
    }

    /// UTF-16 text of `len` characters.
    pub fn utf16(&mut self, len: usize) -> Option<String> {
        let units: Vec<u16> = self
            .take(len.checked_mul(2)?)?
            .as_chunks()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        Some(String::from_utf16_lossy(&units))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(Debug, Clone)]
    pub enum Value {
        Text(&'static str),
        Number(i32),
        Float(f64),
        Flag(bool),
        Time(&'static str),
        Data(Vec<u8>),
        Datas(Vec<Vec<u8>>),
    }

    /// An item made of a list of properties.
    pub struct FakeItem(HashMap<Prop, Value>);

    impl FakeItem {
        pub fn new(values: &[(Prop, Value)]) -> Self {
            Self(values.iter().cloned().collect())
        }
    }

    impl Item for FakeItem {
        fn string(&self, prop: Prop) -> Option<String> {
            match self.0.get(&prop)? {
                Value::Text(text) => Some(text.to_string()),
                _ => None,
            }
        }
        fn strings(&self, prop: Prop) -> Vec<String> {
            self.string(prop).into_iter().collect()
        }
        fn integer(&self, prop: Prop) -> Option<i32> {
            match self.0.get(&prop)? {
                Value::Number(n) => Some(*n),
                _ => None,
            }
        }
        fn float(&self, prop: Prop) -> Option<f64> {
            match self.0.get(&prop)? {
                Value::Float(n) => Some(*n),
                _ => None,
            }
        }
        fn boolean(&self, prop: Prop) -> Option<bool> {
            match self.0.get(&prop)? {
                Value::Flag(flag) => Some(*flag),
                _ => None,
            }
        }
        fn time(&self, prop: Prop) -> Option<DateTime<Utc>> {
            match self.0.get(&prop)? {
                Value::Time(text) => Some(text.parse().unwrap()),
                _ => None,
            }
        }
        fn binary(&self, prop: Prop) -> Option<&[u8]> {
            match self.0.get(&prop)? {
                Value::Data(data) => Some(data),
                _ => None,
            }
        }
        fn binaries(&self, prop: Prop) -> Vec<&[u8]> {
            match self.0.get(&prop) {
                Some(Value::Datas(datas)) => datas.iter().map(Vec::as_slice).collect(),
                _ => Vec::new(),
            }
        }
    }
}
