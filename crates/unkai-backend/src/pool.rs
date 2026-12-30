//! Keeps finished connections around for the next command.
//!
//! Three rules make reuse safe:
//!
//! 1. Only a connection whose last command *succeeded* comes back.  After
//!    an error, or when a command was cancelled halfway, unread response
//!    data may still be in the pipe, so the connection is dropped.
//! 2. Every reuse starts with a short liveness check.  A connection that
//!    died while the laptop slept is replaced, not handed out.
//! 3. The key covers everything that went into the login.  After a changed
//!    password or server, old connections simply never match again.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use tokio::time::{Instant, timeout};
use unkai_core::UnkaiError;
use unkai_core::models::{Account, Email, Folder};
use unkai_core::search::MailQuery;

use crate::{BackendKind, EnvelopeBatch, FlagSnapshot, MailBackend, OlderEnvelopeBatch};

/// Idle time after which a connection is closed.  Below the five minutes
/// many home routers keep a silent connection open for.
const MAX_IDLE: Duration = Duration::from_secs(4 * 60);

/// Idle connections kept per account.  Servers limit parallel logins, so
/// this only covers "read a mail while the folder refreshes".
const MAX_IDLE_PER_ACCOUNT: usize = 2;

/// How long a liveness check may take before we reconnect instead.
const CHECK_TIMEOUT: Duration = Duration::from_secs(3);

/// Closing politely must never hold anything up.
const LOGOUT_TIMEOUT: Duration = Duration::from_secs(5);

/// Identifies connections that are interchangeable.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct PoolKey {
    account_id: String,
    /// Hash over server, login and password, so the key holds no secret.
    login: u64,
}

impl PoolKey {
    pub(crate) fn new(account: &Account, password: &str) -> Self {
        let mut h = DefaultHasher::new();
        BackendKind::of(account).hash(&mut h);
        account.imap_host.hash(&mut h);
        account.imap_port.hash(&mut h);
        account.jmap_url.hash(&mut h);
        account.email.hash(&mut h);
        password.hash(&mut h);
        // Withdrawing trust in a certificate has to take effect at once.
        for cert in &account.trusted_certs {
            format!("{cert:?}").hash(&mut h);
        }
        Self {
            account_id: account.id.clone(),
            login: h.finish(),
        }
    }
}

struct Idle {
    backend: Box<dyn MailBackend>,
    since: Instant,
}

#[derive(Default)]
pub(crate) struct Pool {
    idle: Mutex<HashMap<PoolKey, Vec<Idle>>>,
}

pub(crate) fn global() -> &'static Pool {
    static POOL: LazyLock<Pool> = LazyLock::new(Pool::default);
    &POOL
}

impl Pool {
    /// A working idle connection, if there is one.
    pub(crate) async fn take(&self, key: &PoolKey) -> Option<Box<dyn MailBackend>> {
        // The newest first: it is the most likely to still be alive.
        while let Some(mut idle) = self.pop(key) {
            if idle.since.elapsed() >= MAX_IDLE {
                continue;
            }
            match timeout(CHECK_TIMEOUT, idle.backend.check_alive()).await {
                Ok(Ok(())) => return Some(idle.backend),
                Ok(Err(e)) => tracing::debug!("idle connection is gone, replacing it: {e}"),
                Err(_) => tracing::debug!("idle connection didn't answer, replacing it"),
            }
        }
        None
    }

    fn pop(&self, key: &PoolKey) -> Option<Idle> {
        let mut idle = self.idle.lock().unwrap_or_else(PoisonError::into_inner);
        let found = idle.get_mut(key)?.pop();
        if idle.get(key).is_some_and(Vec::is_empty) {
            idle.remove(key);
        }
        found
    }

    /// Keep a connection, or hand it back if there are enough already.
    fn put(&self, key: PoolKey, backend: Box<dyn MailBackend>) -> Option<Box<dyn MailBackend>> {
        let mut idle = self.idle.lock().unwrap_or_else(PoisonError::into_inner);
        let slot = idle.entry(key).or_default();
        if slot.len() >= MAX_IDLE_PER_ACCOUNT {
            return Some(backend);
        }
        slot.push(Idle {
            backend,
            since: Instant::now(),
        });
        None
    }

    /// Close everything that has been idle for too long.
    async fn close_expired(&self) {
        let mut expired = Vec::new();
        {
            let mut idle = self.idle.lock().unwrap_or_else(PoisonError::into_inner);
            for slot in idle.values_mut() {
                expired.extend(slot.extract_if(.., |i| i.since.elapsed() >= MAX_IDLE));
            }
            idle.retain(|_, slot| !slot.is_empty());
        }
        for idle in expired {
            let _ = timeout(LOGOUT_TIMEOUT, idle.backend.logout()).await;
        }
    }
}

