//! Sending, drafts, and the outbox queue.
//!
//! Mirrors `ui/src/lib/api/compose.ts`.

use std::time::Duration;

use unkai_backend::{BackendKind, Connector, MailBackend, Operation, connect, find_by_message_id};
use unkai_core::UnkaiError;
use unkai_core::mail_util::FolderRole;
use unkai_core::models::Account;
use unkai_core::models::OutgoingEmail;
use unkai_jmap::JmapClient;
use unkai_smtp::{PlannedEnvelope, Protection, SmtpClient, build_outgoing_message};
use unkai_store::Cache;
use unkai_store::credentials;
use unkai_store::{OutboxClaim, OutboxRow};
use zeroize::Zeroizing;

use crate::crypto_bridge::{AppCryptoBridge, resolve_pgp_passphrase, resolve_smime_passphrase};
use crate::mail::emit_mail_flags_updated;
use crate::notify::OutboxUpdatedPayload;
use crate::notify::UiNotifier;
use crate::state::AppContext;
use crate::support::{folder_for, load_account, should_clean_cache_for_delete};

// ── SMTP commands ───────────────────────────────────────────────

/// Reference to the original message a Compose send is responding to
/// (#255).  Set by Compose's reply / reply-all / "respond with
/// meeting" flows so the backend can flip the IMAP `\Answered` flag
/// (or JMAP `$answered` keyword) on the original and stamp the
/// per-kind `replied_kind` into the local cache, which drives the
/// reply-icon prefix on the mail-list row.  `None` for fresh
/// composes and forwards, which aren't answers, and for reply drafts
/// that were opened again: those only know the Message-ID of the
/// original, see [`mark_answered`].
///
/// `Serialize` so the Outbox (#276) can stash this alongside the
/// queued `OutgoingEmail` and replay it on a successful drain
/// retry.
#[derive(Debug, Clone, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepliedToRef {
    /// The account that has the original, which needn't be the one that
    /// sends the answer: UIDs of one mean other mails in the other.
    /// Missing in rows that an older version queued.
    #[serde(default)]
    pub account_id: Option<String>,
    pub folder: String,
    pub uid: u32,
    /// `"reply"` / `"reply-all"` / `"meeting"`.  Anything else falls
    /// through to a generic answered icon — the validation here is
    /// loose because the backend treats this as opaque metadata.
    /// `None` for a reply draft, which doesn't say.
    #[serde(default)]
    pub kind: Option<String>,
}

/// What Compose knows about the mail that is being answered.
#[derive(Debug, Clone, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(untagged)]
pub enum RepliedTo {
    /// The user clicked "Reply" on this one.
    Mail(RepliedToRef),
    /// The answer was a draft in this account.  It only has the Message-ID
    /// of the original.
    #[serde(rename_all = "camelCase")]
    Draft { account_id: String },
}

/// Source row for the edit-from-outbox flow (#276).  Tells
/// `send_email` "I'm replacing the queued row with this id" —
/// the new copy takes its place in one step, so the queue never
/// holds two versions of the same message.  Optional on every send; absent for ordinary sends
/// (compose / reply / forward) and for retries that re-fire
/// the existing queued row in place.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutboxSourceRef {
    pub id: i64,
}

/// Pre-computed display fields for an Outbox row.  Cheap to render
/// straight onto the row without re-deserialising the full
/// `OutgoingEmail` JSON for every list refresh.
pub fn outbox_display_fields(email: &OutgoingEmail) -> (String, String, String) {
    let to_display = email.to.join(", ");
    (email.from.clone(), to_display, email.subject.clone())
}

/// Send an email via the account's configured SMTP server (#276).
///
/// **Always queue first.**  Every send routes through the local
/// `outbox_messages` table before touching SMTP.  Validation
/// (build the lettre `Message`) runs synchronously so the user
/// still gets a Compose-modal error for malformed addresses; the
/// row is then enqueued and a Tokio task spawned to attempt the
/// drain.  On a healthy network the drain finishes in the same
/// tick and the row never paints in the UI; on failure the row
/// stays for the periodic retry sweep in `background_sync_loop`.
///
/// The post-send work that used to live here (Sent APPEND,
/// answered-flag flip, JMAP send) is factored into
/// `try_drain_outbox_entry` — the spawned task and the retry
/// sweep call into the same helper so the success path is
/// identical regardless of when the drain fires.
///
/// `replied_to` (#255) is preserved through queue + retry so a
/// reply that takes a few sweeps to land still flips `\Answered`
/// on the original message.
///
/// `outbox_source` (#276 follow-up) carries the id of a queued
/// row this send is replacing — the edit-from-outbox path.  When
/// set, the row is removed before the new copy is enqueued so
/// the queue never briefly holds both versions.  Cancelling
/// Compose never reaches this command, so the original row stays
/// put on cancel.
pub async fn send_email(
    account_id: String,
    mut email: OutgoingEmail,
    replied_to: Option<RepliedTo>,
    outbox_source: Option<OutboxSourceRef>,
    pgp_passphrase: Option<String>,
    ctx: &AppContext,
) -> Result<i64, UnkaiError> {
    let cache = &ctx.cache;
    // PGP passphrase (#57): the Compose UI prompts the user when
    // they tick "Encrypt" and submit, then hands the value through
    // this IPC.  We don't store it anywhere — it's threaded straight
    // into the first send attempt and dropped when this command
    // returns.  Background outbox retries that fire later won't have
    // it, so encrypted rows that fail to drain surface a clear
    // "needs interactive retry" error and the Compose retry path
    // can re-prompt.

    // Validate up-front: building the lettre Message rejects bad
    // addresses, missing bodies, etc.  Doing it here means
    // user-facing input errors still surface in Compose's modal
    // rather than landing silently in the Outbox.  The
    // backend routing decision (`BackendKind::of`) doesn't care —
    // every path needs a valid OutgoingEmail.
    build_outgoing_message(&email)?;
    Protection::of(&email)?;

    // Fixed now, so a retry after a lost answer sends the same mail
    // again and not a second one.  An edited mail is a new one.
    email.message_id = Some(unkai_smtp::new_message_id(&email.from));

    let (from_header, to_display, subject) = outbox_display_fields(&email);
    let outgoing_json = serde_json::to_string(&email)
        .map_err(|e| UnkaiError::Other(format!("serialize OutgoingEmail for outbox: {e}")))?;
    let replied_to_json =
        match replied_to.as_ref() {
            Some(rt) => Some(serde_json::to_string(rt).map_err(|e| {
                UnkaiError::Other(format!("serialize RepliedToRef for outbox: {e}"))
            })?),
            None => None,
        };

    // A row that is being sent right now can't be replaced any more.
    let source = outbox_source
        .map(|src| claim_outbox(cache, src.id))
        .transpose()?;

    let entry_id = cache.enqueue_outbox(
        &unkai_store::OutboxEnqueue {
            account_id: account_id.clone(),
            outgoing_json,
            replied_to_json,
            from_header,
            to_display,
            subject,
            skip_sent_copy: email.skip_sent_copy,
        },
        source.as_ref(),
    )?;
    drop(source);

    // Tell the frontend the queue grew so the synthetic Outbox
    // folder appears in the sidebar (no-op when the drain task
    // beats us — the row has already been removed by the time the
    // listener acts).
    emit_outbox_updated(cache, ctx.ui.as_ref());

    // Kick off the drain attempt immediately on a background
    // task.  The task captures its own `AppContext` clone (a couple
    // of `Arc` bumps) so it outlives this command's return.  Cheap:
    // ~tens of microseconds per spawn.  Carries the freshly-prompted
    // PGP passphrase (#57) inline so the *first* drain attempt can
    // encrypt without re-prompting; subsequent retries from the
    // periodic sweep don't get it, by design.
    let spawned = ctx.clone();
    tokio::spawn(async move {
        let _ = try_drain_outbox_entry_with_passphrase(
            spawned.ui.as_ref(),
            &spawned.cache,
            entry_id,
            pgp_passphrase.as_deref(),
        )
        .await;
    });

    // #276 follow-up: return the new row id so Compose can hand
    // it to App.svelte's `onsentenqueued` callback.  The
    // edit-from-outbox path uses it to surface the new (or
    // still-failing) row in the right pane immediately, so the
    // user sees their edit in the queue without manually
    // re-clicking the row.
    Ok(entry_id)
}

