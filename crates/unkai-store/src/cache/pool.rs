//! Connection pool and PRAGMA tuning for the local mail cache.
//!
//! SQLite is a single-file embedded database. "Scaling" it means choosing
//! sane PRAGMAs and serialising writes; the library choice matters less
//! than those. The settings below are the standard high-throughput
//! desktop-app recipe:
//!
//! - **`PRAGMA key`** — SQLCipher's unlock pragma. MUST be the first
//!   statement on every connection, before any query touches the DB.
//!   The key is a 32-byte raw binary value, passed as `x'<hex>'` so
//!   SQLCipher skips PBKDF2 derivation (we already have CSPRNG bytes).
//!
//! - **WAL (Write-Ahead Logging)** — readers never block writers and vice
//!   versa. Without WAL, every write takes an exclusive lock on the whole
//!   DB, which would freeze the UI while the sync thread writes envelopes.
//!
//! - **`synchronous = NORMAL`** — WAL is checkpointed at shutdown rather
//!   than on every commit. Safe (we still survive crashes, just not a
//!   hard OS-level power loss mid-commit) and dramatically faster.
//!
//! - **`busy_timeout = 5000ms`** — if a second connection finds the write
//!   lock held, wait up to 5s instead of failing immediately. This papers
//!   over brief contention between the sync thread and a UI query.
//!
//! - **`foreign_keys = ON`** — SQLite ignores FK constraints by default;
//!   we want `ON DELETE CASCADE` on `message_bodies` to actually fire.
//!
//! # Why r2d2
//!
//! A pool lets N reader connections run concurrently against a WAL
//! database — useful once we start doing searches or background sync
//! while the UI is also pulling envelopes. One pool, shared by the
//! whole app, created once at startup.

use std::path::Path;
use std::time::Duration;

use r2d2::Pool;
use r2d2_sqlite::SqliteConnectionManager;
use rusqlite::{Connection, TransactionBehavior};

use crate::cache::CacheError;

pub type SqlitePool = Pool<SqliteConnectionManager>;

/// Apply `PRAGMA key` first (SQLCipher unlock), then the scaling-oriented
/// PRAGMAs. r2d2 calls this on every newly opened pooled connection via
/// `.with_init(...)`, so each connection is fully unlocked and configured
/// before it leaves the pool.
///
/// `key_hex` MUST be a 64-character lowercase hex string; see `key.rs`.
/// We validate the length here because a malformed literal would otherwise
/// be silently treated by SQLCipher as a passphrase and derive a different
/// (wrong) key, locking us out of our own DB.
fn apply_pragmas(conn: &mut Connection, key_hex: &str) -> rusqlite::Result<()> {
    if key_hex.len() != 64 || !key_hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(rusqlite::Error::InvalidParameterName(
            "DB master key must be 64 hex chars".into(),
        ));
    }
    // `PRAGMA key` does not accept bound parameters — it has to be a
    // literal. The key_hex check above keeps this free of SQL injection.
    conn.execute_batch(&format!("PRAGMA key = \"x'{key_hex}'\";"))?;

    // Touch the DB so SQLCipher actually tries to decrypt a page. Without
    // a real read, a wrong key doesn't surface until the first real query
    // — and we'd rather the error happen here, inside open_pool.
    let _: i64 = conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get(0))?;

    apply_scaling_pragmas(conn)
}

/// The key-independent half of the recipe above — shared with the
/// plaintext pool opener for `shared.db` (#532), which skips the
/// SQLCipher unlock entirely.
fn apply_scaling_pragmas(conn: &mut Connection) -> rusqlite::Result<()> {
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.busy_timeout(Duration::from_millis(5000))?;
    // Take the write lock at the start.  A transaction that reads first
    // and then writes fails at once if someone else wrote in between;
    // `busy_timeout` doesn't help there.
    conn.set_transaction_behavior(TransactionBehavior::Immediate);
    Ok(())
}

