//! JMAP: reading and flags.  Everything else falls back to the trait's
//! "not yet implemented" defaults.

use async_trait::async_trait;
use unkai_core::UnkaiError;
use unkai_core::models::{Email, Folder};
use unkai_imap::EnvelopeBatch;
use unkai_jmap::JmapClient;

use crate::{BackendKind, MailBackend};

// `JmapClient::method(self, …)` resolves to the inherent method, so this
// can't recurse into the trait.
#[async_trait]
impl MailBackend for JmapClient {
    fn kind(&self) -> BackendKind {
        BackendKind::Jmap
    }

    async fn list_folders(&mut self) -> Result<Vec<Folder>, UnkaiError> {
        JmapClient::list_folders(self).await
    }

    async fn fetch_envelopes(
        &mut self,
        folder: &str,
        limit: u32,
        since_uid: Option<u32>,
    ) -> Result<EnvelopeBatch, UnkaiError> {
        Ok(EnvelopeBatch {
            // JMAP has no UIDVALIDITY; `None` never counts as rotated.
            uidvalidity: None,
            envelopes: JmapClient::fetch_envelopes(self, folder, limit, since_uid).await?,
        })
    }

    async fn fetch_message(
        &mut self,
        folder: &str,
        uid: u32,
        account_id: &str,
    ) -> Result<Email, UnkaiError> {
        JmapClient::fetch_message(self, folder, uid, account_id).await
    }

    async fn fetch_message_with_raw(
        &mut self,
        folder: &str,
        uid: u32,
        account_id: &str,
    ) -> Result<(Email, Option<Vec<u8>>), UnkaiError> {
        let email = JmapClient::fetch_message(self, folder, uid, account_id).await?;
        // #644: JMAP's Email/get hands back parsed parts, not the wire
        // bytes a signature is computed over, so signed mail costs one
        // extra blob download.  Only signed messages pay it.  A failed
        // download leaves the message unverified (neutral chip) rather
        // than failing the open.
        let raw = if email.protection.as_deref() == Some("signed") {
            JmapClient::fetch_raw_message(self, folder, uid)
                .await
                .inspect_err(|e| {
                    tracing::warn!(
                        "fetch_message: raw fetch for signature check of \
                         {account_id}/{folder}/{uid} failed: {e}"
                    );
                })
                .ok()
        } else {
            None
        };
        Ok((email, raw))
    }

    async fn fetch_raw_message(&mut self, folder: &str, uid: u32) -> Result<Vec<u8>, UnkaiError> {
        JmapClient::fetch_raw_message(self, folder, uid).await
    }

    async fn set_read(&mut self, folder: &str, uid: u32, read: bool) -> Result<(), UnkaiError> {
        if read {
            JmapClient::mark_as_read(self, folder, uid).await
        } else {
            JmapClient::mark_as_unread(self, folder, uid).await
        }
    }

    async fn set_flagged(
        &mut self,
        folder: &str,
        uid: u32,
        flagged: bool,
    ) -> Result<(), UnkaiError> {
        JmapClient::set_flagged(self, folder, uid, flagged).await
    }

    async fn mark_as_answered(&mut self, folder: &str, uid: u32) -> Result<(), UnkaiError> {
        JmapClient::mark_as_answered(self, folder, uid).await
    }
}
