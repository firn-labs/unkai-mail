//! File contents in JSON.
//!
//! The webview sends them as base64, a third of the size of a list of
//! numbers and much faster to read.  Lists still work: mail that waits in
//! the outbox is stored that way.

use std::fmt;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::de::{Deserialize, Deserializer, Error, SeqAccess, Visitor};

/// Bytes as the argument of a command.
pub struct Bytes(pub Vec<u8>);

impl<'de> Deserialize<'de> for Bytes {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserialize(deserializer).map(Self)
    }
}

/// For `#[serde(deserialize_with = "...")]` on a `Vec<u8>`.
pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
    struct Either;

    impl<'de> Visitor<'de> for Either {
        type Value = Vec<u8>;

        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("base64 or a list of bytes")
        }

        fn visit_str<E: Error>(self, text: &str) -> Result<Vec<u8>, E> {
            STANDARD.decode(text).map_err(E::custom)
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<Vec<u8>, A::Error> {
            let mut bytes = Vec::new();
            while let Some(byte) = list.next_element()? {
                bytes.push(byte);
            }
            Ok(bytes)
        }
    }

    deserializer.deserialize_any(Either)
}

#[cfg(test)]
mod tests {
    use super::Bytes;

    #[test]
    fn reads_both_forms() {
        let read = |json: &str| serde_json::from_str::<Bytes>(json).map(|b| b.0);
        assert_eq!(read(r#""AP8Q""#).unwrap(), [0, 255, 16]);
        assert_eq!(read("[0, 255, 16]").unwrap(), [0, 255, 16]);
        assert!(read(r#""not base64""#).is_err());
        assert!(read("[256]").is_err());
    }
}
