//! Account IDs of local mail archives (#658).
//!
//! An archive is addressed like an account, so every mail command can
//! take its ID.  The prefix tells the two apart without a lookup, and
//! the part after it names the archive's database file.

const PREFIX: &str = "archive-";

/// The account ID for the archive stored under `uuid`.
pub fn from_uuid(uuid: &str) -> String {
    format!("{PREFIX}{uuid}")
}

/// Does this account ID belong to an archive?
pub fn is_archive(account_id: &str) -> bool {
    uuid_of(account_id).is_some()
}

/// The archive's UUID.  Only a well-formed one is returned, because
/// callers build a file path from it.
pub fn uuid_of(account_id: &str) -> Option<&str> {
    account_id.strip_prefix(PREFIX).filter(|uuid| is_uuid(uuid))
}

/// Lowercase and hyphenated, the form the `uuid` crate prints.
pub fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => matches!(b, b'0'..=b'9' | b'a'..=b'f'),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const UUID: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";

    #[test]
    fn round_trips_a_uuid() {
        assert_eq!(uuid_of(&from_uuid(UUID)), Some(UUID));
        assert!(is_archive(&from_uuid(UUID)));
    }

    #[test]
    fn rejects_accounts_and_paths() {
        for id in [
            UUID,
            "archive-",
            "archive-../../cache",
            "archive-0f8fad5b-d9cb-469f-a165-70867728950",
            "archive-0F8FAD5B-D9CB-469F-A165-70867728950E",
            "archive-0f8fad5b/d9cb-469f-a165-70867728950e",
        ] {
            assert!(!is_archive(id), "{id}");
        }
    }
}