/// Claim an outbox row, or say why it can't be changed now.
fn claim_outbox(cache: &Cache, entry_id: i64) -> Result<OutboxClaim, UnkaiError> {
    cache.claim_outbox(entry_id).ok_or_else(|| {
        UnkaiError::Other("This mail is being sent right now. Try again in a moment.".into())
    })
}

/// Try to send one mail from the outbox.  Its row goes on success and
/// keeps the error otherwise.  Does nothing if someone else is already
/// sending it.
///
/// Best-effort by design: any failure in the post-send Sent
/// APPEND / answered-flag flip is logged and the row is still
/// removed (the SMTP succeeded, the user's mail is out, the
/// missing local-side bookkeeping will reconcile on the next
/// envelope fetch).
pub async fn try_drain_outbox_entry(ui: &dyn UiNotifier, cache: &Cache, entry_id: i64) {
    let _ = try_drain_outbox_entry_with_passphrase(ui, cache, entry_id, None).await;
}

/// Like [`try_drain_outbox_entry`], with a passphrase the user just
/// typed (#57) and with the error, so that Compose and the outbox can
/// show it (#341).  Without a passphrase, a mail that needs one fails
/// with an error that asks for it.
pub async fn try_drain_outbox_entry_with_passphrase(
    ui: &dyn UiNotifier,
    cache: &Cache,
    entry_id: i64,
    pgp_passphrase: Option<&str>,
) -> Result<(), UnkaiError> {
    // Two senders at once would send the mail twice (#292).
    let claim = claim_outbox(cache, entry_id)?;
    // The row is gone if another one was faster or the user deleted it.
    let Some(row) = cache.get_outbox(entry_id)? else {
        return Ok(());
    };

    let email: OutgoingEmail = match serde_json::from_str(&row.outgoing_json) {
        Ok(e) => e,
        Err(e) => {
            // Hard-failed deserialise — almost certainly a schema
            // change upstream.  Record the error so the user can
            // see it on the row and decide to delete.
            let msg = format!("malformed outbox payload: {e}");
            if let Err(c) = cache.record_outbox_failure(entry_id, &msg) {
                tracing::warn!("record_outbox_failure failed: {c}");
            }
            return Err(UnkaiError::Other(msg));
        }
    };
    let replied_to: Option<RepliedTo> =
        row.replied_to_json
            .as_deref()
            .and_then(|s| match serde_json::from_str(s) {
                Ok(r) => Some(r),
                Err(e) => {
                    tracing::warn!("malformed outbox replied_to_json: {e}");
                    None
                }
            });

    // Removing an account removes its rows too, so this only fails if
    // the database can't be read.  The mail stays.
    let account = load_account(cache, &row.account_id)?;

    // Outbox sweeps (no passphrase) surface "needs interactive
    // retry" for encrypted rows; the first-attempt path from
    // `send_email` carries the freshly-prompted passphrase forward.
    let send_result = run_send_pipeline(cache, &account, &row, &email, pgp_passphrase).await;

    match send_result {
        Ok(()) => {
            if let Err(e) = cache.remove_outbox(&claim) {
                tracing::warn!("remove_outbox after success failed: {e}");
            }
            drop(claim);
            emit_outbox_updated(cache, ui);
            // Can take a while, and the mail is out already.
            mark_answered(ui, cache, &account, &email, replied_to).await;
            Ok(())
        }
        Err(e) => {
            let msg = format!("{e}");
            tracing::info!(
                "outbox drain for entry {entry_id} (account '{}') failed: {msg}",
                row.account_id
            );
            if let Err(c) = cache.record_outbox_failure(entry_id, &msg) {
                tracing::warn!("record_outbox_failure failed: {c}");
            }
            emit_outbox_updated(cache, ui);
            Err(e)
        }
    }
}