/// Wrap a connection so that `logout` returns it to the pool.
pub(crate) fn lend(backend: Box<dyn MailBackend>, key: PoolKey) -> Box<dyn MailBackend> {
    Box::new(Lent {
        pool: global(),
        backend,
        key,
        reusable: true,
    })
}

/// A connection in use.  Dropping it without `logout` closes it.
struct Lent {
    pool: &'static Pool,
    backend: Box<dyn MailBackend>,
    key: PoolKey,
    /// False while a command runs and after one failed.
    reusable: bool,
}

impl Lent {
    /// Start a command.  Until [`Lent::finish`] sees its success, the
    /// connection counts as unusable — that also covers a cancelled one.
    fn begin(&mut self) -> &mut dyn MailBackend {
        self.reusable = false;
        self.backend.as_mut()
    }

    fn finish<T>(&mut self, result: Result<T, UnkaiError>) -> Result<T, UnkaiError> {
        self.reusable = result.is_ok();
        result
    }
}

#[async_trait]
impl MailBackend for Lent {
    fn kind(&self) -> BackendKind {
        self.backend.kind()
    }

    async fn list_folders(&mut self) -> Result<Vec<Folder>, UnkaiError> {
        let result = self.begin().list_folders().await;
        self.finish(result)
    }

    async fn fetch_envelopes(
        &mut self,
        folder: &str,
        limit: u32,
        since_uid: Option<u32>,
    ) -> Result<EnvelopeBatch, UnkaiError> {
        let result = self.begin().fetch_envelopes(folder, limit, since_uid).await;
        self.finish(result)
    }

    async fn fetch_message(
        &mut self,
        folder: &str,
        uid: u32,
        account_id: &str,
    ) -> Result<Email, UnkaiError> {
        let result = self.begin().fetch_message(folder, uid, account_id).await;
        self.finish(result)
    }

    async fn fetch_message_with_raw(
        &mut self,
        folder: &str,
        uid: u32,
        account_id: &str,
    ) -> Result<(Email, Option<Vec<u8>>), UnkaiError> {
        let result = self
            .begin()
            .fetch_message_with_raw(folder, uid, account_id)
            .await;
        self.finish(result)
    }

    async fn fetch_raw_message(&mut self, folder: &str, uid: u32) -> Result<Vec<u8>, UnkaiError> {
        let result = self.begin().fetch_raw_message(folder, uid).await;
        self.finish(result)
    }

    async fn set_read(&mut self, folder: &str, uid: u32, read: bool) -> Result<(), UnkaiError> {
        let result = self.begin().set_read(folder, uid, read).await;
        self.finish(result)
    }

    async fn set_flagged(
        &mut self,
        folder: &str,
        uid: u32,
        flagged: bool,
    ) -> Result<(), UnkaiError> {
        let result = self.begin().set_flagged(folder, uid, flagged).await;
        self.finish(result)
    }

    async fn mark_as_answered(&mut self, folder: &str, uid: u32) -> Result<(), UnkaiError> {
        let result = self.begin().mark_as_answered(folder, uid).await;
        self.finish(result)
    }

    async fn mark_all_as_read(&mut self, folder: &str) -> Result<(), UnkaiError> {
        let result = self.begin().mark_all_as_read(folder).await;
        self.finish(result)
    }

    async fn list_all_uids(&mut self, folder: &str) -> Result<Vec<u32>, UnkaiError> {
        let result = self.begin().list_all_uids(folder).await;
        self.finish(result)
    }

    async fn list_unread_uids(&mut self, folder: &str) -> Result<Vec<u32>, UnkaiError> {
        let result = self.begin().list_unread_uids(folder).await;
        self.finish(result)
    }

    async fn fetch_flags(
        &mut self,
        folder: &str,
        uids: &[u32],
    ) -> Result<Vec<FlagSnapshot>, UnkaiError> {
        let result = self.begin().fetch_flags(folder, uids).await;
        self.finish(result)
    }

    async fn fetch_older_envelopes(
        &mut self,
        folder: &str,
        before_uid: u32,
        limit: u32,
    ) -> Result<OlderEnvelopeBatch, UnkaiError> {
        let result = self
            .begin()
            .fetch_older_envelopes(folder, before_uid, limit)
            .await;
        self.finish(result)
    }

