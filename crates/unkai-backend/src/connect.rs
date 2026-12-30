//! Opening a connection to an account's backend.

use unkai_core::UnkaiError;
use unkai_core::models::Account;
use unkai_imap::ImapClient;
use unkai_jmap::{JmapClient, LoginScheme};
use unkai_store::{Cache, credentials};

use crate::archive::ArchiveBackend;
use crate::jmap::JmapBackend;
use crate::pool::{self, PoolKey};
use crate::{BackendKind, MailBackend};

/// An account whose credentials are resolved but not used yet.
///
/// Commands that hide a row optimistically build this first: a missing
/// keychain entry then fails before anything changed, and only the
/// network step is left to roll back from.
pub struct Connector<'a> {
    account: &'a Account,
    source: Source,
}

enum Source {
    Server { password: String, cache: Cache },
    Archive(Cache),
}

impl<'a> Connector<'a> {
    /// `cache` is the database `account` was loaded from.  For an
    /// archive it is also where all its mail lives.
    pub fn new(account: &'a Account, cache: &Cache) -> Result<Self, UnkaiError> {
        let source = if BackendKind::of(account).is_local() {
            Source::Archive(cache.clone())
        } else {
            Source::Server {
                password: credentials::get_imap_password(&account.id)?,
                cache: cache.clone(),
            }
        };
        Ok(Self { account, source })
    }

    /// Reuse an idle connection, or connect and log in.  Uses the
    /// account's trusted certificates, so a self-signed server the user
    /// accepted keeps working.
    pub async fn connect(&self) -> Result<Box<dyn MailBackend>, UnkaiError> {
        let (password, cache) = match &self.source {
            Source::Server { password, cache } => (password, cache),
            Source::Archive(cache) => {
                return Ok(Box::new(ArchiveBackend::new(&self.account.id, cache)));
            }
        };
        let key = PoolKey::new(self.account, password);
        if let Some(idle) = pool::global().take(&key).await {
            return Ok(pool::lend(idle, key));
        }
        let fresh: Box<dyn MailBackend> = match BackendKind::of(self.account) {
            BackendKind::Jmap => {
                let client = self.jmap().await?;
                Box::new(JmapBackend::new(client, cache, &self.account.id))
            }
            _ => Box::new(self.imap(password, cache).await?),
        };
        Ok(pool::lend(fresh, key))
    }

    async fn imap(&self, password: &str, cache: &Cache) -> Result<ImapClient, UnkaiError> {
        let client = ImapClient::connect(
            &self.account.imap_host,
            self.account.imap_port,
            &self.account.email,
            password,
            &self.account.trusted_certs,
        )
        .await?;
        let (cache, account_id) = (cache.clone(), self.account.id.clone());
        Ok(client.with_known_uidvalidity(move |folder| {
            cache
                .get_sync_state(&account_id, folder)
                .ok()
                .flatten()?
                .uidvalidity
        }))
    }

    /// The concrete JMAP client, for JMAP submission — sending is not
    /// part of [`MailBackend`].
    pub async fn jmap(&self) -> Result<JmapClient, UnkaiError> {
        let url = self.account.jmap_url.as_deref().ok_or_else(|| {
            UnkaiError::Other(format!(
                "Account '{}' has use_jmap=true but no jmap_url configured",
                self.account.id
            ))
        })?;
        let Source::Server { password, cache } = &self.source else {
            return Err(UnkaiError::Other("An archive can't send mail".into()));
        };
        let id = &self.account.id;
        let known = if cache.jmap_wants_token(id, url)? {
            LoginScheme::Bearer
        } else {
            LoginScheme::Basic
        };
        let (email, certs) = (&self.account.email, &self.account.trusted_certs);
        let client = JmapClient::connect(url, email, password, known, certs).await?;
        let scheme = client.login_scheme();
        if scheme != known
            && let Err(e) = cache.set_jmap_wants_token(id, url, scheme == LoginScheme::Bearer)
        {
            tracing::warn!("could not note how '{id}' signs in: {e}");
        }
        Ok(client)
    }
}

/// Resolve credentials and connect in one step.
pub async fn connect(account: &Account, cache: &Cache) -> Result<Box<dyn MailBackend>, UnkaiError> {
    Connector::new(account, cache)?.connect().await
}