/// Build, protect and send one mail, for every outbox attempt.
///
/// Once the servers have taken the mail this returns `Ok`: a failure to
/// store the Sent copy is only logged, because a retry would send the
/// mail again.
///
/// `pgp_passphrase` (#57) unlocks the key for protected mail.  A
/// background retry doesn't have it, so without a saved passphrase such
/// a mail fails with a clear error and is never sent as plain text.
pub async fn run_send_pipeline(
    cache: &Cache,
    account: &Account,
    row: &OutboxRow,
    email: &OutgoingEmail,
    pgp_passphrase: Option<&str>,
) -> Result<(), UnkaiError> {
    let bridge = sending_bridge(account, cache, email, pgp_passphrase)?;
    let mail = unkai_smtp::prepare(
        email,
        bridge
            .as_ref()
            .map(|b| b as &dyn unkai_core::crypto::CryptoBridge),
    )?;

    let mut mailer = Mailer::new(account, cache, email.request_delivery_receipt).await?;
    deliver(&mut mailer, &mail.copies, &row.delivered_to, |recipients| {
        // The mail would go out twice if this were lost.
        if let Err(e) = cache.record_outbox_delivery(row.id, recipients) {
            tracing::warn!("could not record a delivery of outbox row {}: {e}", row.id);
        }
    })
    .await?;

    let sent_copy = if email.skip_sent_copy {
        mailer.finish().await;
        Ok(())
    } else if let Route::Jmap(client) = &mailer.route {
        client.store_in_sent(&mail.sent_copy).await
    } else {
        mailer.finish().await;
        append_to_sent(account, &mail.sent_copy, cache).await
    };
    if let Err(e) = sent_copy {
        tracing::warn!(
            "Sent OK but failed to store a copy in Sent for account '{}': {e}",
            account.id
        );
    }

    // #416: remember the Message-ID, so an incoming receipt can be
    // matched to this mail.  Only after sending: a pending row for a mail
    // that never went out would keep the receipt scan running for nothing.
    if email.request_read_receipt
        && let Err(e) = cache.record_receipt_request(&account.id, &mail.message_id)
    {
        tracing::warn!("record_receipt_request failed: {e}");
    }

    Ok(())
}

/// The keys to protect `email` with, `None` for a plain mail.
fn sending_bridge(
    account: &Account,
    cache: &Cache,
    email: &OutgoingEmail,
    passphrase: Option<&str>,
) -> Result<Option<AppCryptoBridge>, UnkaiError> {
    // What the user typed wins over the saved "Unlock automatically"
    // passphrase (#341).
    let passphrase = |saved: fn(&str, &str) -> Result<Zeroizing<String>, UnkaiError>,
                      what: &str| {
        saved(&account.id, passphrase.unwrap_or_default()).map_err(|_| {
            UnkaiError::Auth(format!(
                "{what} requested but no passphrase supplied — \
                 retry from Compose so we can prompt"
            ))
        })
    };
    let bridge = match Protection::of(email)? {
        Protection::None => return Ok(None),
        Protection::PgpEncrypted | Protection::PgpSigned => {
            let passphrase = passphrase(resolve_pgp_passphrase, "PGP send")?;
            AppCryptoBridge::for_account(account, &passphrase, cache.clone())?
        }
        Protection::SmimeSigned => {
            let passphrase = passphrase(resolve_smime_passphrase, "S/MIME signing")?;
            AppCryptoBridge::for_account_smime_send(account, Some(&passphrase), cache.clone())?
        }
        Protection::SmimeEncrypted => {
            AppCryptoBridge::for_account_smime_send(account, None, cache.clone())?
        }
    };
    Ok(Some(bridge))
}

/// Sends the copies of one mail.
trait Deliver {
    async fn send(&mut self, copy: &PlannedEnvelope) -> Result<(), UnkaiError>;
}

/// Send every copy that isn't delivered yet.
///
/// One that fails doesn't stop the others, and `done` hears about each
/// success right away.  So a retry only sends what is missing.
async fn deliver(
    mailer: &mut impl Deliver,
    copies: &[PlannedEnvelope],
    already: &[String],
    done: impl Fn(&[String]) + Send,
) -> Result<(), UnkaiError> {
    let mut delivered = already.to_vec();
    let mut failure = None;
    for copy in copies {
        let recipients = copy.recipients();
        if recipients.iter().all(|r| already.contains(r)) {
            continue;
        }
        match mailer.send(copy).await {
            Ok(()) => {
                done(&recipients);
                delivered.extend(recipients);
            }
            Err(e) => failure = failure.or(Some(e)),
        }
    }
    match failure {
        None => Ok(()),
        Some(e) if delivered.is_empty() => Err(e),
        // Editing the mail and sending it again would send it to all.
        Some(e) => Err(UnkaiError::Other(format!(
            "{e} (already delivered to {})",
            delivered.join(", ")
        ))),
    }
}

/// How an account sends mail.
struct Mailer<'a> {
    account: &'a Account,
    request_delivery_receipt: bool,
    route: Route,
}

enum Route {
    /// `None` when a failed copy has closed the connection.
    Smtp(Option<Box<SmtpClient>>),
    Jmap(Box<JmapClient>),
}

impl<'a> Mailer<'a> {
    async fn new(
        account: &'a Account,
        cache: &Cache,
        request_delivery_receipt: bool,
    ) -> Result<Self, UnkaiError> {
        let route = if BackendKind::of(account) == BackendKind::Jmap {
            Route::Jmap(Box::new(Connector::new(account, cache)?.jmap().await?))
        } else {
            Route::Smtp(Some(connect_smtp(account).await?))
        };
        Ok(Self {
            account,
            request_delivery_receipt,
            route,
        })
    }

    async fn finish(&mut self) {
        if let Route::Smtp(connection) = &mut self.route
            && let Some(smtp) = connection.take()
        {
            smtp.quit().await;
        }
    }
}

impl Deliver for Mailer<'_> {
    async fn send(&mut self, copy: &PlannedEnvelope) -> Result<(), UnkaiError> {
        match &mut self.route {
            Route::Smtp(connection) => {
                let mut smtp = match connection.take() {
                    Some(smtp) => smtp,
                    None => connect_smtp(self.account).await?,
                };
                smtp.send(copy, self.request_delivery_receipt).await?;
                *connection = Some(smtp);
                Ok(())
            }
            Route::Jmap(client) => {
                client
                    .submit(&unkai_jmap::Submission {
                        message: &copy.wire_bytes,
                        sender: &copy.sender(),
                        recipients: &copy.recipients(),
                        request_delivery_receipt: self.request_delivery_receipt,
                    })
                    .await
            }
        }
    }
}

/// Send a read receipt the way the account sends its mail (#416).
pub(crate) async fn send_receipt(
    account: &Account,
    cache: &Cache,
    reply: &unkai_smtp::MdnReply,
) -> Result<(), UnkaiError> {
    if BackendKind::of(account) == BackendKind::Jmap {
        // A JMAP account doesn't need to have an SMTP server.
        let client = Connector::new(account, cache)?.jmap().await?;
        return client
            .submit(&unkai_jmap::Submission {
                message: &unkai_smtp::build_mdn_report_bytes(reply)?,
                sender: &account.email,
                recipients: &[reply.recipient()?.to_string()],
                request_delivery_receipt: false,
            })
            .await;
    }
    let mut smtp = connect_smtp(account).await?;
    smtp.send_mdn(reply).await?;
    smtp.quit().await;
    Ok(())
}

