//! Outlook's sticky notes.

use super::contact::clean_text;
use super::item::{CREATED, Item, KEYWORDS, MODIFIED, Prop};
use super::subject;
use crate::ArchivedNote;

/// Outlook sets it to the first line of the note.
const SUBJECT: Prop = Prop::Tag(0x0037);

pub fn read_note(item: &dyn Item, body: Option<String>) -> ArchivedNote {
    let title = clean_text(item.string(SUBJECT).map(subject)).unwrap_or_default();
    ArchivedNote {
        content: clean_text(body).unwrap_or_else(|| title.clone()),
        title,
        category: item.strings(KEYWORDS).into_iter().next(),
        modified: item.time(MODIFIED).or_else(|| item.time(CREATED)),
    }
}

#[cfg(test)]
mod tests {
    use super::super::item::tests::{FakeItem, Value};
    use super::*;

    #[test]
    fn keeps_text_and_date() {
        let item = FakeItem::new(&[
            (SUBJECT, Value::Text("Shopping")),
            (KEYWORDS, Value::Text("Home")),
            (CREATED, Value::Time("2019-01-01T10:00:00Z")),
            (MODIFIED, Value::Time("2020-01-01T10:00:00Z")),
        ]);
        let note = read_note(&item, Some("Shopping\r\nMilk\r\n\0".into()));
        assert_eq!(note.title, "Shopping");
        assert_eq!(note.content, "Shopping\nMilk");
        assert_eq!(note.category.as_deref(), Some("Home"));
        assert_eq!(note.modified.unwrap().timestamp(), 1_577_872_800);
        assert_eq!(read_note(&item, None).content, "Shopping");
    }
}
