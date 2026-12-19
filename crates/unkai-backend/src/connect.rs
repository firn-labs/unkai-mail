//! Opening a connection to an account's backend.

use unkai_core::UnkaiError;
use unkai_core::models::Account;
use unkai_imap::ImapClient;
use unkai_jmap::JmapClient;
use unkai_store::credentials;

use crate::{BackendKind, MailBackend};

/// An account whose credentials are resolved but not used yet.
///
/// Commands that hide a row optimistically build this first: a missing
/// keychain entry then fails before anything changed, and only the
/// network step is left to roll back from.
pub struct Connector<'a> {
    account: &'a Account,
    password: String,
}

impl<'a> Connector<'a> {
    pub fn new(account: &'a Account) -> Result<Self, UnkaiError> {
        Ok(Self {
            account,
            password: credentials::get_imap_password(&account.id)?,
        })
    }

    /// Connect and log in.  Uses the account's trusted certificates, so a
    /// self-signed server the user accepted keeps working.
    pub async fn connect(&self) -> Result<Box<dyn MailBackend>, UnkaiError> {
        match BackendKind::of(self.account) {
            BackendKind::Imap => Ok(Box::new(self.imap().await?)),
            BackendKind::Jmap => Ok(Box::new(self.jmap().await?)),
        }
    }

    async fn imap(&self) -> Result<ImapClient, UnkaiError> {
        ImapClient::connect(
            &self.account.imap_host,
            self.account.imap_port,
            &self.account.email,
            &self.password,
            &self.account.trusted_certs,
        )
        .await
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
        JmapClient::connect(url, &self.account.email, &self.password).await
    }
}

/// Resolve credentials and connect in one step.
pub async fn connect(account: &Account) -> Result<Box<dyn MailBackend>, UnkaiError> {
    Connector::new(account)?.connect().await
}