async fn connect_smtp(account: &Account) -> Result<Box<SmtpClient>, UnkaiError> {
    let password = credentials::get_imap_password(&account.id)?;
    SmtpClient::connect(
        &account.smtp_host,
        account.smtp_port,
        &account.email,
        &password,
        &account.trusted_certs,
    )
    .await
    .map(Box::new)
}

/// Fire `outbox-updated` so the frontend re-reads the queue.
/// Best-effort — a dropped event just means the user has to wait
/// for the next sync tick to see the new state.
pub fn emit_outbox_updated(cache: &Cache, ui: &dyn UiNotifier) {
    let by_account = match cache.count_outbox_by_account() {
        Ok(m) => m,
        Err(e) => {
            tracing::warn!("count_outbox_by_account for event payload failed: {e}");
            return;
        }
    };
    let total = by_account.values().copied().sum();
    ui.outbox_updated(&OutboxUpdatedPayload { total, by_account });
}

/// Frontend-facing shape of one Outbox row (#276).  The serde
/// rename keeps the JS side reading camelCase fields without
/// the Rust side caring about the wire format.  `outgoing` is
/// the full `OutgoingEmail` re-deserialised from
/// `outgoing_json` so the frontend can hand it straight back to
/// Compose for the edit flow without parsing.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutboxRowDto {
    pub id: i64,
    pub account_id: String,
    pub from_header: String,
    pub to_display: String,
    pub subject: String,
    pub queued_at: i64,
    pub attempt_count: u32,
    pub last_attempt_at: Option<i64>,
    pub last_error: Option<String>,
    pub skip_sent_copy: bool,
    /// Full `OutgoingEmail` JSON.  The frontend parses it to show or
    /// edit the mail.
    pub outgoing_json: String,
    pub replied_to_json: Option<String>,
}

pub fn dto_from_row(row: unkai_store::OutboxRow) -> OutboxRowDto {
    OutboxRowDto {
        id: row.id,
        account_id: row.account_id,
        from_header: row.from_header,
        to_display: row.to_display,
        subject: row.subject,
        queued_at: row.queued_at,
        attempt_count: row.attempt_count,
        last_attempt_at: row.last_attempt_at,
        last_error: row.last_error,
        skip_sent_copy: row.skip_sent_copy,
        outgoing_json: row.outgoing_json,
        replied_to_json: row.replied_to_json,
    }
}

/// Per-account Outbox list (#276).  Used by the Outbox MailList
/// variant to render the queue.
pub async fn list_outbox(
    account_id: String,
    cache: &Cache,
) -> Result<Vec<OutboxRowDto>, UnkaiError> {
    let rows = cache.list_outbox(&account_id)?;
    Ok(rows.into_iter().map(dto_from_row).collect())
}

/// Outbox list across every account (#276).  Used by unified-inbox
/// mode and by anything that needs the global queue (e.g. a tray
/// "queued mail" indicator).
pub async fn list_all_outbox(cache: &Cache) -> Result<Vec<OutboxRowDto>, UnkaiError> {
    let rows = cache.list_all_outbox()?;
    Ok(rows.into_iter().map(dto_from_row).collect())
}

/// Total queued rows across every account.  Cheap aggregate
/// query — retained for callers that want the global figure
/// (tray indicators, future global badges).
pub async fn count_outbox(cache: &Cache) -> Result<u32, UnkaiError> {
    Ok(cache.count_outbox()?)
}

/// Queued-row counts grouped by `account_id` (#290).  Used as the
/// startup seed for the Sidebar's per-account "render synthetic
/// Outbox folder?" decision so a queue carried over from a prior
/// session shows up without waiting for the first `outbox-updated`
/// event.  Accounts with zero queued rows are omitted.
pub async fn count_outbox_by_account(
    cache: &Cache,
) -> Result<std::collections::HashMap<String, u32>, UnkaiError> {
    Ok(cache.count_outbox_by_account()?)
}

/// Force a drain attempt on a specific row (#276).  Used by the
/// "Retry now" button in the Outbox row UI.  Same code path the
/// background sweep uses — succeeds, fails, or no-ops if the row
/// vanished.  Doesn't block: the actual SMTP work runs on a
/// spawned task so the UI returns instantly.
pub async fn retry_outbox_entry(id: i64, ctx: &AppContext) -> Result<(), UnkaiError> {
    let spawned = ctx.clone();
    tokio::spawn(async move {
        try_drain_outbox_entry(spawned.ui.as_ref(), &spawned.cache, id).await;
    });
    Ok(())
}

/// Awaiting variant of [`retry_outbox_entry`] that threads a fresh
/// PGP passphrase forward and surfaces the precise send error inline
/// (#341).  Backs the Outbox's "Retry with passphrase" panel: a row
/// that failed to drain because the background sweep had no
/// passphrase is retried with the one the user just typed.  Unlike
/// the fire-and-forget sibling, this awaits the drain so the panel
/// can re-prompt on a `Crypto: ...` (wrong-passphrase) error without
/// racing the `outbox-updated` event back to the list.
///
/// `pgp_passphrase` may be empty — that's the auto-unlock fast path
/// where the account has [`pgp_has_unlock_automatically`] turned on
/// and `run_send_pipeline`'s precedence (caller → keychain) resolves
/// from the keychain entry.  The frontend pre-checks the toggle and
/// submits an empty string when it's on, sparing the user a prompt.
pub async fn retry_outbox_entry_with_passphrase(
    id: i64,
    pgp_passphrase: String,
    ctx: &AppContext,
) -> Result<(), UnkaiError> {
    try_drain_outbox_entry_with_passphrase(
        ctx.ui.as_ref(),
        &ctx.cache,
        id,
        Some(pgp_passphrase.as_str()),
    )
    .await
}

/// Compose has this mail open, so the background doesn't send it.  To be
/// repeated every minute or so.
pub fn hold_outbox_entry(id: i64, cache: &Cache) {
    cache.hold_outbox(id, chrono::Utc::now().timestamp());
}

/// Drop a queued row without sending (#276).  Used by the
/// "Delete" button in the Outbox row UI.  Idempotent — deleting
/// a row that's already drained is a no-op.
pub async fn delete_outbox_entry(
    id: i64,
    cache: &Cache,
    ui: &dyn UiNotifier,
) -> Result<(), UnkaiError> {
    cache.remove_outbox(&claim_outbox(cache, id)?)?;
    emit_outbox_updated(cache, ui);
    Ok(())
}

/// How long to look for the answered mail on the server.
const FIND_ORIGINAL_TIMEOUT: Duration = Duration::from_secs(30);