    async fn search_envelopes(
        &mut self,
        folder: &str,
        query: &MailQuery,
        before_uid: Option<u32>,
        limit: u32,
    ) -> Result<OlderEnvelopeBatch, UnkaiError> {
        let result = self
            .begin()
            .search_envelopes(folder, query, before_uid, limit)
            .await;
        self.finish(result)
    }

    async fn fetch_attachment(
        &mut self,
        folder: &str,
        uid: u32,
        part_id: u32,
    ) -> Result<Vec<u8>, UnkaiError> {
        let result = self.begin().fetch_attachment(folder, uid, part_id).await;
        self.finish(result)
    }

    async fn fetch_calendar_payload(
        &mut self,
        folder: &str,
        uid: u32,
    ) -> Result<Option<Vec<u8>>, UnkaiError> {
        let result = self.begin().fetch_calendar_payload(folder, uid).await;
        self.finish(result)
    }

    async fn move_message(
        &mut self,
        from_folder: &str,
        uid: u32,
        to_folder: &str,
    ) -> Result<(), UnkaiError> {
        let result = self.begin().move_message(from_folder, uid, to_folder).await;
        self.finish(result)
    }

    async fn move_messages(
        &mut self,
        from_folder: &str,
        uids: &[u32],
        to_folder: &str,
    ) -> Result<(), UnkaiError> {
        let result = self
            .begin()
            .move_messages(from_folder, uids, to_folder)
            .await;
        self.finish(result)
    }

    async fn delete_message(&mut self, folder: &str, uid: u32) -> Result<(), UnkaiError> {
        let result = self.begin().delete_message(folder, uid).await;
        self.finish(result)
    }

    async fn delete_all_messages(&mut self, folder: &str) -> Result<u32, UnkaiError> {
        let result = self.begin().delete_all_messages(folder).await;
        self.finish(result)
    }

    async fn create_folder(&mut self, name: &str) -> Result<(), UnkaiError> {
        let result = self.begin().create_folder(name).await;
        self.finish(result)
    }

    async fn delete_folder(&mut self, name: &str) -> Result<(), UnkaiError> {
        let result = self.begin().delete_folder(name).await;
        self.finish(result)
    }

    async fn rename_folder(&mut self, from: &str, to: &str) -> Result<(), UnkaiError> {
        let result = self.begin().rename_folder(from, to).await;
        self.finish(result)
    }

    async fn append_message(
        &mut self,
        folder: &str,
        raw: &[u8],
        flags: &[&str],
        received: Option<DateTime<Utc>>,
    ) -> Result<(), UnkaiError> {
        let result = self
            .begin()
            .append_message(folder, raw, flags, received)
            .await;
        self.finish(result)
    }

    async fn list_message_ids(&mut self, folder: &str) -> Result<HashSet<String>, UnkaiError> {
        let result = self.begin().list_message_ids(folder).await;
        self.finish(result)
    }

    async fn find_uid_by_message_id(
        &mut self,
        folder: &str,
        message_id: &str,
    ) -> Result<Option<u32>, UnkaiError> {
        let result = self
            .begin()
            .find_uid_by_message_id(folder, message_id)
            .await;
        self.finish(result)
    }

    async fn check_alive(&mut self) -> Result<(), UnkaiError> {
        let result = self.begin().check_alive().await;
        self.finish(result)
    }

