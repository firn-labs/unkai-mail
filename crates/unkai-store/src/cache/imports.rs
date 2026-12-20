//! What an import of a mail file (#658) keeps in the archive it works
//! on, so it can go on after Unkai was closed.

use rusqlite::{OptionalExtension, params};

use crate::cache::{Cache, CacheError};

/// What a waiting item is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportItemKind {
    /// A vCard.
    Contact,
    /// A vCard for a group of contacts.
    ContactGroup,
    /// An iCalendar object with an event.
    Event,
    /// An iCalendar object with a task.
    Task,
    /// JSON, in the form the import chose.
    Note,
}

impl ImportItemKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Contact => "contact",
            Self::ContactGroup => "contact-group",
            Self::Event => "event",
            Self::Task => "task",
            Self::Note => "note",
        }
    }
}

/// An item that was read from the file, but isn't in its address book,
/// calendar, task list or notes yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportItem {
    pub id: i64,
    pub data: String,
}

impl Cache {
    /// How far the import into or out of this archive got.  `None` if
    /// there is none.
    pub fn import_state(&self) -> Result<Option<String>, CacheError> {
        Ok(self
            .conn()?
            .query_row("SELECT state FROM import_state", [], |r| r.get(0))
            .optional()?)
    }

    /// `None` ends the import.  Items that still wait are dropped.
    pub fn set_import_state(&self, state: Option<&str>) -> Result<(), CacheError> {
        let conn = self.conn()?;
        match state {
            Some(state) => {
                conn.execute(
                    "INSERT OR REPLACE INTO import_state (id, state) VALUES (1, ?1)",
                    [state],
                )?;
            }
            None => {
                conn.execute_batch("DELETE FROM import_items; DELETE FROM import_state;")?;
            }
        }
        Ok(())
    }

    /// Add items in this order, all or none.
    pub fn add_import_items(&self, items: &[(ImportItemKind, String)]) -> Result<(), CacheError> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        {
            let mut insert =
                tx.prepare_cached("INSERT INTO import_items (kind, data) VALUES (?1, ?2)")?;
            for (kind, data) in items {
                insert.execute(params![kind.as_str(), data])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn count_import_items(&self, kind: ImportItemKind) -> Result<u32, CacheError> {
        Ok(self.conn()?.query_row(
            "SELECT COUNT(*) FROM import_items WHERE kind = ?1",
            [kind.as_str()],
            |r| r.get(0),
        )?)
    }

    /// The first item of this kind with an ID above `after`.
    pub fn next_import_item(
        &self,
        kind: ImportItemKind,
        after: i64,
    ) -> Result<Option<ImportItem>, CacheError> {
        Ok(self
            .conn()?
            .prepare_cached(
                "SELECT id, data FROM import_items
                 WHERE kind = ?1 AND id > ?2 ORDER BY id LIMIT 1",
            )?
            .query_row(params![kind.as_str(), after], |r| {
                Ok(ImportItem {
                    id: r.get(0)?,
                    data: r.get(1)?,
                })
            })
            .optional()?)
    }

    pub fn remove_import_item(&self, id: i64) -> Result<(), CacheError> {
        self.conn()?
            .execute("DELETE FROM import_items WHERE id = ?1", [id])?;
        Ok(())
    }
}