/// The copies of an answered mail in the cache that aren't marked yet.
/// `None` if the cache doesn't have the mail at all.
///
/// They are all in one account: `preferred`, or another one if only that
/// has the mail, because the user changed the sender.
fn cached_originals(cache: &Cache, preferred: &str, id: &str) -> Option<Vec<RepliedToRef>> {
    let copies = cache.mail_copies(id, preferred).unwrap_or_else(|e| {
        tracing::warn!("looking up the answered mail failed: {e}");
        Vec::new()
    });
    let account_id = copies.first()?.account_id.clone();
    Some(
        copies
            .into_iter()
            .filter(|copy| copy.account_id == account_id && !copy.is_answered)
            .map(|copy| RepliedToRef {
                account_id: Some(copy.account_id),
                folder: copy.folder,
                uid: copy.uid,
                kind: None,
            })
            .collect(),
    )
}

/// Look for an answered mail on the server of `account`.
async fn original_on_server(cache: &Cache, account: &Account, id: &str) -> Option<RepliedToRef> {
    let find = async {
        let folders = cache.get_folders(&account.id)?;
        let mut client = connect(account, cache).await?;
        let found = find_by_message_id(client.as_mut(), &folders, id).await;
        let _ = client.logout().await;
        found
    };
    match tokio::time::timeout(FIND_ORIGINAL_TIMEOUT, find).await {
        Ok(Ok(found)) => found.map(|(folder, uid)| RepliedToRef {
            account_id: Some(account.id.clone()),
            folder,
            uid,
            kind: None,
        }),
        Ok(Err(e)) => {
            tracing::warn!("looking for the answered mail failed: {e}");
            None
        }
        Err(_) => {
            tracing::warn!("looking for the answered mail took too long");
            None
        }
    }
}

/// The accounts whose servers may be asked for an answered mail, the most
/// likely one first: the one that had the draft and the one that sends.
/// Their servers got the Message-ID with the draft and the answer anyway.
/// Those of other accounts have no business knowing it.
fn accounts_to_ask(cache: &Cache, sender: &Account, draft_account: Option<&str>) -> Vec<Account> {
    let mut accounts = Vec::new();
    if let Some(id) = draft_account.filter(|id| *id != sender.id) {
        match load_account(cache, id) {
            Ok(account) => accounts.push(account),
            Err(e) => tracing::warn!("the account of the draft is gone: {e}"),
        }
    }
    accounts.push(sender.clone());
    accounts
}

/// Find the mail that an answer belongs to by its Message-ID.
async fn find_originals(
    cache: &Cache,
    sender: &Account,
    draft_account: Option<&str>,
    id: &str,
) -> Vec<RepliedToRef> {
    if let Some(cached) = cached_originals(cache, draft_account.unwrap_or(&sender.id), id) {
        return cached;
    }
    for account in accounts_to_ask(cache, sender, draft_account) {
        if let Some(found) = original_on_server(cache, &account, id).await {
            return vec![found];
        }
    }
    Vec::new()
}

/// Best-effort: stamp the local cache row + the server's "answered" flag
/// on the mail that `email` answers (#255).
/// Logs on failure rather than propagating — the user's mail already
/// left the building.
///
/// Compose names the mail the user clicked "Reply" on.  A reply draft from
/// the Drafts folder can't, so its original is looked up by the
/// `In-Reply-To` header.  Only now and not when the draft is opened,
/// because the original may have moved until the mail is out.
async fn mark_answered(
    ui: &dyn UiNotifier,
    cache: &Cache,
    sender: &Account,
    email: &OutgoingEmail,
    replied_to: Option<RepliedTo>,
) {
    let draft_account = match &replied_to {
        Some(RepliedTo::Draft { account_id }) => Some(account_id.as_str()),
        _ => None,
    };
    let originals = match (&replied_to, email.in_reply_to.as_deref()) {
        (Some(RepliedTo::Mail(rt)), _) => vec![rt.clone()],
        (_, Some(id)) => find_originals(cache, sender, draft_account, id).await,
        (_, None) => return,
    };
    let Some(first) = originals.first() else {
        return;
    };
    let account = match first.account_id.as_deref() {
        Some(id) if id != sender.id => match load_account(cache, id) {
            Ok(account) => account,
            Err(e) => return tracing::warn!("answered flag skipped: {e}"),
        },
        _ => sender.clone(),
    };
    for rt in &originals {
        if let Err(e) =
            cache.mark_envelope_replied(&account.id, &rt.folder, rt.uid, rt.kind.as_deref())
        {
            tracing::warn!(
                "answered-cache update failed for account '{}', folder '{}', uid {}: {e}",
                account.id,
                rt.folder,
                rt.uid
            );
        }
    }
    match connect(&account, cache).await {
        Ok(mut client) => {
            for rt in &originals {
                store_answered_flag(client.as_mut(), rt).await;
            }
            let _ = client.logout().await;
        }
        Err(e) => tracing::warn!("answered flag skipped — connect failed: {e}"),
    }
    for rt in &originals {
        emit_mail_flags_updated(ui, &account.id, &rt.folder);
    }
}

async fn store_answered_flag(client: &mut dyn MailBackend, rt: &RepliedToRef) {
    if let Err(e) = client.mark_as_answered(&rt.folder, rt.uid).await {
        tracing::warn!(
            "setting the answered flag failed for '{}' uid {}: {e}",
            rt.folder,
            rt.uid
        );
    }
}

/// Locate the account's Sent folder (via the IMAP `\Sent` attribute,
/// or a name-based fallback) and `APPEND` the raw RFC 822 bytes there.
/// Marked `\Seen` so it doesn't add to the unread badge.
pub async fn append_to_sent(
    account: &Account,
    raw: &[u8],
    cache: &Cache,
) -> Result<(), UnkaiError> {
    let sent_folder = folder_for(FolderRole::Sent, &account.id, cache);
    let Some(sent) = sent_folder else {
        return Err(UnkaiError::Other(
            "no Sent folder found in cached folder list".into(),
        ));
    };

    let mut client = connect(account, cache).await?;
    let result = client.append_message(&sent, raw, &["\\Seen"], None).await;
    let _ = client.logout().await;
    result
}

/// Payload for the "this save replaces an existing draft" flow.
/// When Compose opens an existing draft for editing, the frontend
/// hands the source UID + folder back here so `save_draft` can
/// APPEND-then-delete inside the same IMAP session — avoiding the
/// split-connection race where a separate `delete_message` call
/// would run after the APPEND and sometimes leave the original
/// behind.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftReplaceSource {
    pub folder: String,
    pub uid: u32,
}

