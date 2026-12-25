//! Three-way merge, for when a contact or task changed on the server
//! while the user edited it.
//!
//! `base` is what the user started from, `mine` the result of their edit,
//! and `theirs` what the server has now. Only what the user really
//! changed replaces something of theirs.

/// Merge a single value.
pub fn value<T: PartialEq>(base: T, mine: T, theirs: T) -> T {
    if mine == base { theirs } else { mine }
}

/// Merge a list. What the user added is added to theirs, and what they
/// removed is removed from it.
pub fn list<T: PartialEq>(base: Vec<T>, mine: Vec<T>, theirs: Vec<T>) -> Vec<T> {
    if mine == base {
        return theirs;
    }
    // Keeps a new order.
    if theirs == base {
        return mine;
    }
    let mut merged: Vec<T> = theirs
        .into_iter()
        .filter(|item| mine.contains(item) || !base.contains(item))
        .collect();
    for item in mine {
        if !base.contains(&item) && !merged.contains(&item) {
            merged.push(item);
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_my_changes_replace_theirs() {
        assert_eq!(value("a", "a", "b"), "b");
        assert_eq!(value("a", "c", "a"), "c");
        assert_eq!(value("a", "c", "b"), "c");
    }

    #[test]
    fn both_sides_can_change_a_list() {
        let merge = |base: &[u8], mine: &[u8], theirs: &[u8]| {
            list(base.to_vec(), mine.to_vec(), theirs.to_vec())
        };
        assert_eq!(merge(&[1, 2], &[1, 2], &[2]), [2]);
        assert_eq!(merge(&[1, 2], &[2, 1], &[1, 2]), [2, 1]);
        // I replaced 2 with 3, they added 4.
        assert_eq!(merge(&[1, 2], &[1, 3], &[1, 2, 4]), [1, 4, 3]);
        assert_eq!(merge(&[1], &[1, 5], &[1, 5]), [1, 5]);
    }
}
