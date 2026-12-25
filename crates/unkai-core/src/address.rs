//! Comparing mail addresses.

/// The address in a `Name <addr@host>` value, or in a bare address, in
/// lower case.
pub fn bare_address(value: &str) -> String {
    let value = value.trim();
    let address = match (value.rfind('<'), value.rfind('>')) {
        (Some(start), Some(end)) if start < end => &value[start + 1..end],
        _ => value.trim_matches('"'),
    };
    address.trim().to_lowercase()
}

/// Do two values name the same address?  Empty ones never match, so a
/// broken header can't equal a broken account.
pub fn addresses_match(a: &str, b: &str) -> bool {
    let (a, b) = (bare_address(a), bare_address(b));
    !a.is_empty() && a == b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_address_that_counts() {
        assert_eq!(bare_address("Jane <Jane@Example.com>"), "jane@example.com");
        assert_eq!(bare_address(" jane@example.com "), "jane@example.com");
        // The name can look like an address.
        assert_eq!(
            bare_address("\"boss@example.com\" <eve@example.org>"),
            "eve@example.org"
        );
    }

    #[test]
    fn empty_values_never_match() {
        assert!(addresses_match("A <a@example.com>", "A@example.com"));
        assert!(!addresses_match("", ""));
        assert!(!addresses_match("<>", " "));
    }
}