/// What `save_draft` reports back to the caller (#292).
///
/// `folder` is the IMAP folder we APPENDed into (either the
/// `replace_source.folder` when editing, or the result of
/// `folder_for` for a fresh draft). `uid` is the new
/// server-assigned UID discovered via a `UID SEARCH HEADER
/// Message-ID` round-trip after the APPEND — `None` when the
/// search failed or returned no hits, in which case the caller
/// has to treat the next save as a fresh APPEND and accept that
/// the previous copy will remain in Drafts as a duplicate.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedDraft {
    pub folder: String,
    pub uid: Option<u32>,
}

/// Pull the `Message-ID` header value out of a raw RFC 822 message.
///
/// Thin re-export shim: the implementation moved to
/// `unkai_core::mail_util` (#440) so the MCP `create_draft` tool
/// can share it.
pub fn extract_message_id(raw: &[u8]) -> Option<String> {
    unkai_core::mail_util::extract_message_id(raw)
}

/// Save an in-progress message to the account's Drafts folder.
///
/// Mirrors `send_email` structurally (same `OutgoingEmail` input, same
/// MIME builder) but skips SMTP entirely — the point is to hand the
/// message to the server so it shows up in the Drafts mailbox across
/// devices and the user can finish / send it later.
///
/// The draft of a mail that will be encrypted is encrypted to the
/// account's own key, see [`unkai_backend::drafts::build`].
///
/// When `replace_source` is set, the save is treated as a
/// continuation of an existing draft the user opened from Drafts:
/// we APPEND the new copy into that *same folder* (not whatever
/// `folder_for` thinks Drafts is — the server might have
/// multiple drafts-like folders and we want the edit to land where
/// the user is looking) and then EXPUNGE the source UID in the
/// same session, so from the user's perspective the draft they
/// were editing is updated in place.
pub async fn save_draft(
    account_id: String,
    email: OutgoingEmail,
    replace_source: Option<DraftReplaceSource>,
    cache: &Cache,
) -> Result<SavedDraft, UnkaiError> {
    let account = load_account(cache, &account_id)?;

    BackendKind::of(&account).require(Operation::SaveDraft)?;

    let raw = unkai_backend::drafts::build(&account, &email, cache)?;
    // Pulled before APPEND so the post-APPEND SEARCH has a value
    // to match against even if some later step (e.g. the replace
    // delete) panics — `None` here just means we can't dedup the
    // next save, not that the user's draft was lost.
    let message_id = extract_message_id(&raw);

    // Prefer the source folder when replacing an existing draft so
    // APPEND and DELETE both target the folder the user actually
    // opened the draft from. Otherwise fall back to the "find the
    // account's Drafts folder" heuristic for brand-new drafts.
    let target_folder = match replace_source.as_ref() {
        Some(src) => src.folder.clone(),
        None => folder_for(FolderRole::Drafts, &account.id, cache).ok_or_else(|| {
            UnkaiError::Other("no Drafts folder found in cached folder list".into())
        })?,
    };

    // Optimistic-UI tombstone (#292 follow-up): mark the source
    // draft as pending-delete BEFORE the IMAP roundtrip so any
    // mid-flight `fetch_envelopes` (folder switch, sync tick) sees
    // the cached row already filtered out.  Without this the
    // frontend's `mergeEnvelopes` keeps the old UID alive in
    // `existing` (it preserves rows the fresh batch didn't return,
    // to support pagination) so the user briefly sees both copies
    // until the eventual sync evicts the stale one.  Mirrors the
    // pattern in `delete_message`.
    //
    // `upsert_message_pending` (not plain `mark_message_pending`)
    // because chained minimize-saves leave the source UID without
    // a corresponding cache row: the first minimize APPENDs uid N
    // but never writes the envelope into the cache, so a second
    // minimize trying to tombstone uid N as a UPDATE finds zero
    // rows and silently misses.  A concurrent `poll_folder` mid-
    // save then inserts the row from IMAP with `pending_action`
    // NULL and the draft pops back into the visible list.
    if let Some(src) = replace_source.as_ref()
        && let Err(e) = cache.upsert_message_pending(&account_id, &src.folder, src.uid, "delete")
    {
        tracing::warn!("save_draft upsert_message_pending(delete) failed: {e}");
    }

    let connector = Connector::new(&account, cache)?;
    let mut client = match connector.connect().await {
        Ok(c) => c,
        Err(e) => {
            // IMAP unreachable: un-tombstone the row so the user
            // doesn't lose sight of their existing draft while
            // we couldn't even attempt the replace.
            if let Some(src) = replace_source.as_ref()
                && let Err(c) = cache.clear_message_pending(&account_id, &src.folder, src.uid)
            {
                tracing::warn!("clear_message_pending after save_draft connect failure: {c}");
            }
            return Err(e);
        }
    };

    // `\Draft` marks the message as an unfinished draft. `\Seen`
    // keeps it out of the unread badge — there's no point notifying
    // the user about a mail they themselves just composed.
    let append_result = client
        .append_message(&target_folder, &raw, &["\\Draft", "\\Seen"], None)
        .await;

    // APPEND failure: the new copy never landed, so the old draft
    // is still authoritative — un-tombstone it so the user can
    // see (and retry from) their unchanged source.
    if append_result.is_err()
        && let Some(src) = replace_source.as_ref()
        && let Err(c) = cache.clear_message_pending(&account_id, &src.folder, src.uid)
    {
        tracing::warn!("clear_message_pending after save_draft APPEND failure: {c}");
    }

    // Only attempt the delete if the APPEND actually succeeded —
    // otherwise a flaky APPEND would have us destroy the user's
    // only remaining copy. We also want to clear the cached envelope
    // for the source UID whether the server-side delete hit an
    // existing UID or complained that the UID wasn't there (ghost
    // envelope left over from a previous expunge) — either way the
    // cached row is wrong and hanging onto it just makes the next
    // edit attempt fail the same way.
    let delete_result = if append_result.is_ok() {
        if let Some(src) = replace_source.as_ref() {
            let delete_result = client.delete_message(&src.folder, src.uid).await;
            let should_clean = should_clean_cache_for_delete(&delete_result);
            if should_clean && let Err(e) = cache.remove_envelope(&account_id, &src.folder, src.uid)
            {
                tracing::warn!("remove_envelope after save_draft replace failed: {e}");
            }
            // Real DELETE failure (not the stale-UID case the cleanup
            // heuristic absorbs): the old draft is still on the
            // server even though APPEND succeeded.  Un-tombstone so
            // the user sees it again — the new copy is also in
            // place, so the result is two visible drafts and the
            // user can manually discard whichever they want.
            if !should_clean
                && delete_result.is_err()
                && let Err(c) = cache.clear_message_pending(&account_id, &src.folder, src.uid)
            {
                tracing::warn!("clear_message_pending after save_draft DELETE failure: {c}");
            }
            match delete_result {
                Ok(()) | Err(UnkaiError::MessageGone) => Ok(()),
                Err(e) => Err(UnkaiError::Other(format!(
                    "Draft saved, but removing the previous copy (UID {}) failed: {e}",
                    src.uid
                ))),
            }
        } else {
            Ok(())
        }
    } else {
        append_result
    };

    // SEARCH the target folder for the just-APPENDed message by
    // Message-ID so the caller can pass the new UID as
    // `replace_source` on the next save (#292) — keeps Drafts
    // pruned to one copy per in-flight Compose instead of letting
    // every minimize stack a fresh duplicate. Best-effort: a
    // missing Message-ID, a server that rejects the SEARCH, or a
    // server that hasn't yet indexed the new mail all collapse
    // back to `uid: None`, and the caller treats the next save as
    // a fresh APPEND.
    let new_uid = if delete_result.is_ok() {
        match &message_id {
            Some(id) => match client.find_uid_by_message_id(&target_folder, id).await {
                Ok(uid) => uid,
                Err(e) => {
                    tracing::warn!("SEARCH after save_draft APPEND failed: {e}");
                    None
                }
            },
            None => {
                tracing::warn!(
                    "save_draft: could not extract Message-ID from raw bytes; \
                     next save will not be able to replace this copy"
                );
                None
            }
        }
    } else {
        None
    };

    let _ = client.logout().await;
    delete_result.map(|()| SavedDraft {
        folder: target_folder,
        uid: new_uid,
    })
}