    async fn logout(self: Box<Self>) -> Result<(), UnkaiError> {
        let Lent {
            pool,
            backend,
            key,
            reusable,
        } = *self;
        let surplus = if reusable {
            pool.put(key, backend)
        } else {
            Some(backend)
        };
        if let Some(backend) = surplus {
            return timeout(LOGOUT_TIMEOUT, backend.logout())
                .await
                .unwrap_or(Ok(()));
        }
        tokio::spawn(async move {
            tokio::time::sleep(MAX_IDLE).await;
            pool.close_expired().await;
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    /// What the fake server sees and how it behaves.
    #[derive(Default)]
    struct Server {
        dead: AtomicBool,
        hangs: AtomicBool,
        logouts: AtomicUsize,
    }

    struct Fake(Arc<Server>);

    #[async_trait]
    impl MailBackend for Fake {
        fn kind(&self) -> BackendKind {
            BackendKind::Imap
        }
        async fn list_folders(&mut self) -> Result<Vec<Folder>, UnkaiError> {
            Ok(Vec::new())
        }
        async fn fetch_envelopes(
            &mut self,
            _: &str,
            _: u32,
            _: Option<u32>,
        ) -> Result<EnvelopeBatch, UnkaiError> {
            std::future::pending().await
        }
        async fn fetch_message(&mut self, _: &str, _: u32, _: &str) -> Result<Email, UnkaiError> {
            Err(UnkaiError::MessageGone)
        }
        async fn fetch_message_with_raw(
            &mut self,
            _: &str,
            _: u32,
            _: &str,
        ) -> Result<(Email, Option<Vec<u8>>), UnkaiError> {
            Err(UnkaiError::MessageGone)
        }
        async fn fetch_raw_message(&mut self, _: &str, _: u32) -> Result<Vec<u8>, UnkaiError> {
            Err(UnkaiError::MessageGone)
        }
        async fn check_alive(&mut self) -> Result<(), UnkaiError> {
            if self.0.hangs.load(Ordering::SeqCst) {
                return std::future::pending().await;
            }
            if self.0.dead.load(Ordering::SeqCst) {
                return Err(UnkaiError::Network("gone".into()));
            }
            Ok(())
        }
        async fn logout(self: Box<Self>) -> Result<(), UnkaiError> {
            self.0.logouts.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    fn key(login: u64) -> PoolKey {
        PoolKey {
            account_id: "a".into(),
            login,
        }
    }

    fn fixture() -> (&'static Pool, Arc<Server>) {
        (Box::leak(Box::default()), Arc::default())
    }

    fn lent(pool: &'static Pool, server: &Arc<Server>) -> Box<dyn MailBackend> {
        Box::new(Lent {
            pool,
            backend: Box::new(Fake(server.clone())),
            key: key(1),
            reusable: true,
        })
    }

    #[tokio::test(start_paused = true)]
    async fn a_healthy_connection_is_reused_for_the_same_login_only() {
        let (pool, server) = fixture();
        let mut c = lent(pool, &server);
        c.list_folders().await.unwrap();
        c.logout().await.unwrap();

        assert!(pool.take(&key(2)).await.is_none());
        assert!(pool.take(&key(1)).await.is_some());
        assert!(pool.take(&key(1)).await.is_none(), "only lent out once");
        assert_eq!(server.logouts.load(Ordering::SeqCst), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_or_cancelled_command_ends_the_connection() {
        let (pool, server) = fixture();
        let mut failed = lent(pool, &server);
        assert!(failed.fetch_raw_message("f", 1).await.is_err());
        failed.logout().await.unwrap();

        let mut cancelled = lent(pool, &server);
        let call = cancelled.fetch_envelopes("f", 1, None);
        assert!(timeout(Duration::from_secs(1), call).await.is_err());
        cancelled.logout().await.unwrap();

        assert!(pool.take(&key(1)).await.is_none());
        assert_eq!(server.logouts.load(Ordering::SeqCst), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn dead_and_silent_connections_are_not_handed_out() {
        let (pool, server) = fixture();
        lent(pool, &server).logout().await.unwrap();
        server.dead.store(true, Ordering::SeqCst);
        assert!(pool.take(&key(1)).await.is_none());

        server.dead.store(false, Ordering::SeqCst);
        lent(pool, &server).logout().await.unwrap();
        server.hangs.store(true, Ordering::SeqCst);
        let start = Instant::now();
        assert!(pool.take(&key(1)).await.is_none());
        assert_eq!(start.elapsed(), CHECK_TIMEOUT);
    }

    #[tokio::test(start_paused = true)]
    async fn idle_connections_are_limited_and_closed_after_a_while() {
        let (pool, server) = fixture();
        let open: Vec<_> = (0..4).map(|_| lent(pool, &server)).collect();
        for c in open {
            c.logout().await.unwrap();
        }
        assert_eq!(server.logouts.load(Ordering::SeqCst), 2, "surplus closed");

        tokio::time::sleep(MAX_IDLE + Duration::from_secs(1)).await;
        assert_eq!(server.logouts.load(Ordering::SeqCst), 4, "idle closed");
        assert!(pool.take(&key(1)).await.is_none());
    }

    #[test]
    fn the_key_changes_with_anything_the_login_depends_on() {
        let account = |host: &str| -> Account {
            serde_json::from_value(serde_json::json!({
                "id": "a", "display_name": "A", "email": "a@example.com",
                "imap_host": host, "imap_port": 993,
                "smtp_host": "smtp.example.com", "smtp_port": 465,
            }))
            .expect("minimal account")
        };
        let base = PoolKey::new(&account("one"), "pw");
        assert_eq!(base, PoolKey::new(&account("one"), "pw"));
        assert_ne!(base, PoolKey::new(&account("two"), "pw"));
        assert_ne!(base, PoolKey::new(&account("one"), "other"));
    }
}