/// Open (or create) the cache database at `path` and return a ready-to-use pool.
///
/// The `key_hex` is the 64-char hex master key (see `key::get_or_create_master_key`).
/// Every connection the pool hands out will already be unlocked.
pub fn open_pool(path: &Path, key_hex: String) -> Result<SqlitePool, CacheError> {
    // Small pool — a desktop app rarely benefits from more than a handful
    // of connections. The cost of a connection is ~100KB of SQLite state.
    open_sized_pool(path, key_hex, 8, 8)
}

/// [`open_pool`] with explicit limits.  `idle` connections are opened
/// right away, so databases that are rarely used pass a low number.
pub(crate) fn open_sized_pool(
    path: &Path,
    key_hex: String,
    max: u32,
    idle: u32,
) -> Result<SqlitePool, CacheError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| CacheError::Open(format!("create cache dir: {e}")))?;
    }

    let manager =
        SqliteConnectionManager::file(path).with_init(move |c| apply_pragmas(c, &key_hex));

    Pool::builder()
        .max_size(max)
        .min_idle(Some(idle))
        .build(manager)
        .map_err(|e| CacheError::Open(format!("build pool: {e}")))
}

/// Open the database once, so a wrong key or a damaged file is reported
/// at once.  A pool would keep retrying for 30 seconds.
pub(crate) fn check_key(path: &Path, key_hex: &str) -> Result<(), CacheError> {
    open_once(path, |conn| apply_pragmas(conn, key_hex))
}

/// Create or open the database with a single connection, before a pool
/// opens several at the same time.  In a new file each of those would
/// switch to WAL, and SQLite lets only one of them do that: the others
/// fail with "database is locked" at once, whatever the busy timeout is.
fn open_once(
    path: &Path,
    init: impl FnOnce(&mut Connection) -> rusqlite::Result<()>,
) -> Result<(), CacheError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| CacheError::Open(format!("create database dir: {e}")))?;
    }
    init(&mut Connection::open(path)?)?;
    Ok(())
}

/// Open (or create) a **plaintext** SQLite pool — no SQLCipher key.
///
/// Only for the machine-level `shared.db` (#532), which holds nothing
/// but the public URLhaus feed snapshot: encrypting a verbatim copy of
/// a public dataset would spend keychain complexity (whose machine key?
/// which profile unlocks it?) to protect data anyone can download.
/// Every profile-scoped database keeps going through [`open_pool`].
pub(crate) fn open_plain_pool(path: &Path) -> Result<SqlitePool, CacheError> {
    plain_pool(path, apply_scaling_pragmas)
}

/// [`open_plain_pool`] with the setup of a connection as an argument, so
/// that a test can watch it.
fn plain_pool<F>(path: &Path, init: F) -> Result<SqlitePool, CacheError>
where
    F: Fn(&mut Connection) -> rusqlite::Result<()> + Send + Sync + 'static,
{
    open_once(path, &init)?;

    let manager = SqliteConnectionManager::file(path).with_init(init);

    // Smaller than the mail-cache pool: the shared DB serves point
    // lookups plus one hourly bulk rewrite — two connections cover
    // "the refresh writes while a lookup reads" under WAL.
    Pool::builder()
        .max_size(2)
        .build(manager)
        .map_err(|e| CacheError::Open(format!("build shared pool: {e}")))
}

/// Plaintext twin of [`open_memory_pool`] for `SharedCache` tests —
/// same unique-URI isolation trick, no key pragma.
pub(crate) fn open_plain_memory_pool() -> Result<SqlitePool, CacheError> {
    use rusqlite::OpenFlags;
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let uri = format!("file:unkai_test_shared_mem_{id}?mode=memory&cache=shared");
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_URI;
    let manager = SqliteConnectionManager::file(uri)
        .with_flags(flags)
        .with_init(apply_scaling_pragmas);
    Pool::builder()
        .max_size(2)
        .build(manager)
        .map_err(|e| CacheError::Open(format!("build shared memory pool: {e}")))
}