/// Synchronously tombstone a Drafts row that's about to be expunged
/// by the send pipeline (#292 follow-up).
///
/// Compose's `send()` closes the modal immediately (#156's instant-
/// close UX) and bumps `refreshToken` via the parent's
/// `closeCompose`.  That bump triggers MailList's `load()` BEFORE
/// the background `runSendPipeline` reaches its
/// `invoke('delete_message')` call — so without an upfront
/// tombstone, the fresh fetch returns the source draft and
/// `mergeEnvelopes` puts it back in the visible list, where it
/// hangs around until the next sync evicts it.
///
/// Calling this from the frontend BEFORE `onclose()` plants the
/// tombstone in time: `get_cached_envelopes` filters on
/// `pending_action IS NULL`, and `upsert_envelopes_for_account`
/// doesn't include `pending_action` in its ON CONFLICT UPDATE list,
/// so a concurrent sync writing the same row preserves the
/// tombstone.  The eventual `delete_message` call still does the
/// real IMAP work and either removes the row entirely (success)
/// or clears the tombstone (real failure) — same semantics as
/// calling `delete_message` alone, just split so the cache flag
/// lands before the visible refresh.
pub async fn tombstone_draft_for_expunge(
    account_id: String,
    folder: String,
    uid: u32,
    cache: &Cache,
) -> Result<(), UnkaiError> {
    // `upsert_message_pending` (not plain `mark_message_pending`)
    // because a minimize-saved draft lives on the IMAP server
    // without a corresponding cache row — `save_draft` only
    // touches the cache on the replace path.  Without the upsert,
    // an UPDATE-only tombstone would miss those UIDs entirely
    // and the next poll would re-insert them sans `pending_action`,
    // flashing the row back into the visible list (#292 follow-up).
    cache
        .upsert_message_pending(&account_id, &folder, uid, "delete")
        .map_err(Into::into)
}

/// Permanently expunge a Drafts UID after the user sent its
/// contents (#292 follow-up).
///
/// Different from the user-facing `delete_message` command in two
/// important ways:
///
/// 1. **Skips move-to-Trash.**  `delete_message` routes "delete from
///    a non-Trash folder" through a `UID COPY` to Trash followed by
///    an EXPUNGE of the source.  That's right for a manual delete
///    (user can recover from Trash) but wrong here: the draft was
///    *consumed* by the send, depositing a duplicate in Trash
///    would just clutter the user's mailbox.  Matches the inline
///    expunge the `save_draft` replace path uses for the same
///    reason.
///
/// 2. **Keeps the tombstone on IMAP failure.**  `delete_message`
///    clears `pending_action` on real failures so the row reappears
///    on the next poll — which is correct for a delete that the
///    user can retry from the visible list, but produces the
///    "draft flicks back into Drafts after sending" symptom here:
///    the mail itself shipped, so the user expects the draft to
///    be gone whether or not the cleanup IMAP DELETE landed.  We
///    leave the tombstone in place; if the row really survived on
///    the server, a folder-wipe reconcile or a fresh poll will
///    eventually re-surface it, but the immediate post-send
///    experience is correct.
pub async fn expunge_draft_after_send(
    account_id: String,
    folder: String,
    uid: u32,
    cache: &Cache,
) -> Result<(), UnkaiError> {
    let account = load_account(cache, &account_id)?;

    BackendKind::of(&account).require(Operation::ExpungeDraft)?;

    // Tombstone the row (creating a placeholder if absent — the
    // minimize-saved UID case where the cache row doesn't exist
    // yet) so any concurrent poll keeps the row hidden across the
    // IMAP roundtrip.
    if let Err(e) = cache.upsert_message_pending(&account_id, &folder, uid, "delete") {
        tracing::warn!("expunge_draft_after_send upsert_message_pending failed: {e}");
    }

    let connector = Connector::new(&account, cache)?;
    let mut client = match connector.connect().await {
        Ok(c) => c,
        Err(e) => {
            // No tombstone clear here — see fn docs for the
            // post-send UX rationale.  The user already shipped
            // the mail; surfacing a half-deleted source draft
            // doesn't help them.
            return Err(e);
        }
    };

    let delete_result = client.delete_message(&folder, uid).await;
    let _ = client.logout().await;

    // Deliberately *not* dropping the cache row on success here
    // (#292 follow-up).  Some IMAP servers (Gmail, certain
    // Exchange variants) take a moment to propagate an EXPUNGE
    // to fresh sessions — long enough that a `poll_folder` racing
    // ahead of the propagation will re-fetch the just-deleted UID,
    // and if the row is already gone from the cache the INSERT
    // path of `upsert_envelopes_for_account` writes a fresh row
    // *without* `pending_action`, so the draft pops back into the
    // visible list.  Leaving the tombstone planted keeps the row
    // hidden across that window — the next reconcile pass in
    // `poll_folder` removes it cleanly once the server confirms
    // it's gone from `list_all_uids`.
    //
    // The stale-UID case ("isn't in folder") is also fine to
    // leave tombstoned: the row already isn't on the server, so
    // reconcile will drop it on the next poll.
    //
    // Real IMAP failure (server unreachable mid-EXPUNGE,
    // permission error, etc.) → tombstone also stays.  The
    // user already shipped the mail; surfacing a half-deleted
    // source draft would just confuse.  If the server really
    // never removed the message, a future poll's reconcile keeps
    // the row cached and tombstoned; that's a soft leak but
    // user-invisible.
    match delete_result {
        Err(UnkaiError::MessageGone) => Ok(()),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Refuses the copies for the addresses in `refuses`.
    #[derive(Default)]
    struct FakeMailer {
        refuses: Vec<&'static str>,
        sent: Vec<String>,
    }

    impl Deliver for FakeMailer {
        async fn send(&mut self, copy: &PlannedEnvelope) -> Result<(), UnkaiError> {
            let recipients = copy.recipients();
            if recipients
                .iter()
                .any(|r| self.refuses.contains(&r.as_str()))
            {
                return Err(UnkaiError::Network("connection lost".into()));
            }
            self.sent.extend(recipients);
            Ok(())
        }
    }

    fn copies(recipients: &[&str]) -> Vec<PlannedEnvelope> {
        recipients
            .iter()
            .map(|r| {
                PlannedEnvelope::new("me@example.com", &[r.to_string()], b"mail".to_vec()).unwrap()
            })
            .collect()
    }

    #[tokio::test]
    async fn a_retry_sends_only_the_copies_that_are_missing() {
        let copies = copies(&["to@example.com", "bcc1@example.com", "bcc2@example.com"]);
        let recorded = Mutex::new(Vec::new());
        let record = |r: &[String]| recorded.lock().unwrap().extend(r.to_vec());

        let mut mailer = FakeMailer {
            refuses: vec!["bcc1@example.com"],
            ..Default::default()
        };
        let err = deliver(&mut mailer, &copies, &[], record)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("already delivered to"));
        assert_eq!(mailer.sent, ["to@example.com", "bcc2@example.com"]);

        let already = recorded.lock().unwrap().clone();
        assert_eq!(already, mailer.sent);
        let mut mailer = FakeMailer::default();
        deliver(&mut mailer, &copies, &already, record)
            .await
            .unwrap();
        assert_eq!(mailer.sent, ["bcc1@example.com"]);
    }

    #[test]
    fn a_reopened_reply_draft_finds_the_mail_it_answers() {
        let cache = Cache::open_in_memory().unwrap();
        let store = |account: &str, folder: &str, uid: u32| {
            let raw = b"From: a@example.com\r\nMessage-ID: <b@x>\r\n\r\nhi\r\n";
            let id = format!("{folder}:{uid}");
            let mail = unkai_imap::parse_eml_bytes(raw, &id, account, folder).unwrap();
            cache.upsert_message(&mail).unwrap();
        };
        let find = |sender: &str, id: &str| {
            let found = cached_originals(&cache, sender, id)?;
            let place = |rt: RepliedToRef| (rt.account_id.unwrap(), rt.folder, rt.uid);
            Some(found.into_iter().map(place).collect::<Vec<_>>())
        };
        store("other", "INBOX", 5);
        let there = ("other".to_string(), "INBOX".to_string(), 5);
        // Sent from another account than the one that has the mail.
        assert_eq!(find("acc", "b@x"), Some(vec![there.clone()]));
        // The sending account comes first, the other one isn't touched.
        store("acc", "Work", 9);
        let here = ("acc".to_string(), "Work".to_string(), 9);
        assert_eq!(find("acc", "b@x"), Some(vec![here]));
        assert_eq!(find("other", "b@x"), Some(vec![there]));

        // Marked already: nothing to do, and nothing to look for either.
        cache.mark_envelope_replied("acc", "Work", 9, None).unwrap();
        assert_eq!(find("acc", "b@x"), Some(vec![]));
        assert_eq!(find("acc", "unknown@x"), None);
    }

    #[test]
    fn only_servers_that_know_the_mail_are_asked_for_it() {
        let cache = Cache::open_in_memory().unwrap();
        let account = |id: &str| -> Account {
            serde_json::from_value(serde_json::json!({
                "id": id, "display_name": "Me", "email": "me@example.com",
                "imap_host": "imap.example.com", "imap_port": 993,
                "smtp_host": "smtp.example.com", "smtp_port": 465,
            }))
            .unwrap()
        };
        for id in ["sender", "draft", "unrelated"] {
            unkai_store::account_store::add_account(&cache, account(id)).unwrap();
        }
        let ask = |draft_account| -> Vec<String> {
            accounts_to_ask(&cache, &account("sender"), draft_account)
                .into_iter()
                .map(|a| a.id)
                .collect()
        };
        assert_eq!(ask(Some("draft")), ["draft", "sender"]);
        assert_eq!(ask(Some("sender")), ["sender"]);
        assert_eq!(ask(Some("removed")), ["sender"]);
        assert_eq!(ask(None), ["sender"]);
    }

    #[test]
    fn the_outbox_remembers_what_is_answered() {
        let read = |json: &str| serde_json::from_str::<RepliedTo>(json).unwrap();
        let mail = read(r#"{"accountId":"a","folder":"INBOX","uid":5,"kind":"reply"}"#);
        assert!(matches!(&mail, RepliedTo::Mail(rt) if rt.uid == 5));
        let draft = read(r#"{"accountId":"a"}"#);
        assert_eq!(
            draft,
            RepliedTo::Draft {
                account_id: "a".into()
            }
        );
        for known in [mail, draft] {
            assert_eq!(read(&serde_json::to_string(&known).unwrap()), known);
        }

        // Queued by an older version.
        let old = read(r#"{"folder":"INBOX","uid":5,"kind":"reply"}"#);
        assert!(matches!(old, RepliedTo::Mail(rt) if rt.account_id.is_none()));
    }

    #[tokio::test]
    async fn an_error_before_any_delivery_stays_as_it_is() {
        let mut mailer = FakeMailer {
            refuses: vec!["to@example.com"],
            ..Default::default()
        };
        let err = deliver(&mut mailer, &copies(&["to@example.com"]), &[], |_| {})
            .await
            .unwrap_err();
        assert!(matches!(err, UnkaiError::Network(_)));
    }
}