/// Convenience: open an in-memory pool with a unique, process-local name.
///
/// Each call gets a fresh memory DB that only its own pool can see — this
/// isolates tests that run in parallel. The `file::<name>:?mode=memory&
/// cache=shared` URI lets multiple pooled connections share one DB while
/// the counter-driven name prevents other tests from crashing into it.
///
/// `pub(crate)` and *not* `cfg(test)` so sibling modules
/// (e.g. `account_store`) can build a Cache for their own unit tests.
/// Production code should never call this — it bypasses the keychain.
pub(crate) fn open_memory_pool() -> Result<SqlitePool, CacheError> {
    use rusqlite::OpenFlags;
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let uri = format!("file:unkai_test_mem_{id}?mode=memory&cache=shared");
    // `SQLITE_OPEN_URI` is required for the URI form to be honoured.
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_URI;
    // Fixed all-zero test key — tests never touch the real keychain,
    // and the on-disk risk is nil since it's a memory DB.
    let key_hex = "0".repeat(64);
    let manager = SqliteConnectionManager::file(uri)
        .with_flags(flags)
        .with_init(move |c| apply_pragmas(c, &key_hex));
    Pool::builder()
        .max_size(4)
        .build(manager)
        .map_err(|e| CacheError::Open(format!("build memory pool: {e}")))
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    /// The key and page format must survive an update of SQLCipher or
    /// OpenSSL, or every user loses the cache.  The file was written by
    /// SQLCipher 4.20 with OpenSSL 3.6.3.
    #[test]
    fn a_database_from_an_older_openssl_still_opens() {
        // Test-only scratch space, unpredictable and without secrets.
        // nosemgrep: rust.lang.security.temp-dir.temp-dir
        let dir = std::env::temp_dir().join(format!("unkai-pool-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cache.db");
        std::fs::write(&path, include_bytes!("../../testdata/openssl-3.6.db")).unwrap();

        let key = "0123456789abcdef".repeat(4);
        assert!(check_key(&path, &"0".repeat(64)).is_err());
        let pool = open_sized_pool(&path, key, 1, 1).unwrap();
        let conn = pool.get().unwrap();
        let subject = |id: i64| -> String {
            conn.query_row("SELECT subject FROM mail WHERE id = ?1", [id], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(subject(1), "written by OpenSSL 3.6");
        conn.execute("INSERT INTO mail (subject) VALUES ('new')", [])
            .unwrap();
        assert_eq!(subject(2), "new");
        // Lists the pages whose checksum is wrong.
        let mut check = conn.prepare("PRAGMA cipher_integrity_check").unwrap();
        assert!(check.query([]).unwrap().next().unwrap().is_none());

        drop(check);
        drop(conn);
        drop(pool);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// See [`open_once`].  The pool tries again, so a failure only shows
    /// up in the log and as a slower start.
    #[test]
    fn a_new_plain_database_is_set_up_without_a_failed_connection() {
        // Test-only scratch space, unpredictable and without secrets.
        // nosemgrep: rust.lang.security.temp-dir.temp-dir
        let dir = std::env::temp_dir().join(format!("unkai-pool-{}", uuid::Uuid::new_v4()));
        let errors = Arc::new(Mutex::new(Vec::new()));
        // Whether two connections meet is a matter of luck, so try often.
        for i in 0..50 {
            let seen = Arc::clone(&errors);
            let pool = plain_pool(&dir.join(format!("{i}.db")), move |conn| {
                apply_scaling_pragmas(conn)
                    .inspect_err(|e| seen.lock().unwrap().push(e.to_string()))
            })
            .unwrap();
            let mode: String = pool
                .get()
                .unwrap()
                .query_row("PRAGMA journal_mode", [], |r| r.get(0))
                .unwrap();
            assert_eq!(mode, "wal");
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(*errors.lock().unwrap(), Vec::<String>::new());
    }
}
