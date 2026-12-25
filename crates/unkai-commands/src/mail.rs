//! Mail retrieval, folders, flags, search, and attachments.
//!
//! Mirrors `ui/src/lib/api/mail.ts` — the largest domain by some way.

use serde::Deserialize;
use serde::Serialize;
use unkai_backend::{BackendKind, Connector, MailBackend, Operation, connect};
use unkai_core::UnkaiError;
use unkai_core::models::Account;
use unkai_core::models::Email;
use unkai_core::models::EmailEnvelope;
use unkai_core::models::Folder;
use unkai_smtp::SmtpClient;
use unkai_store::Cache;
use unkai_store::SharedCache;
use unkai_store::account_store;
use unkai_store::cache::SearchFilters;
use unkai_store::cache::SearchHit;
use unkai_store::cache::SearchScope;
use unkai_store::cache::SyncState;
use unkai_store::cache::parse_date_period;
use unkai_store::credentials;
use unkai_store::link_check;

use crate::compose::pick_sent_folder;
use crate::crypto::addresses_match;
use crate::crypto_bridge::{AppCryptoBridge, KeySource};
use crate::notify::UiNotifier;
use crate::notify::{MailFlagsUpdatedPayload, NewMailPayload};
use crate::state::AppContext;
use crate::state::{SettingsSyncNotify, SharedSettings};
use crate::support::{load_account, pick_drafts_folder, should_clean_cache_for_delete};

/// Pin (or clear) a per-folder icon override for an account.
///
/// Passing `Some(emoji)` sets the override; `None` removes it so the
/// folder falls back through the normal icon-resolution chain
/// (special-use attributes → user keyword rules → 📁). The command
/// loads the full `Account` server-side, mutates just
/// `folder_icon_overrides`, and writes back — cheaper than round-
/// tripping the whole struct through the UI, and avoids the UI
/// having to know every field on `Account` just to change one map
/// entry.
pub fn set_folder_icon(
    account_id: String,
    folder_name: String,
    icon: Option<String>,
    cache: &Cache,
    notify: &SettingsSyncNotify,
) -> Result<(), UnkaiError> {
    let mut account = load_account(cache, &account_id)?;
    match icon {
        Some(e) if !e.trim().is_empty() => {
            account
                .folder_icon_overrides
                .insert(folder_name, e.trim().to_string());
        }
        _ => {
            account.folder_icon_overrides.remove(&folder_name);
        }
    }
    account_store::update_account(cache, account)?;
    notify.0.notify_one();
    Ok(())
}

/// Fetch the newest `limit` envelopes from `folder` for the given account.
///
/// Async because the IMAP client is async (tokio task spawned by Tauri).
pub async fn fetch_envelopes(
    account_id: String,
    folder: String,
    limit: u32,
    cache: &Cache,
) -> Result<Vec<EmailEnvelope>, UnkaiError> {
    match fetch_envelopes_inner(&account_id, &folder, limit, cache).await {
        Ok(envs) => Ok(envs),
        Err(e) => {
            tracing::error!("fetch_envelopes failed: {e}");
            Err(e)
        }
    }
}

pub async fn fetch_envelopes_inner(
    account_id: &str,
    folder: &str,
    limit: u32,
    cache: &Cache,
) -> Result<Vec<EmailEnvelope>, UnkaiError> {
    let account = load_account(cache, account_id)?;
    if !BackendKind::of(&account).is_local() {
        poll_folder(&account, folder, limit, cache).await?;
    }
    // The poll helper already wrote through to the cache and updated
    // the sync bookmark; we return the newest `limit` from the cache
    // rather than just the delta, because the UI expects a full list
    // regardless of whether this was an incremental or full sync.
    // The cache read populates `thread_id` and `thread_total_count`
    // per row (#334) so the UI's conversation badge paints with the
    // right number on first frame.
    cache
        .get_envelopes(account_id, folder, limit)
        .map_err(Into::into)
}

/// One page of the mail list's infinite scroll (#194, #650).
#[derive(Debug, Clone, Serialize)]
pub struct OlderEnvelopesPage {
    /// Newest-first. Can be empty while `has_more` is true, e.g. when
    /// every message on the page was just moved or deleted locally.
    pub envelopes: Vec<EmailEnvelope>,
    /// Per-account cursor to pass back for the next page. `1` means
    /// that account has nothing older.
    pub next_before_uid: std::collections::HashMap<String, u32>,
    /// False once every account has been walked to the bottom.
    pub has_more: bool,
}

/// What one account contributes to an [`OlderEnvelopesPage`].
struct AccountOlderPage {
    account_id: String,
    envelopes: Vec<EmailEnvelope>,
    next_before_uid: u32,
}

/// Fetch one account's next older page and write it through to the
/// cache.
///
/// The rows are read back from the cache so they carry the local-only
/// state the wire doesn't know (pins, thread ids, pending moves).
async fn fetch_older_for_account(
    account: &Account,
    folder: &str,
    before_uid: u32,
    limit: u32,
    cache: &Cache,
) -> Result<AccountOlderPage, UnkaiError> {
    let account_id = &account.id;
    let kind = BackendKind::of(account);
    if before_uid <= 1 || !kind.supports(Operation::LoadOlder) {
        if before_uid > 1 {
            tracing::warn!(
                "older-mail pagination not implemented for {} account '{account_id}'",
                kind.name()
            );
        }
        return Ok(AccountOlderPage {
            account_id: account_id.clone(),
            envelopes: Vec::new(),
            next_before_uid: 1,
        });
    }

    let mut client = connect(account, cache).await?;
    let result = client
        .fetch_older_envelopes(folder, before_uid, limit)
        .await;
    let _ = client.logout().await;
    let batch = result?;

    let uids: Vec<u32> = batch.envelopes.iter().map(|e| e.uid).collect();
    let cached = cache
        .upsert_envelopes_for_account(account_id, &batch.envelopes)
        .and_then(|()| cache.get_envelopes_by_uids(account_id, folder, &uids));
    let envelopes = cached.unwrap_or_else(|e| {
        tracing::warn!("caching older envelopes failed, showing them uncached: {e}");
        let mut wire = batch.envelopes;
        for env in &mut wire {
            env.account_id = account_id.clone();
        }
        wire
    });
    Ok(AccountOlderPage {
        account_id: account_id.clone(),
        envelopes,
        next_before_uid: batch.next_before_uid,
    })
}

/// Merge per-account pages into one page of at most `limit` rows.
///
/// Each account is consumed in descending UID order, always taking the
/// account whose next message is newest. An account's cursor only
/// advances past rows that made it onto the page, so whatever the
/// limit cuts off is fetched again next time instead of being skipped.
fn merge_older_pages(pages: Vec<AccountOlderPage>, limit: u32) -> OlderEnvelopesPage {
    let mut sources: Vec<_> = pages
        .into_iter()
        .map(|mut p| {
            p.envelopes
                .sort_unstable_by_key(|e| std::cmp::Reverse(e.uid));
            (
                p.account_id,
                p.envelopes.into_iter().peekable(),
                p.next_before_uid,
            )
        })
        .collect();

    let mut envelopes = Vec::new();
    while envelopes.len() < limit as usize {
        let newest = sources
            .iter_mut()
            .filter_map(|(_, rows, _)| rows.peek().map(|e| e.date).map(|d| (d, rows)))
            .max_by_key(|(date, _)| *date);
        match newest.and_then(|(_, rows)| rows.next()) {
            Some(env) => envelopes.push(env),
            None => break,
        }
    }

    let next_before_uid: std::collections::HashMap<String, u32> = sources
        .into_iter()
        .map(|(id, mut rows, next)| {
            let cursor = rows.peek().map_or(next, |cut| cut.uid.saturating_add(1));
            (id, cursor)
        })
        .collect();
    envelopes.sort_by_key(|e| std::cmp::Reverse(e.date));
    OlderEnvelopesPage {
        envelopes,
        has_more: next_before_uid.values().any(|&uid| uid > 1),
        next_before_uid,
    }
}

/// "Load older messages": the next page below `before_uid`, used by
/// MailList's infinite scroll (#194). The regular `fetch_envelopes`
/// only walks the tail of a folder, so this is what brings in the rest.
///
/// `before_uid = None` starts from the top of the folder. JMAP isn't
/// wired here yet; those accounts report nothing older.
pub async fn fetch_older_envelopes(
    account_id: String,
    folder: String,
    before_uid: Option<u32>,
    limit: u32,
    cache: &Cache,
) -> Result<OlderEnvelopesPage, UnkaiError> {
    let account = load_account(cache, &account_id)?;
    let before_uid = before_uid.unwrap_or(u32::MAX);
    let page = fetch_older_for_account(&account, &folder, before_uid, limit, cache).await?;
    Ok(merge_older_pages(vec![page], limit))
}

/// Unified-inbox version of `fetch_older_envelopes`. Each account has
/// its own UID space, so the cursor is per account; accounts missing
/// from the map start from the top of their folder.
///
/// An account that fails keeps its cursor and is retried on the next
/// page. The call only errors when every remaining account failed.
pub async fn fetch_older_unified_envelopes(
    folder: String,
    before_uid_per_account: std::collections::HashMap<String, u32>,
    limit: u32,
    cache: &Cache,
) -> Result<OlderEnvelopesPage, UnkaiError> {
    let accounts = account_store::load_accounts(cache).unwrap_or_default();
    let mut pages = Vec::new();
    let mut any_ok = false;
    let mut last_error = None;
    for account in &accounts {
        let before_uid = before_uid_per_account
            .get(&account.id)
            .copied()
            .unwrap_or(u32::MAX);
        match fetch_older_for_account(account, &folder, before_uid, limit, cache).await {
            Ok(page) => {
                // Accounts that were already finished don't count as a
                // success, or they'd mask the ones that failed.
                any_ok |= before_uid > 1;
                pages.push(page);
            }
            Err(e) => {
                tracing::warn!(
                    "unified older fetch failed for '{}'/'{folder}': {e}",
                    account.id
                );
                pages.push(AccountOlderPage {
                    account_id: account.id.clone(),
                    envelopes: Vec::new(),
                    next_before_uid: before_uid,
                });
                last_error = Some(e);
            }
        }
    }
    match last_error {
        Some(e) if !any_ok => Err(e),
        _ => Ok(merge_older_pages(pages, limit)),
    }
}

/// Unified-inbox version of `fetch_envelopes`: polls every configured
/// account's `folder` (sequentially — keeps the SMTP/IMAP server load
/// predictable) and then returns the merged newest-`limit` view from
/// the cache. A poll failure on one account is logged and skipped so a
/// single broken account doesn't blank the unified list.
pub async fn fetch_unified_envelopes(
    folder: String,
    limit: u32,
    cache: &Cache,
) -> Result<Vec<EmailEnvelope>, UnkaiError> {
    let accounts = account_store::load_accounts(cache).unwrap_or_default();
    for account in &accounts {
        if let Err(e) = poll_folder(account, &folder, limit, cache).await {
            tracing::warn!("unified poll failed for '{}': {e}", account.id);
        }
    }
    cache
        .get_unified_envelopes(&folder, limit)
        .map_err(Into::into)
}

/// Which special-use folder the global "All …" view is aggregating.
/// IMAP folder names for these slots differ per account (English,
/// German, French, Gmail-prefixed, …) so the unified view can't just
/// query a single folder name the way the unified Inbox does — it has
/// to resolve each account's actual folder via the matching
/// `pick_*_folder` helper and aggregate the resulting per-account
/// `(account, folder)` pairs.
#[derive(Debug, Clone, Copy)]
pub enum UnifiedSpecial {
    Sent,
    Drafts,
    Junk,
    Archive,
    Trash,
}

impl UnifiedSpecial {
    pub fn parse(s: &str) -> Result<Self, UnkaiError> {
        match s {
            "sent" => Ok(Self::Sent),
            "drafts" => Ok(Self::Drafts),
            "junk" => Ok(Self::Junk),
            "archive" => Ok(Self::Archive),
            "trash" => Ok(Self::Trash),
            other => Err(UnkaiError::Other(format!(
                "unknown unified special folder '{other}' \
                 (expected 'sent', 'drafts', 'junk', 'archive', or 'trash')"
            ))),
        }
    }

    pub fn resolve(&self, account_id: &str, cache: &Cache) -> Option<String> {
        match self {
            Self::Sent => pick_sent_folder(account_id, cache),
            Self::Drafts => pick_drafts_folder(account_id, cache),
            Self::Junk => pick_junk_folder(account_id, cache),
            Self::Archive => pick_archive_folder(account_id, cache),
            Self::Trash => pick_trash_folder(account_id, cache),
        }
    }
}

/// For each account, resolve its per-account special-use folder name
/// and return `(account_id, folder)` pairs. Accounts whose Sent/Drafts
/// folder can't be picked yet (no cached folder list, server hasn't
/// labelled anything with the IMAP attribute and the name doesn't
/// match the locale hints) are silently dropped — the global view
/// then simply contributes nothing for them, which is the right
/// fallback rather than blanking the whole list with an error.
pub fn resolve_unified_special_pairs(
    accounts: &[Account],
    special: UnifiedSpecial,
    cache: &Cache,
) -> Vec<(String, String)> {
    accounts
        .iter()
        .filter_map(|account| {
            special
                .resolve(&account.id, cache)
                .map(|folder| (account.id.clone(), folder))
        })
        .collect()
}

/// Global "All Sent" / "All Drafts": same shape as
/// `fetch_unified_envelopes`, but the folder name is resolved per
/// account because Sent and Drafts don't share a canonical name across
/// IMAP servers the way INBOX does. Polls each (account, resolved)
/// pair sequentially into the cache, then returns the merged
/// newest-first view via `get_unified_envelopes_by_pairs`.
pub async fn fetch_unified_special_envelopes(
    special: String,
    limit: u32,
    cache: &Cache,
) -> Result<Vec<EmailEnvelope>, UnkaiError> {
    let kind = UnifiedSpecial::parse(&special)?;
    let accounts = account_store::load_accounts(cache).unwrap_or_default();
    let pairs = resolve_unified_special_pairs(&accounts, kind, cache);
    for (account_id, folder) in &pairs {
        // Re-locate the matching account for the poll — `pairs` only
        // carries ids so we don't have to clone heavy structs.
        if let Some(account) = accounts.iter().find(|a| a.id == *account_id)
            && let Err(e) = poll_folder(account, folder, limit, cache).await
        {
            tracing::warn!("unified special poll failed for '{account_id}'/'{folder}': {e}");
        }
    }
    cache
        .get_unified_envelopes_by_pairs(&pairs, limit)
        .map_err(Into::into)
}

/// Outcome of polling a single folder — used by both the user-facing
/// `fetch_envelopes` command and the background sync loop.
///
/// Only the "new" subset is returned: the full batch is already
/// reflected in the cache via write-through, and callers that want it
/// simply `cache.get_envelopes(...)` afterwards. On the very first
/// poll (no prior sync state) `new_envelopes` is empty by design — a
/// fresh install shouldn't fire a notification for every pre-existing
/// message.
pub struct FolderPollOutcome {
    pub new_envelopes: Vec<EmailEnvelope>,
    /// Count of cached envelope rows whose `\Seen` / `\Flagged` /
    /// `\Answered` flags drifted between polls — typically because
    /// another mail client (phone, webmail) flipped a flag and we
    /// just caught up.  Callers use this to fire the
    /// `mail-flags-updated` Tauri event so the frontend can re-read
    /// the cache without a manual refresh (#255 follow-up).
    pub flag_changes: u32,
    /// Count of cached envelope rows dropped because the server no
    /// longer has them (deleted / moved by another client, or by a
    /// server rule).  Like `flag_changes`, a non-zero count means the
    /// mail list is showing rows the cache no longer holds and must
    /// re-read it (#639).
    pub removed: u32,
}

/// #416: parse raw message bytes as an incoming read receipt and, on
/// a match, patch the tracked sent-mail request it answers.  Shared
/// for every backend — they all hand us the same wire-format
/// RFC 5322 bytes.  An untracked `Original-Message-ID`
/// (a receipt for mail sent from another client, or from before the
/// feature) is logged at debug and dropped: there is nothing local
/// it could update.
pub fn apply_mdn_report(cache: &Cache, account_id: &str, raw: &[u8]) {
    let Some(report) = unkai_imap::parse_mdn_report(raw) else {
        return;
    };
    match cache.record_receipt_disposition(
        account_id,
        &report.original_message_id,
        &report.disposition,
        report.reporter.as_deref(),
    ) {
        Ok(true) => tracing::info!(
            "Read receipt recorded for Message-ID '{}' (disposition: {})",
            report.original_message_id,
            report.disposition,
        ),
        Ok(false) => tracing::debug!(
            "Ignoring read receipt for untracked Message-ID '{}'",
            report.original_message_id,
        ),
        Err(e) => tracing::warn!("record_receipt_disposition failed: {e}"),
    }
}

/// Fetch+cache+reconcile for one (account, folder) pair.
///
/// Shared code path for interactive refreshes and background polling.
/// Steps:
/// 1. Consult the cache for prior `SyncState` (UIDVALIDITY + highest UID).
/// 2. Fetch envelopes — incrementally via `since_uid` where the backend
///    can, otherwise the newest `limit`.  "New" is always decided by
///    comparing UIDs to `prior_highest`.
/// 3. If UIDVALIDITY rotated (it never does for JMAP and archives),
///    wipe the folder cache and redo in full mode (no notifications on
///    rotation — `new_envelopes` stays empty in that branch).
/// 4. Write envelopes through to the cache.
/// 5. Update the sync bookmark to `max(prior, newest-fetched)` so an
///    empty incremental response can't accidentally rewind it.
pub async fn poll_folder(
    account: &Account,
    folder: &str,
    limit: u32,
    cache: &Cache,
) -> Result<FolderPollOutcome, UnkaiError> {
    let account_id = &account.id;
    let prior = cache.get_sync_state(account_id, folder).ok().flatten();
    let prior_highest = prior.as_ref().and_then(|s| s.highest_uid_seen);

    let kind = BackendKind::of(account);
    let mut client = connect(account, cache).await?;
    let mut batch = client.fetch_envelopes(folder, limit, prior_highest).await?;

    // UIDVALIDITY check. If the server has rotated it, every cached UID
    // for this folder now points at a different (or deleted) message —
    // wipe the folder and redo the fetch in full mode so the cache
    // reflects reality. We also mark the outcome as rotated so the
    // caller can skip any "new mail" reactions (the UIDs aren't really
    // new — they're the same messages under a new numbering).
    let uidvalidity_rotated = matches!(
        (prior.as_ref().and_then(|s| s.uidvalidity), batch.uidvalidity),
        (Some(old), Some(new)) if old != new,
    );
    if uidvalidity_rotated {
        tracing::warn!(
            "UIDVALIDITY changed for '{account_id}'/'{folder}' \
             (was {:?}, now {:?}) — wiping folder cache",
            prior.as_ref().and_then(|s| s.uidvalidity),
            batch.uidvalidity,
        );
        if let Err(e) = cache.wipe_folder(account_id, folder) {
            tracing::warn!("cache.wipe_folder failed: {e}");
        }
        batch = client.fetch_envelopes(folder, limit, None).await?;
    }

    // Reconcile the cache against the server's live UID set. Without
    // this, any UID expunged between polls (by our own delete/archive
    // paths, by another client, or by the server itself) would linger
    // as a ghost envelope forever — the incremental fetch above only
    // ever pulls UIDs *greater* than the bookmark, it never revisits
    // older ones. Ghosts used to surface as "UID isn't in folder"
    // errors when the user clicked on them from the mail list.
    //
    // `None` means we don't know, which is not the same as an empty
    // folder: then every cached row is a ghost.
    let can_reconcile = kind.supports(Operation::Reconcile);
    let server_uids = if can_reconcile {
        client
            .list_all_uids(folder)
            .await
            .inspect_err(|e| {
                tracing::warn!(
                    "list_all_uids for '{account_id}'/'{folder}' failed (skipping reconcile): {e}"
                );
            })
            .ok()
    } else {
        None
    };

    // Flag refresh on the visible window (#255 follow-up).
    // `fetch_envelopes` above only fetches UIDs strictly newer than
    // the cache bookmark, so flag flips another client made
    // (mark-read on a phone, answer from webmail, star elsewhere)
    // never round-trip into Unkai.  Cheap catch-up: one
    // `UID FETCH x,y,z (UID FLAGS)` on the same window the user
    // sees in the mail list.  Read the recent UIDs from the cache
    // *before* the upsert below — the freshly-fetched batch will
    // get its flags through the upsert path, this snapshot covers
    // everything older than the bookmark.
    let recent_cached_uids = if can_reconcile {
        cache
            .list_recent_envelope_uids(account_id, folder, limit)
            .unwrap_or_else(|e| {
                tracing::warn!("list_recent_envelope_uids failed (skipping flag refresh): {e}");
                Vec::new()
            })
    } else {
        Vec::new()
    };
    let flag_snapshots = if recent_cached_uids.is_empty() || uidvalidity_rotated {
        Vec::new()
    } else {
        match client.fetch_flags(folder, &recent_cached_uids).await {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!(
                    "fetch_flags for '{account_id}'/'{folder}' failed (skipping flag refresh): {e}"
                );
                Vec::new()
            }
        }
    };

    // #341 background-decrypt: for accounts that opted into
    // "Unlock automatically" (keychain holds a passphrase),
    // proactively decrypt any newly-arrived PGP/MIME messages
    // *during sync* so the plaintext lands in `message_bodies`
    // before the user clicks the row.  This is what powers
    // body previews / snippets and search hits on encrypted
    // threads — without it the user has to open every encrypted
    // message manually for the cache to pick up the plaintext
    // (the auto-decrypt-on-open path shipped in PR #355 only
    // fires from MailView's mount).
    //
    // Scope: new mail only.  `prior_highest` filters to UIDs
    // strictly newer than the last sync bookmark — exactly the
    // same definition `new_envelopes` uses for the new-mail
    // badge.  A UIDVALIDITY rotation collapses `prior_highest`
    // semantics (every UID is "new" under the rotated space),
    // so we skip background decrypt in that branch.  Backfill
    // of existing encrypted messages on first opt-in is a
    // follow-up — the existing on-open auto-decrypt path
    // covers it per message.
    let background_decrypted: Vec<Email> = if uidvalidity_rotated
        || !kind.supports(Operation::BackgroundBodies)
        || !credentials::has_pgp_passphrase(account_id).unwrap_or(false)
    {
        Vec::new()
    } else {
        let new_encrypted: Vec<&EmailEnvelope> = batch
            .envelopes
            .iter()
            .filter(|e| prior_highest.is_some_and(|p| e.uid > p))
            .filter(|e| e.protection.as_deref() == Some("encrypted"))
            .collect();
        if new_encrypted.is_empty() {
            Vec::new()
        } else {
            background_decrypt_new(client.as_mut(), account_id, folder, &new_encrypted, cache).await
        }
    };

    // #416: incoming read receipts.  A newly-arrived
    // `multipart/report; report-type=disposition-notification`
    // envelope is a receipt some recipient sent back — fetch its
    // body over the still-open session and patch the tracked
    // sent-mail request it answers.  Gated on the account having at
    // least one request still pending, so users who never ask for
    // receipts never pay the extra body fetches; scoped to
    // strictly-new UIDs with the same `prior_highest` /
    // rotation-skip semantics the background decrypt uses.
    if !uidvalidity_rotated
        && cache
            .has_pending_receipt_requests(account_id)
            .unwrap_or(false)
    {
        let report_uids: Vec<u32> = batch
            .envelopes
            .iter()
            .filter(|e| e.is_mdn_report)
            .filter(|e| prior_highest.is_some_and(|p| e.uid > p))
            .map(|e| e.uid)
            .collect();
        for uid in report_uids {
            match client.fetch_raw_message(folder, uid).await {
                Ok(raw) => apply_mdn_report(cache, account_id, &raw),
                Err(e) => tracing::warn!("MDN report fetch UID {uid} failed: {e}"),
            }
        }
    }

    let _ = client.logout().await;

    let mut removed = 0u32;
    if let Some(server_uids) = server_uids {
        let server_set: std::collections::HashSet<u32> = server_uids.into_iter().collect();
        match cache.list_envelope_uids(account_id, folder) {
            Ok(cached_uids) => {
                for uid in cached_uids {
                    if !server_set.contains(&uid) {
                        match cache.remove_envelope(account_id, folder, uid) {
                            Ok(true) => removed += 1,
                            Ok(false) => {}
                            Err(e) => tracing::warn!(
                                "remove_envelope (reconcile) for UID {uid} failed: {e}"
                            ),
                        }
                    }
                }
                if removed > 0 {
                    tracing::info!(
                        "Reconciled '{account_id}'/'{folder}': dropped {removed} ghost UID(s)"
                    );
                }
            }
            Err(e) => tracing::warn!("list_envelope_uids failed: {e}"),
        }
    }

    if let Err(e) = cache.upsert_envelopes_for_account(account_id, &batch.envelopes) {
        tracing::warn!("cache.upsert_envelopes failed: {e}");
    }

    // #341 background-decrypt: write the just-decrypted bodies
    // through *after* the envelope upsert so the body row's
    // ON-CONFLICT-DO-UPDATE doesn't fight whatever the envelope
    // upsert just wrote.  Per-row failure is logged but doesn't
    // unwind the poll — the user can still open the message
    // manually and the existing on-open path will fill the cache.
    if !background_decrypted.is_empty() {
        tracing::info!(
            "background-decrypted {} encrypted message(s) for '{account_id}'/'{folder}'",
            background_decrypted.len()
        );
        for email in &background_decrypted {
            if let Err(e) = cache.upsert_message(email) {
                tracing::warn!(
                    "background-decrypt cache.upsert_message ({}) failed: {e}",
                    email.id
                );
            }
        }
    }

    let new_envelopes: Vec<EmailEnvelope> = if uidvalidity_rotated {
        Vec::new()
    } else {
        batch
            .envelopes
            .iter()
            .filter(|e| prior_highest.is_some_and(|p| e.uid > p))
            .cloned()
            .collect()
    };

    // Bump the folder badge by the count of newly-arrived unread
    // envelopes so the sidebar reflects new mail without a `STATUS`
    // round trip. After a UIDVALIDITY rotation
    // `new_envelopes` is empty so `delta` is 0 and this is a no-op.
    let new_unread = new_envelopes.iter().filter(|e| !e.is_read).count() as i64;
    if let Err(e) = cache.bump_folder_unread(account_id, folder, new_unread) {
        tracing::warn!("cache.bump_folder_unread failed: {e}");
    }

    let new_highest = batch
        .envelopes
        .iter()
        .map(|e| e.uid)
        .max()
        .into_iter()
        .chain(prior_highest)
        .max();
    let state = SyncState {
        uidvalidity: batch.uidvalidity,
        highest_uid_seen: new_highest,
        last_synced_at: Some(chrono::Utc::now()),
    };
    if let Err(e) = cache.set_sync_state(account_id, folder, &state) {
        tracing::warn!("cache.set_sync_state failed: {e}");
    }

    // Apply the flag snapshot we collected before logout.  Done
    // here (after the envelope upsert) so a UID that was both new
    // *and* re-flagged won't be flickered between the two writes —
    // the upsert lands its envelope-derived flags first, the
    // reconcile then runs against everything else.  `replied_kind`
    // is preserved by `reconcile_envelope_flags` (Unkai-only
    // metadata that IMAP can't carry).
    let flag_changes = if flag_snapshots.is_empty() {
        0
    } else {
        let tuples: Vec<(u32, bool, bool, bool)> = flag_snapshots
            .iter()
            .map(|s| (s.uid, s.is_read, s.is_starred, s.is_answered))
            .collect();
        cache
            .reconcile_envelope_flags(account_id, folder, &tuples)
            .unwrap_or_else(|e| {
                tracing::warn!("reconcile_envelope_flags failed: {e}");
                0
            })
    };
    if flag_changes > 0 {
        tracing::info!("Reconciled {flag_changes} flag change(s) for '{account_id}'/'{folder}'");
    }

    Ok(FolderPollOutcome {
        new_envelopes,
        flag_changes,
        removed,
    })
}

/// Fetch a full message (headers + body) by folder + UID.
///
/// When the inner call returns `MessageGone` — meaning the server has
/// no message under this UID anymore (deleted/moved/expunged by
/// another client, or UIDVALIDITY reset) — we evict the dead envelope
/// from the local cache and fire `mail-flags-updated` so MailList
/// drops the stale row.  The error still propagates to the frontend
/// so MailView can route it through its existing `onmessageremoved`
/// auto-advance flow.
///
/// `keys` is the cache with the senders' public keys: the profile's main
/// one, also when `cache` is an archive's.
pub async fn fetch_message(
    ui: &dyn UiNotifier,
    account_id: String,
    folder: String,
    uid: u32,
    cache: &Cache,
    keys: &Cache,
) -> Result<Email, UnkaiError> {
    match fetch_message_inner(&account_id, &folder, uid, cache, keys).await {
        Ok(email) => Ok(email),
        Err(UnkaiError::MessageGone) => {
            tracing::info!(
                "fetch_message: UID {uid} in '{account_id}'/'{folder}' is gone on the server; \
                 evicting cached envelope"
            );
            if let Err(e) = cache.remove_envelope(&account_id, &folder, uid) {
                tracing::warn!("remove_envelope after MessageGone failed: {e}");
            }
            emit_mail_flags_updated(ui, &account_id, &folder);
            Err(UnkaiError::MessageGone)
        }
        Err(e) => {
            tracing::error!("fetch_message failed: {e}");
            Err(e)
        }
    }
}

/// Resolve an incoming read-receipt request (#416): either send the
/// RFC 8098 `message/disposition-notification` reply, or record that
/// the user declined.  Called by MailView's receipt banner (Ask
/// mode) and fired automatically on message open under the Always
/// policy (`automatic: true`, which the receipt reports as
/// `automatic-action` so the sender knows a policy, not the reader,
/// confirmed).
///
/// The receipt goes out via SMTP with a null reverse-path regardless
/// of the account's retrieval protocol — JMAP's structured
/// submission object can't express the `multipart/report` shape, and
/// every account carries SMTP submission settings.
///
/// `mdn_handled` is stamped only after the send succeeded, so a
/// failed send leaves the banner up for a retry.
pub async fn respond_mdn_request(
    account_id: String,
    folder: String,
    uid: u32,
    decline: bool,
    automatic: bool,
    cache: &Cache,
) -> Result<(), UnkaiError> {
    if decline {
        cache.set_mdn_handled(&account_id, &folder, uid, "declined")?;
        return Ok(());
    }

    let account = load_account(cache, &account_id)?;
    // The banner only renders on an open message, so the body (and
    // with it the parsed request header) is always cached by now.
    let email = cache
        .get_message(&account_id, &folder, uid)?
        .ok_or_else(|| {
            UnkaiError::Other("Message is not cached — open it before sending a receipt".into())
        })?;
    let to = email
        .mdn_requested_to
        .clone()
        .ok_or_else(|| UnkaiError::Protocol("Message did not request a read receipt".into()))?;

    let from = if account.display_name.is_empty() {
        account.email.clone()
    } else {
        format!("{} <{}>", account.display_name, account.email)
    };
    let reply = unkai_smtp::MdnReply {
        from,
        to,
        original_message_id: email.message_id.clone(),
        original_subject: email.subject.clone(),
        automatic,
    };

    let password = credentials::get_imap_password(&account_id)?;
    let mut smtp = SmtpClient::connect(
        &account.smtp_host,
        account.smtp_port,
        &account.email,
        &password,
        &account.trusted_certs,
    )
    .await?;
    smtp.send_mdn(&reply).await?;
    smtp.quit().await;

    cache.set_mdn_handled(&account_id, &folder, uid, "sent")?;
    Ok(())
}

/// Receipt-tracking state for one sent mail (#416), by Message-ID.
/// `None` = this mail never asked for a receipt, so MailView renders
/// no chip.  A row with `disposition: null` renders as "requested,
/// nothing back yet"; `"displayed"` as read.
pub async fn get_receipt_status(
    account_id: String,
    message_id: String,
    cache: &Cache,
) -> Result<Option<unkai_store::SentReceiptStatus>, UnkaiError> {
    cache
        .get_receipt_status(&account_id, &message_id)
        .map_err(Into::into)
}

pub async fn fetch_message_inner(
    account_id: &str,
    folder: &str,
    uid: u32,
    cache: &Cache,
    keys: &Cache,
) -> Result<Email, UnkaiError> {
    let account = load_account(cache, account_id)?;

    let mut client = connect(&account, cache).await?;
    let (mut email, raw) = client
        .fetch_message_with_raw(folder, uid, account_id)
        .await?;
    let _ = client.logout().await;
    if email.protection.as_deref() == Some("signed")
        && let Some(raw) = raw
    {
        verify_signature(&mut email, &raw, keys);
    }

    // #414/#415/#416: pin + priority-override + reminder +
    // receipt-handled are local-only cache state the wire fetch can't
    // know — overlay from the cached envelope row so MailView
    // reflects them even on a fresh network fetch.  (The upsert
    // below leaves those columns alone either way.)
    if let Ok(Some((is_pinned, priority_override, reminder_at, mdn_handled))) =
        cache.envelope_local_state(account_id, folder, uid)
    {
        email.is_pinned = is_pinned;
        email.priority_override = priority_override;
        email.reminder_at = reminder_at;
        email.mdn_handled = mdn_handled;
    }

    // #416: a receipt request pointing back at the reading account's
    // own address is meaningless (our own sent copy, or a
    // self-addressed mail) — suppress it so the reading pane never
    // offers to send a receipt to ourselves.
    if email
        .mdn_requested_to
        .as_deref()
        .is_some_and(|dnt| addresses_match(dnt, &account.email))
    {
        email.mdn_requested_to = None;
    }

    // Single transactional write-through: envelope + body together so the
    // two can never drift on a partial failure.
    if let Err(e) = cache.upsert_message(&email) {
        tracing::warn!("cache.upsert_message failed: {e}");
    }

    Ok(email)
}

/// Check a signed message's signature and stamp the result onto
/// `email` (#644), so the reading pane and the mail-list badge can tell
/// "signed" apart from "signed, and the signature checks out".
///
/// Runs on every open of a signed message.  It needs no passphrase:
/// [`AppCryptoBridge::verify_only`] uses the sender's cached public key
/// or certificate, never the user's own private key.  The status is
/// written to the cache with the rest of the message, so later opens
/// and the mail list read it back without verifying again.
///
/// When verification can't run (a malformed signature),
/// `signature_status` stays `None` and the UI keeps its neutral
/// "signed" chip.
///
/// Opaque-signed S/MIME mail also gets its body and attachments here,
/// because they are wrapped inside the signature (#658).
fn verify_signature(email: &mut Email, raw: &[u8], keys: &Cache) {
    let bridge = AppCryptoBridge::verify_only(keys.clone());
    if unkai_imap::is_opaque_signed(raw) {
        match unkai_imap::parse_eml_bytes_with_crypto(
            raw,
            &email.id,
            &email.account_id,
            &email.folder,
            Some(&bridge),
        ) {
            Ok(opened) => {
                *email = Email {
                    is_read: email.is_read,
                    is_starred: email.is_starred,
                    ..opened
                };
            }
            Err(e) => tracing::warn!("opening a signed message failed: {e}"),
        }
        return;
    }
    if let Some(outcome) = unkai_imap::verify_signed_message(raw, &bridge, &email.from) {
        email.signature_status = Some(outcome.status);
        email.signer_fingerprint = outcome.signer_fingerprint;
    }
}

/// #341 background-decrypt: walk the just-detected new
/// PGP/MIME-encrypted envelopes and produce one decrypted [`Email`]
/// per UID we could successfully unlock.
///
/// Shares the live `client` with the surrounding `poll_folder`
/// (folder already SELECTed, body fetches go down the same TCP
/// session) so the only extra IMAP cost is `n` × `UID FETCH
/// BODY.PEEK[]` for the encrypted UIDs.  Build the
/// [`AppCryptoBridge`] once per call: rpgp's `SignedSecretKey`
/// owns the unlocked private material and we don't want to pay the
/// keychain + parse cost per message.
///
/// Failure surfaces are deliberately split:
///   - Passphrase resolution or bridge construction failure (the
///     keychain entry is corrupt, or the stored private key won't
///     parse with that passphrase) — one warning, skip every UID.
///     Re-trying per message would just repeat the same failure.
///   - Per-UID fetch or decrypt failure — one warning per UID, keep
///     going.  A single recipient-mismatched or corrupted ciphertext
///     shouldn't block the rest of the batch.
///
/// The returned [`Email`]s carry the `is_read` / `is_starred` flags
/// from their matching envelope row so the subsequent
/// `cache.upsert_message` write doesn't reset them — same overlay
/// `decrypt_message` does on its on-demand path.
pub async fn background_decrypt_new(
    client: &mut dyn MailBackend,
    account_id: &str,
    folder: &str,
    new_encrypted: &[&EmailEnvelope],
    cache: &Cache,
) -> Vec<Email> {
    // The background path has no user to prompt, so it relies entirely
    // on the per-account "Unlock automatically" keychain passphrases.
    // We build a receive bridge with an empty supplied passphrase
    // (forcing the keychain fallback for both stacks) and bail only when
    // *neither* a PGP key nor an S/MIME identity could be unlocked —
    // there's nothing to decrypt with, so the per-message fetch loop
    // would just churn.
    let keys = match KeySource::new(account_id, cache) {
        Ok(keys) => keys,
        Err(e) => {
            tracing::warn!("background-decrypt: no keys for '{account_id}': {e}");
            return Vec::new();
        }
    };
    let bridge = AppCryptoBridge::for_receive(&keys, "");
    if !bridge.can_decrypt() {
        tracing::debug!(
            "background-decrypt: no auto-unlockable PGP or S/MIME identity for '{account_id}'; \
             skipping (messages stay marked encrypted for on-demand decrypt)"
        );
        return Vec::new();
    }

    let mut out = Vec::with_capacity(new_encrypted.len());
    for env in new_encrypted {
        let uid = env.uid;
        let raw = match client.fetch_raw_message(folder, uid).await {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!(
                    "background-decrypt: fetch_raw_message UID {uid} in \
                     '{account_id}'/'{folder}' failed: {e}"
                );
                continue;
            }
        };
        let id = format!("{folder}:{uid}");
        match unkai_imap::parse_eml_bytes_with_crypto(&raw, &id, account_id, folder, Some(&bridge))
        {
            Ok(mut email) => {
                // Overlay IMAP flags from the matching envelope so the
                // cache write below doesn't reset them — same overlay
                // `decrypt_message` does on the user-clicked path.
                email.is_read = env.is_read;
                email.is_starred = env.is_starred;
                // #341 ciphertext cache — stash the raw bytes so a
                // later user-driven Decrypt click / encrypted
                // attachment download for this UID skips the IMAP
                // round-trip.  Best-effort: a failed put just
                // leaves the on-demand path to fetch fresh on its
                // first run.  Guarded on the post-decrypt
                // `protection` label so we don't store bytes for
                // anything the parser didn't actually treat as a
                // PGP/MIME envelope.
                if matches!(
                    email.protection.as_deref(),
                    Some("encrypted" | "signed-and-encrypted")
                ) && let Err(e) = cache.put_encrypted_raw_eml(account_id, folder, uid, &raw)
                {
                    tracing::debug!(
                        "background-decrypt: put_encrypted_raw_eml UID {uid} \
                             in '{account_id}'/'{folder}' failed: {e}"
                    );
                }
                out.push(email);
            }
            Err(e) => {
                tracing::warn!(
                    "background-decrypt: parse-with-crypto UID {uid} in \
                     '{account_id}'/'{folder}' failed: {e}"
                );
            }
        }
    }
    out
}

/// Download the decoded bytes of a single attachment on a message.
///
/// The UI renders attachment metadata from the (cached or freshly
/// fetched) `Email.attachments` list, but the bytes are never shipped
/// inline — a user with a 20 MB PDF on a message would otherwise pay
/// that cost every time they open the mail. Instead the UI calls this
/// command only when the user actually clicks "Download" or
/// "Save to Nextcloud".
///
/// Re-FETCHes the raw message body (PEEK, so unread stays unread) and
/// extracts the attachment at `part_id`.  Backends that can't do this
/// yet (JMAP) return an explicit error instead of empty bytes.
pub async fn download_email_attachment(
    account_id: String,
    folder: String,
    uid: u32,
    part_id: u32,
    cache: &Cache,
) -> Result<Vec<u8>, UnkaiError> {
    let account = load_account(cache, &account_id)?;
    BackendKind::of(&account).require(Operation::FetchAttachment)?;
    // The attachments of opaque-signed S/MIME mail are inside its
    // signature, which the backends don't look into.
    let signed = cache
        .get_message(&account_id, &folder, uid)?
        .is_some_and(|m| m.protection.as_deref() == Some("signed"));
    let mut client = connect(&account, cache).await?;
    let data = if signed {
        let raw = client.fetch_raw_message(&folder, uid).await?;
        let bridge = AppCryptoBridge::verify_only(cache.clone());
        match unkai_imap::extract_decrypted_attachment(&raw, &bridge, part_id)? {
            Some((_meta, data)) => data,
            None => unkai_imap::attachment(&raw, part_id)?,
        }
    } else {
        client.fetch_attachment(&folder, uid, part_id).await?
    };
    let _ = client.logout().await;
    Ok(data)
}

// ── Inline body images (#471) ────────────────────────────────

/// One `cid:`-referenceable image part, ready for the renderer to
/// turn into a Blob URL and drop into the body's `<img src>`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InlineImageView {
    pub part_id: u32,
    /// RFC 2392 Content-ID without angle brackets, when the part
    /// carried one.  The renderer matches `cid:` sources against this
    /// first and falls back to `filename`.
    pub content_id: Option<String>,
    pub filename: String,
    pub mime: String,
    /// Base64-encoded image bytes.  Same reasoning as
    /// `AttachmentPreviewView`: Tauri's JSON serializer would turn a
    /// `Vec<u8>` into a `[123, 45, …]` number array (~3× the raw
    /// size) where base64 costs ~1.33×.
    pub base64: String,
}

/// Shared marshalling for both inline-image commands.
pub fn inline_image_views(images: Vec<unkai_imap::InlineImage>) -> Vec<InlineImageView> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    images
        .into_iter()
        .map(|i| InlineImageView {
            part_id: i.part_id,
            content_id: i.content_id,
            filename: i.filename,
            mime: i.content_type,
            base64: STANDARD.encode(i.bytes),
        })
        .collect()
}

/// Fetch every image part an HTML body can reference by `cid:` for
/// one message, in a single server round-trip (#471).
///
/// The reading pane needs the actual bytes before it can render
/// `<img src="cid:logo@example">` — a `cid:` URL means nothing to the
/// webview.  Doing that through `download_email_attachment` would
/// cost one IMAP connection and one full-message FETCH *per image*,
/// so this command pulls the raw message once and lets
/// `collect_inline_images` walk it.
///
/// `pgp_passphrase` is `Some` only when the open message is
/// encrypted; it routes the extraction through the same decrypt
/// bridge (and the same cached-ciphertext shortcut) that
/// `download_decrypted_attachment` uses, because an encrypted
/// message's inline images live inside the ciphertext. An empty
/// string is a valid value — it means "resolve the passphrase from
/// the keychain", the account's "Unlock automatically" path.
///
/// Returns an empty list rather than an error when the message has
/// nothing inline: the renderer treats this as best-effort
/// decoration and must never surface a scary banner because a
/// newsletter's logo could not be fetched.
pub async fn fetch_inline_images(
    account_id: String,
    folder: String,
    uid: u32,
    pgp_passphrase: Option<String>,
    cache: &Cache,
    keys: &KeySource,
) -> Result<Vec<InlineImageView>, UnkaiError> {
    let account = load_account(cache, &account_id)?;

    // Encrypted message: build the receive bridge up front so both
    // the cached-ciphertext shortcut and the network path below can
    // use it.  `None` here means the message is plaintext.
    let bridge = pgp_passphrase
        .as_ref()
        .map(|pass| AppCryptoBridge::for_receive(keys, pass));

    // #341 ciphertext cache — reading the body of an encrypted
    // message already populated it, so the common case (open mail →
    // decrypt → images render) costs no network at all.
    if let Some(b) = &bridge
        && let Ok(Some(raw)) = cache.get_encrypted_raw_eml(&account_id, &folder, uid)
    {
        match unkai_imap::extract_decrypted_inline_images(&raw, b) {
            Ok(Some(images)) => return Ok(inline_image_views(images)),
            // Cached bytes turned out not to be an encrypted
            // envelope after all — fall through and re-fetch
            // rather than trusting a stale row.
            Ok(None) => {}
            Err(e) => {
                tracing::warn!(
                    "fetch_inline_images: cached ciphertext for \
                     {account_id}/{folder}/{uid} failed ({e}); refetching from server"
                );
            }
        }
    }

    // One raw fetch covers every inline part.  Both stacks can hand
    // back the full `.eml`, so unlike `download_email_attachment`
    // this path works on JMAP accounts too.
    let mut client = connect(&account, cache).await?;
    let raw = client.fetch_raw_message(&folder, uid).await?;
    let _ = client.logout().await;

    // An `Ok(None)` here means the message isn't an encrypted
    // envelope after all (e.g. a clear-signed one the UI flags as
    // protected) — its parts are readable as-is, so fall through to
    // the plain walk below.
    if let Some(b) = &bridge
        && let Some(images) = unkai_imap::extract_decrypted_inline_images(&raw, b)?
    {
        // Best-effort cache write, same as the attachment path: a
        // failure just means the next open pays the network cost
        // again.
        if !BackendKind::of(&account).is_local()
            && let Err(e) = cache.put_encrypted_raw_eml(&account_id, &folder, uid, &raw)
        {
            tracing::debug!("put_encrypted_raw_eml after inline-image fetch failed: {e}");
        }
        return Ok(inline_image_views(images));
    }

    if unkai_imap::is_opaque_signed(&raw) {
        let bridge = AppCryptoBridge::verify_only(cache.clone());
        let images = unkai_imap::extract_decrypted_inline_images(&raw, &bridge)?;
        return Ok(inline_image_views(images.unwrap_or_default()));
    }

    Ok(inline_image_views(unkai_imap::collect_inline_images(&raw)?))
}

// ── Attachment preview cache (#157) ──────────────────────────
//
// Persists frontend-generated thumbnails alongside the cached
// message body so MailView re-renders without re-fetching the
// full attachment bytes.  See unkai-store/src/cache/mod.rs
// for the schema and helpers.

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentPreviewView {
    pub part_id: u32,
    pub mime: String,
    /// Base64-encoded thumbnail bytes — the frontend pipes these
    /// straight into a `data:` URL without going through a Blob.
    pub base64: String,
}

/// Record a rendered thumbnail for one attachment.  Frontend
/// calls this once per attachment after AttachmentThumb extracts
/// or downsamples the preview; subsequent opens of the same
/// message read all of them back in a single query via
/// `get_attachment_previews`.
///
/// Bytes arrive base64-encoded — Tauri's default JSON serializer
/// turns a `Vec<u8>` into a `[123, 45, ...]` number array on the
/// wire, which is roughly 3× the raw size.  A base64 string is
/// ≈1.33× and decodes server-side in microseconds.
pub fn put_attachment_preview(
    account_id: String,
    folder: String,
    uid: u32,
    part_id: u32,
    mime: String,
    base64: String,
    cache: &Cache,
) -> Result<(), UnkaiError> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let bytes = STANDARD
        .decode(base64.as_bytes())
        .map_err(|e| UnkaiError::Other(format!("attachment preview base64 decode: {e}")))?;
    cache
        .put_attachment_preview(&account_id, &folder, uid, part_id, &mime, &bytes)
        .map_err(UnkaiError::from)
}

/// Bulk-fetch every stored thumbnail for a message.  MailView
/// invokes this once when the email mounts and seeds the
/// in-memory thumb cache so no subsequent `<AttachmentThumb>`
/// has to fetch bytes or run extraction.
pub fn get_attachment_previews(
    account_id: String,
    folder: String,
    uid: u32,
    cache: &Cache,
) -> Result<Vec<AttachmentPreviewView>, UnkaiError> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let rows = cache
        .get_attachment_previews_for_message(&account_id, &folder, uid)
        .map_err(UnkaiError::from)?;
    Ok(rows
        .into_iter()
        .map(|r| AttachmentPreviewView {
            part_id: r.part_id,
            mime: r.mime,
            base64: STANDARD.encode(r.bytes),
        })
        .collect())
}

/// Mark a message as read on the server and in the local cache.
///
/// Cache first so the UI sees the change immediately; then the network
/// call propagates the `\Seen` flag to the IMAP server. If the server
/// call fails, we surface the error — but the cache is already updated,
/// which is an acceptable divergence (the next sync will reconcile it).
pub async fn mark_as_read(
    account_id: String,
    folder: String,
    uid: u32,
    cache: &Cache,
    ui: &dyn UiNotifier,
) -> Result<(), UnkaiError> {
    set_message_read(account_id, folder, uid, true, cache, ui).await
}

/// Toggle the read state of a single message. Generalises
/// `mark_as_read` so the UI can also mark messages as *unread*
/// (the explicit "Mark as unread" affordance — toolbar button and
/// MailList right-click menu).
pub async fn set_message_read(
    account_id: String,
    folder: String,
    uid: u32,
    read: bool,
    cache: &Cache,
    ui: &dyn UiNotifier,
) -> Result<(), UnkaiError> {
    // Optimistic cache update — instant UI feedback. Both the
    // `mark_envelope_*` helpers also adjust `folders.unread_count`
    // so the sidebar badge moves with the change.
    let cache_result = if read {
        cache.mark_envelope_read(&account_id, &folder, uid)
    } else {
        cache.mark_envelope_unread(&account_id, &folder, uid)
    };
    if let Err(e) = cache_result {
        tracing::warn!("cache flag update failed: {e}");
    }

    // The user's mental model is "I clicked it, the counter moved"
    // — a 5-minute sync wait would feel broken.
    refresh_badge_after(&account_id, &folder, cache, ui);

    let account = load_account(cache, &account_id)?;
    let mut client = connect(&account, cache).await?;
    let result = client.set_read(&folder, uid, read).await;
    let _ = client.logout().await;
    result
}

/// Toggle the flag state of a message (#414) — the mail-triage
/// "mark this as important / needs attention" gesture.
///
/// Same shape as [`set_message_read`]: optimistic cache write first
/// so the UI flips instantly, then the server round-trip propagates
/// IMAP `\Flagged` / JMAP `$flagged`.  The flag is the one state of
/// the #414 trio that DOES sync to the server, so other clients see
/// it; if the network call fails, the next flag-refresh reconcile
/// pass pulls the cache back in line with the server.
pub async fn set_message_flagged(
    account_id: String,
    folder: String,
    uid: u32,
    flagged: bool,
    cache: &Cache,
) -> Result<(), UnkaiError> {
    if let Err(e) = cache.mark_envelope_starred(&account_id, &folder, uid, flagged) {
        tracing::warn!("cache flag update failed: {e}");
    }

    let account = load_account(cache, &account_id)?;
    let mut client = connect(&account, cache).await?;
    let result = client.set_flagged(&folder, uid, flagged).await;
    let _ = client.logout().await;
    result
}

/// Toggle the local-only pin state of a message (#414).  Pinned
/// messages sort above everything else in the mail list.  No server
/// half — pins have no IMAP/JMAP equivalent, so the cache write IS
/// the whole operation and this command never touches the network.
pub async fn set_message_pinned(
    account_id: String,
    folder: String,
    uid: u32,
    pinned: bool,
    cache: &Cache,
) -> Result<(), UnkaiError> {
    cache
        .mark_envelope_pinned(&account_id, &folder, uid, pinned)
        .map_err(|e| UnkaiError::Other(format!("cache pin update failed: {e}")))
}

/// Set or clear the user's priority override on a message (#414).
/// `priority` is `"high"` / `"normal"` / `"low"`, or `None` to drop
/// the override and fall back to the sender-declared header value.
/// Local-only, like the pin.
pub async fn set_message_priority(
    account_id: String,
    folder: String,
    uid: u32,
    priority: Option<String>,
    cache: &Cache,
) -> Result<(), UnkaiError> {
    // Validate here rather than trusting the IPC payload — the value
    // lands in a column the list UI renders from directly.
    if let Some(p) = priority.as_deref()
        && !matches!(p, "high" | "normal" | "low")
    {
        return Err(UnkaiError::Other(format!("invalid priority '{p}'")));
    }
    cache
        .set_envelope_priority(&account_id, &folder, uid, priority.as_deref())
        .map_err(|e| UnkaiError::Other(format!("cache priority update failed: {e}")))
}

/// Set or clear a per-message reminder (#415).  `remind_at` is
/// unix-epoch seconds at which the reminder should fire, or `None`
/// to remove a pending reminder.  Local-only like the pin — the
/// cache write IS the whole operation; the background scanner
/// (`check_message_reminders_inner`) picks the row up once its
/// time elapses, and the DB persistence is what lets a reminder
/// survive an app restart.
pub async fn set_message_reminder(
    account_id: String,
    folder: String,
    uid: u32,
    remind_at: Option<i64>,
    cache: &Cache,
) -> Result<(), UnkaiError> {
    // The reminder loop only looks at the main cache, so one set on an
    // archived mail would never fire.
    if unkai_core::archive_id::is_archive(&account_id) {
        return Err(UnkaiError::Other(
            "Reminders aren't possible in an archive".into(),
        ));
    }
    cache
        .set_message_reminder(&account_id, &folder, uid, remind_at)
        .map_err(|e| UnkaiError::Other(format!("cache reminder update failed: {e}")))
}

/// Remove a message from a folder.
///
/// UX shape matches every major mail client: a first "Delete" press
/// moves the message to Trash (reversible), a second press (from
/// Trash itself, or from any folder on accounts without a Trash
/// folder) permanently expunges it.
///
/// Entry points:
///   - MailView "Delete" button → here.
///   - `save_draft` replace flow → bypasses this command and calls
///     the low-level `ImapClient::delete_message` directly, because
///     "replace this draft with a new version" is update-in-place
///     and shouldn't litter Trash with editing history.
pub async fn delete_message(
    account_id: String,
    folder: String,
    uid: u32,
    cache: &Cache,
    ui: &dyn UiNotifier,
) -> Result<(), UnkaiError> {
    let account = load_account(cache, &account_id)?;

    let kind = BackendKind::of(&account);
    kind.require(Operation::Delete)?;

    // Decide move-to-Trash vs permanent. Already-in-Trash comparison
    // is case-insensitive because the folder name the frontend hands
    // us is the server-reported name but mail servers don't
    // guarantee case stability across listings.
    //
    // In an archive deleting is always permanent, and the UI says so.
    // Its trash folder is part of the archived mail, not a bin.
    let trash = if kind.is_local() {
        None
    } else {
        pick_trash_folder(&account.id, cache)
    };
    let destination = match trash.as_deref() {
        Some(trash) if !folder.eq_ignore_ascii_case(trash) => Some(trash.to_string()),
        _ => None,
    };

    let connector = Connector::new(&account, cache)?;

    // Optimistic-UI tombstone (#174): mark the cache row as
    // pending-delete BEFORE the IMAP roundtrip so a folder-switch
    // mid-flight doesn't resurrect the row.  The mark survives an
    // app crash too; the next launch's reconciler will drop the
    // row if the server confirmed the delete, or a manual refresh
    // from the lock screen / menu will re-run the IMAP path.
    if let Err(e) = cache.mark_message_pending(&account_id, &folder, uid, "delete") {
        tracing::warn!("mark_message_pending(delete) failed: {e}");
    }

    let mut client = match connector.connect().await {
        Ok(c) => c,
        Err(e) => {
            // IMAP wasn't reachable at all — un-tombstone the row
            // so the next folder pull restores it.
            if let Err(c) = cache.clear_message_pending(&account_id, &folder, uid) {
                tracing::warn!("clear_message_pending after connect failure: {c}");
            }
            return Err(e);
        }
    };
    let result = match destination.as_deref() {
        Some(trash) => client.move_message(&folder, uid, trash).await,
        None => client.delete_message(&folder, uid).await,
    };
    let _ = client.logout().await;

    if result.is_err() && !should_clean_cache_for_delete(&result) {
        // True IMAP failure (not the stale-UID case the cache-
        // cleanup heuristic absorbs).  Drop the tombstone so the
        // row reappears in the user's next folder pull.
        if let Err(c) = cache.clear_message_pending(&account_id, &folder, uid) {
            tracing::warn!("clear_message_pending after IMAP failure: {c}");
        }
    }

    // Clear the cache row whether the delete succeeded OR failed with
    // "UID not on the server" — in the success case the cache would
    // otherwise hang onto a ghost row (incremental envelope fetch
    // never re-examines existing UIDs), and in the failure case the
    // reason we hit that error *is* a stale cache row, so dropping it
    // unblocks the user's next refresh.  `remove_envelope` clears the
    // pending tombstone implicitly by deleting the whole row.
    if should_clean_cache_for_delete(&result)
        && let Err(e) = cache.remove_envelope(&account_id, &folder, uid)
    {
        tracing::warn!("remove_envelope after delete_message failed: {e}");
    }
    if result.is_ok() {
        refresh_counts_after_removal(&account_id, cache, ui);
    }

    result
}

/// Locate the account's Trash folder via the IMAP `\Trash` special-use
/// attribute or a name-based fallback. Same strategy as the Sent /
/// Drafts / Archive pickers. Returns `None` if nothing matches — the
/// delete path interprets that as "no Trash on this account, fall back
/// to permanent expunge".
pub fn pick_trash_folder(account_id: &str, cache: &Cache) -> Option<String> {
    let mut folders = cache.get_folders(account_id).ok()?;
    folders.retain(|f| f.can_hold_mail());

    if let Some(by_attr) = folders.iter().find(|f| {
        f.attributes
            .iter()
            .any(|a| a.eq_ignore_ascii_case("trash") || a.eq_ignore_ascii_case("\\trash"))
    }) {
        return Some(by_attr.name.clone());
    }

    const NAME_HINTS: &[&str] = &[
        "trash",
        "bin",
        "deleted items",
        "deleted messages",
        "papierkorb",
        "corbeille",
        "[gmail]/trash",
    ];
    folders
        .iter()
        .find(|f| {
            let lower = f.name.to_lowercase();
            NAME_HINTS.iter().any(|h| lower.contains(h))
        })
        .map(|f| f.name.clone())
}

/// Move the message to the account's Archive folder.
///
/// Semantics: single-click "I'm done with this, get it out of my
/// face" — the message is preserved on the server (unlike
/// `delete_message`) but pulled out of the current mailbox so the
/// Inbox stops showing it. If no Archive folder can be located
/// (server doesn't expose one and no common name matches) the
/// caller gets a clear error rather than silently deleting.
pub async fn archive_message(
    account_id: String,
    folder: String,
    uid: u32,
    cache: &Cache,
    ui: &dyn UiNotifier,
) -> Result<(), UnkaiError> {
    let account = load_account(cache, &account_id)?;

    BackendKind::of(&account).require(Operation::Archive)?;

    let Some(archive) = pick_archive_folder(&account.id, cache) else {
        return Err(UnkaiError::Other(
            "no Archive folder found for this account — create one on the server or tell us which folder to use".into(),
        ));
    };
    move_one(&account, &folder, uid, &archive, cache, ui).await
}

/// Move one message and keep the cache in step — the shared half of
/// [`archive_message`] and [`move_message`].
///
/// Moving a message onto its own folder is a no-op: some servers reject
/// it and others answer with a surprising UID change.
async fn move_one(
    account: &Account,
    folder: &str,
    uid: u32,
    dest: &str,
    cache: &Cache,
    ui: &dyn UiNotifier,
) -> Result<(), UnkaiError> {
    if dest.eq_ignore_ascii_case(folder) {
        return Ok(());
    }
    let connector = Connector::new(account, cache)?;

    // Optimistic-UI tombstone (#174) — see `delete_message`.
    hide_for_move(cache, &account.id, folder, &[uid], dest);

    let result = match connector.connect().await {
        Ok(mut client) => {
            let result = client.move_message(folder, uid, dest).await;
            let _ = client.logout().await;
            result
        }
        Err(e) => Err(e),
    };
    settle_move(cache, &account.id, folder, &[uid], result.is_ok());
    if result.is_ok() {
        refresh_counts_after_removal(&account.id, cache, ui);
    }
    result
}

/// Batch twin of [`move_one`]: one session, one round-trip.  Returns the
/// UIDs that moved, which is all of them or none.
async fn move_batch(
    account: &Account,
    folder: &str,
    uids: Vec<u32>,
    dest: &str,
    cache: &Cache,
    ui: &dyn UiNotifier,
) -> Result<Vec<u32>, UnkaiError> {
    if dest.eq_ignore_ascii_case(folder) {
        return Ok(vec![]);
    }
    let connector = Connector::new(account, cache)?;

    // Hiding every row up front means a folder switch mid-batch won't
    // briefly show the moved rows in their old folder.
    hide_for_move(cache, &account.id, folder, &uids, dest);

    let result = match connector.connect().await {
        Ok(mut client) => {
            let result = client.move_messages(folder, &uids, dest).await;
            let _ = client.logout().await;
            result
        }
        Err(e) => Err(e),
    };
    settle_move(cache, &account.id, folder, &uids, result.is_ok());
    if result.is_ok() {
        refresh_counts_after_removal(&account.id, cache, ui);
    }
    result.map(|()| uids)
}

/// Tombstone rows that are about to move, so nothing re-lists them while
/// the server round-trip is in flight.
fn hide_for_move(cache: &Cache, account_id: &str, folder: &str, uids: &[u32], dest: &str) {
    let pending = format!("move:{dest}");
    for &uid in uids {
        if let Err(e) = cache.mark_message_pending(account_id, folder, uid, &pending) {
            tracing::warn!("mark_message_pending(move) for UID {uid} failed: {e}");
        }
    }
}

/// Finish what [`hide_for_move`] started: drop the source rows after a
/// successful move (the next incremental fetch wouldn't notice it), or
/// bring them back when it failed.  In an archive a successful move has
/// already taken the rows along, so there is nothing left to drop.
fn settle_move(cache: &Cache, account_id: &str, folder: &str, uids: &[u32], moved: bool) {
    for &uid in uids {
        if moved {
            if let Err(e) = cache.remove_envelope(account_id, folder, uid) {
                tracing::warn!("remove_envelope after move of UID {uid} failed: {e}");
            }
        } else if let Err(e) = cache.clear_message_pending(account_id, folder, uid) {
            tracing::warn!("clear_message_pending after failed move of UID {uid}: {e}");
        }
    }
}

/// Move a message to an arbitrary user-picked folder (#89).
///
/// Same shape as `archive_message`, but the destination comes
/// straight from the caller — the picker UI in `MailView` and the
/// drag-and-drop handler in the sidebar both feed through here.
/// Move-to-self is a noop because some IMAP servers reject it and
/// others treat it as a UID-changing roundtrip.  JMAP accounts
/// return an error until JMAP MOVE lands.
pub async fn move_message(
    account_id: String,
    folder: String,
    uid: u32,
    dest_folder: String,
    cache: &Cache,
    ui: &dyn UiNotifier,
) -> Result<(), UnkaiError> {
    let account = load_account(cache, &account_id)?;

    BackendKind::of(&account).require(Operation::Move)?;
    move_one(&account, &folder, uid, &dest_folder, cache, ui).await
}

/// Batch variant of `move_message` (#89): every message in `uids`
/// moves from the same source folder to the same destination on a
/// single IMAP session.  Issues the UID COPY + UID STORE with a
/// comma-joined UID set so the server handles the lot in one
/// round-trip, and EXPUNGEs once at the end.  Per-call
/// connect/login/logout overhead drops from N to 1, and we no
/// longer race per-message connections — the previous flow of
/// looping in JS with one invoke per UID lost the last move on
/// some servers due to rapid connection recycling.
///
/// Returns the list of UIDs the cache + server agree are gone, so
/// the JS caller can fire its post-move callbacks against a
/// definite success set.
pub async fn move_messages(
    account_id: String,
    folder: String,
    uids: Vec<u32>,
    dest_folder: String,
    cache: &Cache,
    ui: &dyn UiNotifier,
) -> Result<Vec<u32>, UnkaiError> {
    if uids.is_empty() {
        return Ok(vec![]);
    }
    let account = load_account(cache, &account_id)?;

    BackendKind::of(&account).require(Operation::Move)?;
    move_batch(&account, &folder, uids, &dest_folder, cache, ui).await
}

/// Batch variant of `archive_message` (#289 follow-up): every message
/// in `uids` is archived from the same source folder in a single IMAP
/// session, so dragging an archive action on a thread head can
/// archive every member of the conversation in one round-trip.
///
/// Mechanically identical to `move_messages` once the destination is
/// known — the only thing this command adds is the up-front
/// `pick_archive_folder` resolution.  Returns the list of UIDs the
/// server confirmed gone so the frontend's optimistic-flow rollback
/// has a definite success set to work against.
pub async fn archive_messages(
    account_id: String,
    folder: String,
    uids: Vec<u32>,
    cache: &Cache,
    ui: &dyn UiNotifier,
) -> Result<Vec<u32>, UnkaiError> {
    if uids.is_empty() {
        return Ok(vec![]);
    }
    let account = load_account(cache, &account_id)?;

    BackendKind::of(&account).require(Operation::Archive)?;

    let Some(archive) = pick_archive_folder(&account_id, cache) else {
        return Err(UnkaiError::Other(
            "No archive folder found on this account — cannot archive.".into(),
        ));
    };
    move_batch(&account, &folder, uids, &archive, cache, ui).await
}

/// Locate the account's Junk / Spam folder via the IMAP `\Junk`
/// special-use attribute or a name-based fallback. Same strategy as
/// `pick_sent_folder` / `pick_trash_folder`.
pub fn pick_junk_folder(account_id: &str, cache: &Cache) -> Option<String> {
    let mut folders = cache.get_folders(account_id).ok()?;
    folders.retain(|f| f.can_hold_mail());

    if let Some(by_attr) = folders.iter().find(|f| {
        f.attributes
            .iter()
            .any(|a| a.eq_ignore_ascii_case("junk") || a.eq_ignore_ascii_case("\\junk"))
    }) {
        return Some(by_attr.name.clone());
    }

    const NAME_HINTS: &[&str] = &[
        "junk",
        "spam",
        "bulk mail",
        "junk e-mail",
        "junk email",
        "[gmail]/spam",
        "courrier indésirable",
        "indésirables",
    ];
    folders
        .iter()
        .find(|f| {
            let lower = f.name.to_lowercase();
            NAME_HINTS.iter().any(|h| lower.contains(h))
        })
        .map(|f| f.name.clone())
}

/// Locate the account's Archive folder via the IMAP `\Archive`
/// special-use attribute or a name-based fallback. Same strategy as
/// `pick_sent_folder` / `pick_drafts_folder`.
pub fn pick_archive_folder(account_id: &str, cache: &Cache) -> Option<String> {
    let mut folders = cache.get_folders(account_id).ok()?;
    folders.retain(|f| f.can_hold_mail());

    if let Some(by_attr) = folders.iter().find(|f| {
        f.attributes
            .iter()
            .any(|a| a.eq_ignore_ascii_case("archive") || a.eq_ignore_ascii_case("\\archive"))
    }) {
        return Some(by_attr.name.clone());
    }

    const NAME_HINTS: &[&str] = &[
        "archive",
        "archiv",
        "archives",
        "archivé",
        "archivés",
        "all mail",
        "[gmail]/all mail",
    ];
    folders
        .iter()
        .find(|f| {
            let lower = f.name.to_lowercase();
            NAME_HINTS.iter().any(|h| lower.contains(h))
        })
        .map(|f| f.name.clone())
}

/// Fire the `mail-flags-updated` event so the frontend re-reads the
/// cache and the mail list reflects a flag change without a manual
/// refresh.  Best-effort — a dropped event just means the user has to
/// click refresh, which they would have before this plumbing existed
/// anyway.
pub fn emit_mail_flags_updated(ui: &dyn UiNotifier, account_id: &str, folder: &str) {
    ui.mail_flags_updated(&MailFlagsUpdatedPayload {
        account_id: account_id.to_string(),
        folder: folder.to_string(),
    });
}

// ── Folder commands ─────────────────────────────────────────────

/// List the account's mailboxes live from the server and write-through
/// into the cache. Called by the Sidebar's refresh path after the
/// cache-first render.
pub async fn fetch_folders(account_id: String, cache: &Cache) -> Result<Vec<Folder>, UnkaiError> {
    let account = load_account(cache, &account_id)?;

    let mut client = connect(&account, cache).await?;
    let folders = client.list_folders().await?;
    let _ = client.logout().await;

    // Write-through — cache failures are non-fatal; the live list is
    // still returned so the UI can render something useful.
    if let Err(e) = cache.upsert_folders(&account_id, &folders) {
        tracing::warn!("cache.upsert_folders failed: {e}");
    }
    Ok(folders)
}

pub fn get_cached_folders(account_id: String, cache: &Cache) -> Result<Vec<Folder>, UnkaiError> {
    cache.get_folders(&account_id).map_err(Into::into)
}

// ── Folder-management commands ──────────────────────────────────
//
// Thin wrappers around the IMAP CREATE / DELETE / RENAME primitives.
// Backends that can't manage folders yet (JMAP, where it would be
// `Mailbox/set`) get a not-yet-implemented error, never a silent no-op.

/// Create a new mailbox. Hierarchy is expressed in the `name`
/// argument itself (e.g. `"Projects/2026"` with the server's
/// delimiter) — the caller decides whether this is top-level or a
/// subfolder, we just forward to IMAP. On success the folder is added
/// to the cached list so the sidebar can show it right away; the
/// frontend's follow-up `fetch_folders` then reconciles with the server.
pub async fn create_folder(
    account_id: String,
    name: String,
    cache: &Cache,
) -> Result<(), UnkaiError> {
    let account = load_account(cache, &account_id)?;
    BackendKind::of(&account).require(Operation::CreateFolder)?;
    let mut client = connect(&account, cache).await?;
    let result = client.create_folder(&name).await;
    let _ = client.logout().await;

    if result.is_ok()
        && let Err(e) = cache.insert_folder(&account_id, &name)
    {
        tracing::warn!("cache.insert_folder failed: {e}");
    }

    result
}

/// Delete a mailbox. The IMAP server usually refuses to drop a
/// non-empty folder (errors bubble up unchanged). On success we
/// drop the folder and its messages from the cache so the sidebar /
/// MailList don't keep showing ghosts until the next reconcile.
pub async fn delete_folder(
    account_id: String,
    name: String,
    cache: &Cache,
) -> Result<(), UnkaiError> {
    let account = load_account(cache, &account_id)?;
    BackendKind::of(&account).require(Operation::DeleteFolder)?;
    let mut client = connect(&account, cache).await?;
    let result = client.delete_folder(&name).await;
    let _ = client.logout().await;

    if result.is_ok()
        && let Err(e) = cache.remove_folder(&account_id, &name)
    {
        tracing::warn!("cache.remove_folder failed: {e}");
    }

    result
}

/// Rename a mailbox. IMAP RENAME preserves UIDs, so we carry every
/// cached envelope / body / sync bookmark over to the new name in
/// one SQL pass via `Cache::rename_folder` — no re-fetching.
pub async fn rename_folder(
    account_id: String,
    old_name: String,
    new_name: String,
    cache: &Cache,
) -> Result<(), UnkaiError> {
    let account = load_account(cache, &account_id)?;
    BackendKind::of(&account).require(Operation::RenameFolder)?;
    let mut client = connect(&account, cache).await?;
    let result = client.rename_folder(&old_name, &new_name).await;
    let _ = client.logout().await;

    if result.is_ok()
        && let Err(e) = cache.rename_folder(&account_id, &old_name, &new_name)
    {
        tracing::warn!("cache.rename_folder failed: {e}");
    }

    result
}

/// Permanently delete every message in a folder (#483) — the
/// "Clear Spam Folder" context-menu action. The frontend gates the
/// affordance to Junk-type folders, but the command itself is
/// folder-agnostic on purpose: the account's Junk mailbox name is
/// something the frontend already resolved (it's the row the user
/// right-clicked), so re-deriving it here via `pick_junk_folder`
/// could disagree with what's on screen.
///
/// Server-first, cache-second — the opposite order from
/// `set_message_read`'s optimistic write. A permanent bulk delete
/// that fails halfway must NOT leave the UI pretending the folder is
/// empty, so the cache is only cleared once IMAP confirms.
pub async fn clear_folder(
    account_id: String,
    folder: String,
    cache: &Cache,
    ui: &dyn UiNotifier,
) -> Result<u32, UnkaiError> {
    let account = load_account(cache, &account_id)?;
    BackendKind::of(&account).require(Operation::ClearFolder)?;

    let mut client = connect(&account, cache).await?;
    let result = client.delete_all_messages(&folder).await;
    let _ = client.logout().await;
    let deleted = result?;

    // Server says the mailbox is empty — mirror that locally: drop
    // the envelope rows + sync bookmark, zero the badge, repaint the
    // tray count, and nudge MailList to re-read the (now empty)
    // cache view.
    if let Err(e) = cache.empty_folder(&account_id, &folder) {
        tracing::warn!("cache.empty_folder after clear_folder failed: {e}");
    }
    refresh_badge_after(&account_id, &folder, cache, ui);
    emit_mail_flags_updated(ui, &account_id, &folder);

    Ok(deleted)
}

/// Mark every message in a folder as read (#483) — the "Mark all as
/// read" context-menu action. Follows `set_message_read`'s
/// optimistic shape for the *badge*: cache first so the sidebar
/// count zeroes instantly, then the whole-mailbox `\Seen` STORE
/// propagates to the server. If the network half fails the cache is
/// briefly optimistic; the next flag-refresh reconcile pass pulls it
/// back in line, same as a failed single-message toggle.
///
/// `mail-flags-updated` deliberately fires only AFTER the server
/// STORE succeeds. The event makes MailList re-fetch envelopes from
/// the network, and firing it while the STORE is still in flight
/// lets that fetch read the *pre*-STORE flags — the rows repaint as
/// unread and the whole action looks like a no-op until the next
/// folder switch.
pub async fn mark_folder_read(
    account_id: String,
    folder: String,
    cache: &Cache,
    ui: &dyn UiNotifier,
) -> Result<(), UnkaiError> {
    let account = load_account(cache, &account_id)?;
    BackendKind::of(&account).require(Operation::MarkFolderRead)?;

    if let Err(e) = cache.mark_folder_read(&account_id, &folder) {
        tracing::warn!("cache.mark_folder_read failed: {e}");
    }
    refresh_badge_after(&account_id, &folder, cache, ui);

    let mut client = connect(&account, cache).await?;
    let result = client.mark_all_as_read(&folder).await;
    let _ = client.logout().await;

    if result.is_ok() {
        emit_mail_flags_updated(ui, &account_id, &folder);
    }
    result
}

// ── Cache-first read commands ───────────────────────────────────
//
// These return whatever's in the local cache instantly so the UI has
// something to show on launch. The frontend pairs each call with the
// matching network `fetch_*` and replaces the view when fresh data
// lands. Returning `Option`/empty `Vec` (rather than an error) keeps
// the "cache miss is normal" path cheap.

pub fn get_cached_envelopes(
    account_id: String,
    folder: String,
    limit: u32,
    cache: &Cache,
) -> Result<Vec<EmailEnvelope>, UnkaiError> {
    // #334: `get_envelopes` now warms up `thread_id` and computes
    // `thread_total_count` per row in a single read; no separate
    // backfill query needed.
    cache
        .get_envelopes(&account_id, &folder, limit)
        .map_err(Into::into)
}

/// Cache-only sibling of `fetch_unified_envelopes` — returns the merged
/// newest-`limit` envelopes across all accounts without hitting the
/// network. Powers the instant first-paint of the unified inbox.
pub fn get_unified_cached_envelopes(
    folder: String,
    limit: u32,
    cache: &Cache,
) -> Result<Vec<EmailEnvelope>, UnkaiError> {
    cache
        .get_unified_envelopes(&folder, limit)
        .map_err(Into::into)
}

/// Fetch every cached envelope belonging to a single conversation
/// in `(account_id, folder)` (#334).  Used by the MailList expand
/// path: when the user clicks a thread head's chevron we want to
/// reveal every member the local cache knows about, not just those
/// that happened to be in the newest-`PAGE_SIZE` window.  Lean
/// folder-scoped lookup keyed off the stored `thread_id` — no IMAP,
/// no IPC echoes, just the index hit.
pub fn get_envelopes_by_thread(
    account_id: String,
    folder: String,
    thread_id: String,
    cache: &Cache,
) -> Result<Vec<EmailEnvelope>, UnkaiError> {
    cache
        .get_envelopes_by_thread(&account_id, &folder, &thread_id)
        .map_err(Into::into)
}

/// Cache-only sibling of `fetch_unified_special_envelopes` — returns
/// the merged newest-`limit` envelopes across every account's resolved
/// Sent (or Drafts) folder without hitting the network. Powers the
/// instant first-paint of the global "All Sent" / "All Drafts" views.
pub fn get_unified_special_cached_envelopes(
    special: String,
    limit: u32,
    cache: &Cache,
) -> Result<Vec<EmailEnvelope>, UnkaiError> {
    let kind = UnifiedSpecial::parse(&special)?;
    let accounts = account_store::load_accounts(cache).unwrap_or_default();
    let pairs = resolve_unified_special_pairs(&accounts, kind, cache);
    cache
        .get_unified_envelopes_by_pairs(&pairs, limit)
        .map_err(Into::into)
}

pub fn get_cached_message(
    account_id: String,
    folder: String,
    uid: u32,
    cache: &Cache,
) -> Result<Option<Email>, UnkaiError> {
    cache
        .get_message(&account_id, &folder, uid)
        .map_err(Into::into)
}

// ── Search commands (Issue #15) ────────────────────────────────
//
// Two-tier search:
//
//   1. `search_emails`  — instant, against the local FTS5 index.
//                         Covers everything in the cache.
//
//   2. `search_imap_server` — explicit fallback that hits IMAP
//                             `UID SEARCH`. Slower, server-dependent,
//                             only run when the user asks for it
//                             ("Search server too" button).
//
// The cache-first path is the default UX. The fallback is a button
// because (a) it's slow and (b) we don't want to spam the server on
// every keystroke.

/// Run a full-text search against the local mail cache.
///
/// The query is parsed as operator-prefixed syntax (FROM:, TO:,
/// SUBJECT:, etc. — see `unkai_store::cache::search` for the full
/// grammar). `scope` and
/// `filters` are optional narrowings from the UI — empty values
/// mean "search everything the cache has".
pub fn search_emails(
    query: String,
    scope: Option<SearchScope>,
    filters: Option<SearchFilters>,
    cache: &Cache,
) -> Result<Vec<SearchHit>, UnkaiError> {
    let scope = scope.unwrap_or_default();
    let filters = filters.unwrap_or_default();
    cache
        .search_emails(&query, &scope, &filters)
        .map_err(Into::into)
}

/// Server-side IMAP SEARCH fallback. Only JMAP/IMAP — the JMAP
/// client already pulls everything into the cache lazily, so users
/// pointed at a JMAP server get instant results via the local FTS5
/// index and don't need this path.
///
/// Returns envelopes in the same shape as `fetch_envelopes` so the
/// frontend can feed them into the existing mail-list renderer and
/// also upserts them into the local cache so the next search
/// finds them instantly without another round-trip.
pub async fn search_imap_server(
    account_id: String,
    folder: String,
    query: String,
    limit: u32,
    cache: &Cache,
) -> Result<Vec<EmailEnvelope>, UnkaiError> {
    let account = load_account(cache, &account_id)?;
    if !BackendKind::of(&account).supports(Operation::ServerSearch) {
        // JMAP cache-first coverage is comprehensive; no separate
        // server-side search path yet. Return empty so the UI
        // silently no-ops the fallback button for JMAP accounts.
        return Ok(Vec::new());
    }

    let criterion = imap_search_criterion(&query);
    if criterion.is_empty() {
        return Ok(Vec::new());
    }

    let mut client = connect(&account, cache).await?;
    let hits = client
        .search_envelopes(&folder, &criterion, None, limit)
        .await?;
    let _ = client.logout().await;

    // Warm the cache so the next query is served locally.
    if !hits.is_empty() {
        cache.upsert_envelopes_for_account(&account_id, &hits)?;
    }
    Ok(hits)
}

/// "Load older server-search results" — same shape as
/// `search_imap_server` but takes a `before_uid` cursor so
/// SearchResults can paginate the IMAP search hits past the
/// initial round (#194 follow-up). The frontend tracks the
/// smallest UID it currently has from a previous server-search
/// call and passes it here; we return up to `limit` envelopes
/// matching the same criterion with UID < before_uid.
///
/// JMAP returns empty (same posture as `search_imap_server`,
/// since the JMAP cache-first path covers the user's needs
/// without server pagination).
pub async fn search_imap_server_older(
    account_id: String,
    folder: String,
    query: String,
    before_uid: u32,
    limit: u32,
    cache: &Cache,
) -> Result<Vec<EmailEnvelope>, UnkaiError> {
    let account = load_account(cache, &account_id)?;
    if !BackendKind::of(&account).supports(Operation::ServerSearch) {
        return Ok(Vec::new());
    }
    let criterion = imap_search_criterion(&query);
    if criterion.is_empty() {
        return Ok(Vec::new());
    }

    let mut client = connect(&account, cache).await?;
    let hits = client
        .search_envelopes(&folder, &criterion, Some(before_uid), limit)
        .await?;
    let _ = client.logout().await;

    if !hits.is_empty() {
        cache.upsert_envelopes_for_account(&account_id, &hits)?;
    }
    Ok(hits)
}

/// Translate a user query into an IMAP SEARCH criterion string.
///
/// We keep this much simpler than the FTS parser — IMAP SEARCH
/// doesn't have rich boolean syntax and most servers only support
/// a small subset of RFC 3501's operators. We emit a conjunction
/// (implicit AND) of `TEXT`/`FROM`/`TO`/`SUBJECT` terms, plus the
/// RFC 3501 date criteria for the `after:`/`before:`/`on:` operators
/// (the operand grammar is shared with the FTS parser via
/// `unkai_store::cache::parse_date_period` so both tiers agree on
/// what a date means).
///
/// `in:`/`folder:` tokens are dropped here — an IMAP SEARCH always
/// runs inside the folder the frontend selected, so a folder operator
/// can't be honoured server-side and must not degrade into a TEXT
/// term that matches nothing.
///
/// The result is a single string like:
///   `SUBJECT "foo" FROM "alice" SINCE 01-Jan-2026 TEXT "budget"`
pub fn imap_search_criterion(query: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut free_text: Vec<String> = Vec::new();

    for token in tokenize_imap_query(query) {
        if let Some((op, value)) = token.split_once(':') {
            let value = value.trim_matches('"');
            if value.is_empty() {
                continue;
            }
            let key = match op.to_ascii_lowercase().as_str() {
                "from" => Some("FROM"),
                "to" => Some("TO"),
                "cc" => Some("CC"),
                "subject" | "title" => Some("SUBJECT"),
                "body" => Some("BODY"),
                _ => None,
            };
            if let Some(k) = key {
                parts.push(format!("{k} \"{}\"", imap_quote(value)));
                continue;
            }
            match op.to_ascii_lowercase().as_str() {
                // RFC 3501: SINCE is on-or-after, BEFORE is strictly-
                // before — the same semantics the local FTS tier gives
                // `after:`/`before:`. Both compare the server's internal
                // date, date-only, so no timezone conversion applies.
                "after" | "since" => {
                    if let Some(p) = parse_date_period(value) {
                        parts.push(format!("SINCE {}", imap_date(p.start)));
                        continue;
                    }
                }
                "before" => {
                    if let Some(p) = parse_date_period(value) {
                        parts.push(format!("BEFORE {}", imap_date(p.start)));
                        continue;
                    }
                }
                "on" => {
                    if let Some(p) = parse_date_period(value) {
                        // A one-day period maps to ON; a month/year
                        // period becomes the equivalent SINCE+BEFORE
                        // range (ON only takes a single day).
                        if p.start.succ_opt() == Some(p.next_start) {
                            parts.push(format!("ON {}", imap_date(p.start)));
                        } else {
                            parts.push(format!(
                                "SINCE {} BEFORE {}",
                                imap_date(p.start),
                                imap_date(p.next_start)
                            ));
                        }
                        continue;
                    }
                }
                // Folder scoping is meaningless within a single-folder
                // IMAP SEARCH — swallow the token entirely.
                "in" | "folder" => continue,
                _ => {}
            }
        }
        let cleaned = token.trim_matches('"');
        if !cleaned.is_empty() {
            free_text.push(cleaned.to_string());
        }
    }

    for text in free_text {
        parts.push(format!("TEXT \"{}\"", imap_quote(&text)));
    }

    parts.join(" ")
}

/// Format a date as RFC 3501's `date-text` (`1-Jan-2026`). `%b` in
/// chrono always emits the English month abbreviations RFC 3501
/// expects, independent of system locale.
pub fn imap_date(date: chrono::NaiveDate) -> String {
    date.format("%-d-%b-%Y").to_string()
}

/// Split a query into tokens, keeping quoted phrases intact.
pub fn tokenize_imap_query(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quote = false;
    for c in input.chars() {
        match c {
            '"' => {
                in_quote = !in_quote;
                cur.push(c);
            }
            w if w.is_whitespace() && !in_quote => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Escape `"` and `\` inside an IMAP quoted string (RFC 3501 §4.3).  Line
/// breaks aren't allowed there and would start a new command.
pub fn imap_quote(s: &str) -> String {
    s.replace(char::is_control, " ")
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
}

#[cfg(test)]
pub mod search_criterion_tests {
    use super::{imap_quote, imap_search_criterion};

    #[test]
    fn a_search_can_not_contain_a_second_command() {
        assert_eq!(imap_quote("a\r\nb \"c\""), "a  b \\\"c\\\"");
    }

    #[test]
    fn maps_field_and_text_terms() {
        assert_eq!(
            imap_search_criterion("from:alice budget"),
            "FROM \"alice\" TEXT \"budget\""
        );
    }

    #[test]
    fn maps_date_operators() {
        assert_eq!(
            imap_search_criterion("after:2026-01-05"),
            "SINCE 5-Jan-2026"
        );
        assert_eq!(
            imap_search_criterion("before:2026-02-01"),
            "BEFORE 1-Feb-2026"
        );
        assert_eq!(imap_search_criterion("on:31.01.2026"), "ON 31-Jan-2026");
        // Month-long periods become a SINCE+BEFORE range — ON only
        // accepts a single day.
        assert_eq!(
            imap_search_criterion("on:2026-03"),
            "SINCE 1-Mar-2026 BEFORE 1-Apr-2026"
        );
    }

    #[test]
    fn unparseable_date_degrades_to_text() {
        assert_eq!(
            imap_search_criterion("before:lunch"),
            "TEXT \"before:lunch\""
        );
    }

    #[test]
    fn folder_operator_is_dropped() {
        // `in:` can't be honoured inside a single-folder SEARCH and
        // must not turn into a TEXT term that matches nothing.
        assert_eq!(imap_search_criterion("in:Sent budget"), "TEXT \"budget\"");
    }
}

/// One poll across every configured account's INBOX. Emits `new-mail`
/// for each envelope whose UID is greater than the previously-seen
/// high-water mark, then emits a single `unread-count-updated` with
/// the fresh total. Used by both the periodic loop and the `Check Mail
/// Now` tray/UI action — same code path so manual and automatic
/// refreshes behave identically.
pub async fn check_mail_now_inner(ctx: &AppContext) -> Result<(), UnkaiError> {
    let cache = &ctx.cache;
    let accounts = account_store::load_accounts(cache).unwrap_or_default();

    for account in &accounts {
        match poll_folder(account, "INBOX", 20, cache).await {
            Ok(outcome) => {
                let new = || {
                    let mails = outcome.new_envelopes.iter();
                    mails.filter(|e| !ctx.imports.is_imported(e, &account.id))
                };
                for env in new() {
                    ctx.ui.new_mail(&NewMailPayload {
                        account_id: account.id.clone(),
                        folder: "INBOX".to_string(),
                        uid: env.uid,
                        from: env.from.clone(),
                        subject: env.subject.clone(),
                    });
                }
                if !outcome.new_envelopes.is_empty() {
                    tracing::info!(
                        "{}: {} new message(s) in INBOX",
                        account.id,
                        outcome.new_envelopes.len()
                    );
                }
                // #255: when the catch-up flag refresh found a
                // cross-client `\Seen` / `\Flagged` / `\Answered`
                // change, signal the frontend to re-read the cache
                // so the mail list picks it up without a manual
                // refresh.  #639: same for messages the reconcile
                // dropped (deleted / moved elsewhere) — `new-mail`
                // never fires for a removal, so without this the
                // list keeps showing them until the next view
                // switch.  Skip when nothing changed — silence is
                // the point.
                if outcome.flag_changes > 0 || outcome.removed > 0 {
                    ctx.ui.mail_flags_updated(&MailFlagsUpdatedPayload {
                        account_id: account.id.clone(),
                        folder: "INBOX".to_string(),
                    });
                }
            }
            Err(e) => {
                // One broken account shouldn't stop us polling the others.
                tracing::warn!("background poll failed for '{}': {e}", account.id);
            }
        }
    }

    // Refresh the tray icon badge, the Windows taskbar overlay, and
    // notify the UI. A failure to read the cache count is non-fatal —
    // the badge stays stale until the next tick.
    refresh_unread_badge(cache, ctx.ui.as_ref());

    // #644: check signatures of signed mail that just arrived (or is
    // still waiting from an earlier backlog).  Spawned rather than
    // awaited: each check downloads a whole message, and neither the
    // "Check Mail Now" action nor the new-mail notifications should
    // wait on that.  A sweep that overlaps the next one only repeats
    // work; both write the same result.
    let sweep_ctx = ctx.clone();
    tokio::spawn(async move { verify_pending_signatures(&sweep_ctx).await });

    Ok(())
}

/// Most signed messages checked per account per sweep (#644).  Each
/// check downloads the whole message, so a mailbox with a large
/// backlog of signed mail is worked through a batch per sync tick
/// instead of in one long burst at startup.
const SIGNATURE_SWEEP_BATCH: u32 = 25;

/// Background signature check (#644): verify signed messages the user
/// hasn't opened yet, so the mail-list badge can turn green (or red)
/// as soon as the mail arrives instead of only after opening it.
///
/// Runs once at startup and after every background sync tick.  Each
/// round takes the newest [`SIGNATURE_SWEEP_BATCH`] unchecked signed
/// messages per account from the cache, downloads them, checks the
/// signature and caches the parsed message (body included) with its
/// verdict.  It's the same write the open-message path does, so
/// opening the mail later shows the cached result straight away.  New
/// mail reaches the cache through the poll, so it's picked up in the
/// next round; an older backlog drains one batch per round.
///
/// Needs no passphrase: [`AppCryptoBridge::verify_only`] uses only
/// the sender's cached public key / certificate.
///
/// IMAP only.  JMAP envelopes don't carry the signed flag (it's only
/// known once the body is fetched), so there's nothing to select from
/// the cache; JMAP signed mail is still checked when opened.
///
/// A message whose signature can't be checked at all (malformed) is
/// left uncached and comes up again next round.  The batch cap bounds
/// that cost.
pub async fn verify_pending_signatures(ctx: &AppContext) {
    let cache = &ctx.cache;
    let accounts = account_store::load_accounts(cache).unwrap_or_default();
    for account in accounts
        .iter()
        .filter(|a| BackendKind::of(a).supports(Operation::BackgroundBodies))
    {
        let pending = match cache.list_unverified_signed(&account.id, SIGNATURE_SWEEP_BATCH) {
            Ok(p) if !p.is_empty() => p,
            Ok(_) => continue,
            Err(e) => {
                tracing::warn!("signature sweep: list for '{}' failed: {e}", account.id);
                continue;
            }
        };
        let mut client = match connect(account, cache).await {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!("signature sweep: connect for '{}' failed: {e}", account.id);
                continue;
            }
        };
        let bridge = AppCryptoBridge::verify_only(cache.clone());
        let mut touched_folders = std::collections::BTreeSet::new();
        for (folder, uid, is_read, is_starred) in pending {
            let raw = match client.fetch_raw_message(&folder, uid).await {
                Ok(r) => r,
                Err(e) => {
                    tracing::debug!(
                        "signature sweep: fetch UID {uid} in '{}'/'{folder}' failed: {e}",
                        account.id
                    );
                    continue;
                }
            };
            let id = format!("{folder}:{uid}");
            let mut email = match unkai_imap::parse_eml_bytes_with_crypto(
                &raw,
                &id,
                &account.id,
                &folder,
                Some(&bridge),
            ) {
                Ok(e) => e,
                Err(e) => {
                    tracing::debug!("signature sweep: parse UID {uid} failed: {e}");
                    continue;
                }
            };
            if email.signature_status.is_none() {
                continue;
            }
            // Keep the flags the cache already has; the parsed message
            // only knows the wire defaults.  Same overlay as the
            // background decrypt.
            email.is_read = is_read;
            email.is_starred = is_starred;
            match cache.upsert_message(&email) {
                Ok(()) => {
                    touched_folders.insert(folder);
                }
                Err(e) => tracing::warn!("signature sweep: cache write {id} failed: {e}"),
            }
        }
        let _ = client.logout().await;
        // Tell the list to re-read the cache so the badges recolour.
        for folder in touched_folders {
            ctx.ui.mail_flags_updated(&MailFlagsUpdatedPayload {
                account_id: account.id.clone(),
                folder,
            });
        }
    }
}

/// The badge counts new mail, so changes inside an archive don't touch
/// it.  (`cache` would also be the archive's own, see `ArchiveStore`.)
/// Its folder list still has to pick up the new unread count.
fn refresh_badge_after(account_id: &str, folder: &str, cache: &Cache, ui: &dyn UiNotifier) {
    if unkai_core::archive_id::is_archive(account_id) {
        emit_mail_flags_updated(ui, account_id, folder);
    } else {
        refresh_unread_badge(cache, ui);
    }
}

/// Mail left a folder, so the unread counts may have changed.
///
/// Doesn't ask the mail list to reload like [`refresh_badge_after`]: the
/// list has already dropped the rows, and reloading while more of them
/// are on their way out would bring those back.
fn refresh_counts_after_removal(account_id: &str, cache: &Cache, ui: &dyn UiNotifier) {
    if unkai_core::archive_id::is_archive(account_id) {
        ui.folder_counts_changed(account_id);
    } else {
        refresh_unread_badge(cache, ui);
    }
}

/// Recompute the unread total and hand it to the shell, which applies
/// it everywhere it shows up: the tray icon (badge + tooltip), the
/// Windows taskbar overlay, and the `unread-count-updated` event for
/// the UI.  Where exactly a count is *painted* is a shell concern, so
/// all of that lives in the [`UiNotifier`] implementation now — this
/// function only decides *when* and *what*.
///
/// Called from three places: the setup hook (paint the initial badge),
/// `check_mail_now_inner` (after polling), and `mark_as_read` (so
/// reading a message visibly drops the count without waiting for the
/// next sync tick).
pub fn refresh_unread_badge(cache: &Cache, ui: &dyn UiNotifier) {
    let total = match cache.total_unread_count() {
        Ok(t) => t,
        Err(e) => {
            tracing::warn!("refresh_unread_badge: cache read failed: {e}");
            return;
        }
    };
    ui.unread_total_changed(total);

    // Issue #115: also push the per-account split so the
    // IconRail can paint a red badge on each account's avatar
    // without doing its own poll.  Soft-fails — the global
    // count above is still informative even if this query
    // bombs.
    match cache.unread_counts_by_account() {
        Ok(by_acc) => ui.unread_by_account_changed(&by_acc),
        Err(e) => tracing::warn!("unread_counts_by_account failed: {e}"),
    }
}

/// Per-account unread INBOX count map, keyed by account id.
/// Used by the IconRail on mount to paint per-avatar badges
/// before the next `unread-count-by-account-updated` event
/// fires (those only land on poll completion).
pub fn get_unread_counts_by_account(
    cache: &Cache,
) -> Result<std::collections::HashMap<String, u32>, UnkaiError> {
    cache.unread_counts_by_account().map_err(Into::into)
}

pub async fn check_mail_now(ctx: &AppContext) -> Result<(), UnkaiError> {
    check_mail_now_inner(ctx).await
}

// ── URLhaus link safety (#165) ─────────────────────────────────
//
// Local snapshot of abuse.ch's URLhaus "online malicious URLs"
// CSV.  Refreshed every hour by a background task; lookups go
// against the machine-level `shared.db` (#532).
//
// Download access: abuse.ch retired the anonymous exports in
// October 2026.  Each user enters their own free Auth-Key in
// Settings; we never ship one.  The key is a path segment of the
// download URL, so that URL must never reach a log line or an
// error message — hence `UrlhausError` carries no free text.
//
// Frontend behaviour:
//   - On message open, MailView walks every <a href> in the
//     rendered body, batches the URLs into one `check_urls`
//     IPC, and renders a red "Unsafe" pill next to listed links
//     plus one message-level "all safe" / "not checked" box.
//   - Click on an Unsafe link is intercepted: a confirm modal
//     offers "Delete mail" (move to Trash) or "Open link
//     anyway".  Safe links open normally.
//
// Refresh behaviour:
//   - Background worker spawned in main()'s setup block.
//   - On launch: refresh immediately if the local snapshot is
//     empty or older than 24 h; otherwise wait for the next
//     hourly tick.
//   - Errors are logged at warn level; the worker keeps the
//     previous snapshot so a transient outage at abuse.ch
//     doesn't wipe the list.

// URLhaus exposes three feed sizes: currently-active URLs only,
// everything added in the last 30 days (`recent`, online + offline),
// and the full dump.
//
// The active-only feed is too narrow for email use: malware infrastructure
// usually goes offline within hours of being identified, so a URL
// the user copied from the URLhaus website is more often than not
// already missing from it even though URLhaus publicly
// shows it as a known-bad URL.  `recent` covers the practical
// "this URL has been flagged in the last month" case at a quarter
// the storage size of going to the full dump.  Anything older than
// 30 days that's not also currently online drops off the local
// snapshot — acceptable trade-off for a 30k-row hourly refresh
// vs. a 5M-row monthly download.
//
// Full URL: `<base>/<auth-key>/recent.csv`.
const URLHAUS_EXPORTS_URL: &str = "https://urlhaus-api.abuse.ch/v2/files/exports";

/// Why a URLhaus refresh failed.  Crosses the IPC boundary as a bare
/// snake_case code the frontend maps to a localised message, and is
/// persisted as the snapshot's `last_error`.  No variant carries text:
/// the download URL contains the user's key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UrlhausError {
    /// No Auth-Key stored yet.
    NoKey,
    /// The entered text can't be an Auth-Key.
    InvalidKey,
    /// abuse.ch answered 401 / 403.
    KeyRejected,
    /// No usable connection to abuse.ch.
    Offline,
    /// abuse.ch answered with any other non-success status.
    ServerError,
    /// The download wasn't a URLhaus CSV, or had no entries.
    BadData,
    /// The OS keychain failed.
    Keychain,
    /// The local snapshot database failed.
    Storage,
}

impl UrlhausError {
    /// Same string serde produces, for the persisted `last_error`.
    pub fn code(self) -> &'static str {
        match self {
            Self::NoKey => "no_key",
            Self::InvalidKey => "invalid_key",
            Self::KeyRejected => "key_rejected",
            Self::Offline => "offline",
            Self::ServerError => "server_error",
            Self::BadData => "bad_data",
            Self::Keychain => "keychain",
            Self::Storage => "storage",
        }
    }
}

impl std::fmt::Display for UrlhausError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.code())
    }
}

/// What the link-check settings render.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkCheckStatusView {
    #[serde(flatten)]
    pub snapshot: link_check::UrlhausStatus,
    /// Whether an Auth-Key is stored.  The key itself never goes back
    /// to the frontend.
    pub has_key: bool,
    /// `false` while unlisted links get the `"unknown"` verdict.
    pub usable: bool,
}

/// Verdict surfaced to the frontend per URL.  `unsafe` means there
/// was either an exact-URL match or a host match (the v1 UI
/// collapses both into the red pill).  `safe` means the URL isn't
/// listed *and* the snapshot is filled and recent; without such a
/// snapshot an unlisted URL is `unknown`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkVerdict {
    /// The URL the verdict was computed for, echoed back so the
    /// frontend can correlate without keeping its own index.
    pub url: String,
    /// `"safe"` | `"unsafe"` | `"unknown"` | `"off"` (master toggle
    /// off).  String tag rather than a bool so future tiers slot in
    /// without an IPC schema break.
    pub verdict: String,
    /// Optional context for the unsafe path: URLhaus' threat
    /// classification (e.g. `"malware_download"`) and tag list.
    /// `None` unless the verdict is `"unsafe"`.
    pub threat: Option<String>,
    pub tags: Option<String>,
    /// `true` when the URL itself was on the list (vs only the
    /// host).  Used by the modal to render a slightly different
    /// hint ("This URL is on URLhaus" vs "This domain has
    /// hosted malicious content before").
    pub exact: bool,
}

pub fn debug_link_check(
    url: String,
    shared: &SharedCache,
) -> Result<serde_json::Value, UnkaiError> {
    let status = link_check::status(shared).map_err(UnkaiError::from)?;
    let lookup = link_check::lookup(shared, &url).map_err(UnkaiError::from)?;
    let host_count = link_check::host_count_for_url(shared, &url).map_err(UnkaiError::from)?;
    let host = url
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(&url)
        .split(['/', '?', '#', ':'])
        .next()
        .unwrap_or("")
        .to_lowercase();
    Ok(serde_json::json!({
        "url": url,
        "extractedHost": host,
        "snapshotTotal": status.total_urls,
        "lastRefreshedAt": status.last_refreshed_at,
        "hostUrlCount": host_count,
        "lookupResult": lookup,
    }))
}

pub fn check_urls(
    urls: Vec<String>,
    shared: &SharedCache,
    settings: &SharedSettings,
) -> Result<Vec<LinkVerdict>, UnkaiError> {
    // Master toggle short-circuit: when the user has the link
    // checker turned off, return "off" verdicts that the
    // frontend renders without a pill at all.  We use the
    // existing `verdict` string rather than carrying a
    // separate enabled flag so the UI's per-URL render code
    // stays a single match.
    let enabled = futures::executor::block_on(settings.read()).link_check_enabled;
    if !enabled {
        return Ok(urls
            .into_iter()
            .map(|url| LinkVerdict {
                url,
                verdict: "off".into(),
                threat: None,
                tags: None,
                exact: false,
            })
            .collect());
    }

    Ok(verdicts_for(urls, shared, chrono::Utc::now()))
}

/// The lookup half of [`check_urls`], with the clock passed in so the
/// snapshot-age rule is testable.
fn verdicts_for(
    urls: Vec<String>,
    shared: &SharedCache,
    now: chrono::DateTime<chrono::Utc>,
) -> Vec<LinkVerdict> {
    let usable = match link_check::status(shared) {
        Ok(status) => status.is_usable(now),
        Err(e) => {
            tracing::warn!("link_check status failed: {e}");
            false
        }
    };
    let plain = |url, verdict: &str| LinkVerdict {
        url,
        verdict: verdict.into(),
        threat: None,
        tags: None,
        exact: false,
    };
    urls.into_iter()
        .map(|url| match link_check::lookup(shared, &url) {
            Ok(Some(m)) => LinkVerdict {
                url,
                verdict: "unsafe".into(),
                threat: Some(m.threat),
                tags: Some(m.tags),
                exact: m.exact,
            },
            Ok(None) if usable => plain(url, "safe"),
            Ok(None) => plain(url, "unknown"),
            Err(e) => {
                // One failed lookup must not take the verdicts of
                // the mail's other links down with it.
                tracing::warn!("link_check lookup failed for {url}: {e}");
                plain(url, "unknown")
            }
        })
        .collect()
}

pub fn get_link_check_status(shared: &SharedCache) -> Result<LinkCheckStatusView, UnkaiError> {
    let snapshot = link_check::status(shared).map_err(UnkaiError::from)?;
    // A broken keychain shouldn't blank the whole status line; the
    // next refresh reports it as its own error.
    let has_key = credentials::get_urlhaus_auth_key()
        .inspect_err(|e| tracing::warn!("abuse.ch Auth-Key probe failed: {e}"))
        .is_ok_and(|key| key.map(zeroize::Zeroizing::new).is_some());
    Ok(LinkCheckStatusView {
        usable: snapshot.is_usable(chrono::Utc::now()),
        has_key,
        snapshot,
    })
}

/// Save the user's abuse.ch Auth-Key.  Only rejects text that can't be
/// a key; whether abuse.ch accepts it shows on the next refresh.
pub fn set_urlhaus_auth_key(key: String, shared: &SharedCache) -> Result<(), UrlhausError> {
    let key = zeroize::Zeroizing::new(key);
    let key = key.trim();
    urlhaus_csv_url(key)?;
    credentials::store_urlhaus_auth_key(key).map_err(keychain_error)?;
    link_check::set_last_error(shared, None).map_err(storage_error)
}

/// Forget the Auth-Key.  The snapshot stays: its matches are still
/// worth warning about, and it ages into "unknown" by itself.
pub fn delete_urlhaus_auth_key(shared: &SharedCache) -> Result<(), UrlhausError> {
    credentials::delete_urlhaus_auth_key().map_err(keychain_error)?;
    link_check::set_last_error(shared, None).map_err(storage_error)
}

fn keychain_error(e: UnkaiError) -> UrlhausError {
    tracing::warn!("abuse.ch Auth-Key keychain access failed: {e}");
    UrlhausError::Keychain
}

fn storage_error(e: unkai_store::cache::CacheError) -> UrlhausError {
    tracing::warn!("URLhaus snapshot access failed: {e}");
    UrlhausError::Storage
}

/// Manually trigger a URLhaus refresh.  Used by the refresh button on
/// the Settings page and right after a key is saved.
pub async fn refresh_urlhaus_now(shared: &SharedCache) -> Result<u32, UrlhausError> {
    refresh_urlhaus_inner(shared).await
}

/// Download the list with the stored key and replace the snapshot.  On
/// failure the old snapshot stays and the reason is recorded for the
/// Settings UI.
pub async fn refresh_urlhaus_inner(shared: &SharedCache) -> Result<u32, UrlhausError> {
    let result = async {
        let key = credentials::get_urlhaus_auth_key()
            .map_err(keychain_error)?
            .map(zeroize::Zeroizing::new)
            .ok_or(UrlhausError::NoKey)?;
        refresh_urlhaus_from(urlhaus_csv_url(&key)?, shared).await
    }
    .await;
    if let Err(e) = result {
        // `NoKey` is already visible as `has_key: false`; storing it
        // would leave a stale error behind.
        let code = (e != UrlhausError::NoKey).then(|| e.code());
        if let Err(e) = link_check::set_last_error(shared, code) {
            tracing::warn!("could not record the URLhaus refresh error: {e}");
        }
    }
    result
}

async fn refresh_urlhaus_from(
    url: reqwest::Url,
    shared: &SharedCache,
) -> Result<u32, UrlhausError> {
    let (body, gzipped) = download_urlhaus_csv(url).await?;
    let shared = shared.clone();
    let count = tokio::task::spawn_blocking(move || {
        let rows = decode_urlhaus_export(&body, gzipped)?;
        link_check::replace_all(&shared, &rows).map_err(storage_error)
    })
    .await
    .map_err(|e| {
        tracing::warn!("URLhaus import task failed: {e}");
        UrlhausError::Storage
    })??;
    tracing::info!("URLhaus refresh complete — {count} URL(s)");
    Ok(count)
}

/// Build the export URL for a key.  **The result is a secret** — don't
/// log it or put it in an error.
fn urlhaus_csv_url(key: &str) -> Result<reqwest::Url, UrlhausError> {
    // The key format isn't documented, so only refuse what can't be a
    // single path segment; `path_segments_mut` escapes the rest.
    if key.is_empty()
        || key == "."
        || key == ".."
        || key.contains(['/', '\\'])
        || !key.chars().all(|c| c.is_ascii_graphic())
    {
        return Err(UrlhausError::InvalidKey);
    }
    let mut url = reqwest::Url::parse(URLHAUS_EXPORTS_URL).map_err(|_| UrlhausError::InvalidKey)?;
    url.path_segments_mut()
        .map_err(|()| UrlhausError::InvalidKey)?
        .extend([key, "recent.csv"]);
    Ok(url)
}

/// Ceiling for the list, packed or unpacked — several times its real
/// size, so a broken or hostile response can't exhaust memory.
const MAX_URLHAUS_BYTES: u64 = 256 * 1024 * 1024;

/// Returns the raw body and whether it is gzip-compressed.
async fn download_urlhaus_csv(url: reqwest::Url) -> Result<(Vec<u8>, bool), UrlhausError> {
    let started = std::time::Instant::now();
    let offline = |e: reqwest::Error| {
        tracing::warn!(
            "URLhaus download failed after {:.1?}: {}",
            started.elapsed(),
            describe_without_url(e)
        );
        UrlhausError::Offline
    };
    let http = reqwest::Client::builder()
        .user_agent(concat!("unkai-mail/", env!("CARGO_PKG_VERSION")))
        // The list is tens of megabytes, so a slow line needs minutes:
        // give up on a stalled transfer, not on a long one.
        .connect_timeout(std::time::Duration::from_secs(30))
        .read_timeout(std::time::Duration::from_secs(60))
        .timeout(std::time::Duration::from_secs(15 * 60))
        // Following a redirect would hand the key to the target in the
        // Referer header.
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(offline)?;
    let mut resp = http
        .get(url)
        // Compressed it is a few megabytes an hour instead of dozens.
        .header(reqwest::header::ACCEPT_ENCODING, "gzip")
        .send()
        .await
        .map_err(offline)?;
    let status = resp.status();
    if matches!(status.as_u16(), 401 | 403) {
        return Err(UrlhausError::KeyRejected);
    }
    if !status.is_success() {
        tracing::warn!("URLhaus download returned HTTP {status}");
        return Err(UrlhausError::ServerError);
    }
    let gzipped = resp
        .headers()
        .get(reqwest::header::CONTENT_ENCODING)
        .is_some_and(|encoding| encoding == "gzip");
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(offline)? {
        body.extend_from_slice(&chunk);
        if body.len() as u64 > MAX_URLHAUS_BYTES {
            tracing::warn!("URLhaus download exceeds {MAX_URLHAUS_BYTES} bytes");
            return Err(UrlhausError::BadData);
        }
    }
    tracing::info!(
        "URLhaus download: {} bytes in {:.1?}",
        body.len(),
        started.elapsed()
    );
    Ok((body, gzipped))
}

/// Unpack and parse a downloaded export.  CPU-bound (tens of megabytes
/// of CSV), so call it off the async threads.
fn decode_urlhaus_export(
    body: &[u8],
    gzipped: bool,
) -> Result<Vec<link_check::UrlhausCsvRow>, UrlhausError> {
    use std::io::Read;

    let mut unpacked = Vec::new();
    let csv = if gzipped {
        // One byte past the limit tells "too big" from "just fits".
        flate2::read::MultiGzDecoder::new(body)
            .take(MAX_URLHAUS_BYTES + 1)
            .read_to_end(&mut unpacked)
            .map_err(|e| {
                tracing::warn!("URLhaus download isn't valid gzip: {e}");
                UrlhausError::BadData
            })?;
        if unpacked.len() as u64 > MAX_URLHAUS_BYTES {
            tracing::warn!("URLhaus list exceeds {MAX_URLHAUS_BYTES} bytes");
            return Err(UrlhausError::BadData);
        }
        unpacked.as_slice()
    } else {
        body
    };
    let rows = parse_urlhaus_csv(&String::from_utf8_lossy(csv));
    if rows.is_empty() {
        // The 30-day list is never legitimately empty.  Keep the old
        // snapshot rather than wiping it over a format change or an
        // error page served with status 200.
        tracing::warn!("URLhaus download had no usable rows ({} bytes)", csv.len());
        return Err(UrlhausError::BadData);
    }
    Ok(rows)
}

/// An error with its causes, minus the request URL reqwest attaches:
/// ours contains the key.
fn describe_without_url(e: reqwest::Error) -> String {
    let e = e.without_url();
    let mut text = e.to_string();
    let mut source = std::error::Error::source(&e);
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

/// Hand-rolled minimal CSV parser for the URLhaus
/// `recent.csv` export.  The format is well-defined and stable:
///
/// ```text
/// # comment line
/// "id","dateadded","url","url_status","last_online","threat","tags","urlhaus_link","reporter"
/// ```
///
/// All fields are quoted; embedded commas and quotes are not
/// part of any URL we'll see in practice (URLhaus only catalogs
/// HTTP / HTTPS URLs, which can't legally contain unescaped
/// double quotes anyway).  Going hand-rolled here saves us a
/// `csv` crate workspace dependency for one feature.
pub fn parse_urlhaus_csv(body: &str) -> Vec<link_check::UrlhausCsvRow> {
    let mut out = Vec::with_capacity(8192);
    for line in body.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields = split_csv_line(line);
        // Expect the canonical 9 fields; rows with the wrong
        // arity are upstream malformations we silently skip.
        if fields.len() < 7 {
            continue;
        }
        // Also guards against a changed column order or a non-CSV
        // body: neither may turn into a "valid" snapshot.
        if !fields[2].starts_with("http://") && !fields[2].starts_with("https://") {
            continue;
        }
        let date_added = parse_urlhaus_date(&fields[1]).unwrap_or(0);
        out.push(link_check::UrlhausCsvRow {
            url: fields[2].clone(),
            threat: fields[5].clone(),
            tags: fields[6].clone(),
            date_added,
        });
    }
    out
}

/// Split one CSV line into its quoted fields.  We tolerate
/// unquoted fields too (the URLhaus header / the occasional
/// malformed row), so a record with mixed quoting still
/// recovers cleanly.  Doubled `""` inside a quoted field
/// decodes to a single literal quote per RFC 4180.
pub fn split_csv_line(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, in_quotes) {
            ('"', true) => {
                if matches!(chars.peek(), Some('"')) {
                    chars.next();
                    current.push('"');
                } else {
                    in_quotes = false;
                }
            }
            ('"', false) => in_quotes = true,
            (',', false) => {
                fields.push(std::mem::take(&mut current));
            }
            (other, _) => current.push(other),
        }
    }
    fields.push(current);
    fields
}

/// Parse URLhaus' `dateadded` field (`YYYY-MM-DD HH:MM:SS` UTC)
/// into unix epoch seconds.  Falls back to `None` on a malformed
/// row so the caller can substitute zero rather than skipping.
pub fn parse_urlhaus_date(s: &str) -> Option<i64> {
    use chrono::NaiveDateTime;
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S")
        .ok()
        .map(|dt| dt.and_utc().timestamp())
}

pub fn get_total_unread(cache: &Cache) -> Result<u32, UnkaiError> {
    cache.total_unread_count().map_err(Into::into)
}

/// Read an `.eml` file from disk and parse it into the same
/// `Email` shape `get_mail` returns from the cache.  Used by the
/// view-only popout when the OS hands us a `.eml` to open.  No
/// account context — the popout disables reply / forward / archive
/// because there's no IMAP session to act against.
pub fn parse_eml_file(path: String) -> Result<unkai_core::models::Email, UnkaiError> {
    let bytes = std::fs::read(&path).map_err(|e| UnkaiError::Other(format!("read {path}: {e}")))?;
    let stem = std::path::Path::new(&path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    unkai_imap::parse_eml_bytes(&bytes, &format!("file:{stem}"), "", "")
}

/// `fetch_inline_images` for the file-backed popout (#471): the
/// `.eml` viewer has no account or UID to fetch against, so it
/// re-reads the file it already parsed and collects the `cid:`
/// images from those bytes.  Cheap — the file is on local disk and
/// the OS page cache still holds it from `parse_eml_file`.
///
/// No crypto bridge here: the popout renders `.eml` files without an
/// account context, so there's no key to decrypt an encrypted
/// message with.  Those bodies come through empty anyway, and an
/// empty body references no images.
pub fn parse_eml_file_inline_images(path: String) -> Result<Vec<InlineImageView>, UnkaiError> {
    let bytes = std::fs::read(&path).map_err(|e| UnkaiError::Other(format!("read {path}: {e}")))?;
    Ok(inline_image_views(unkai_imap::collect_inline_images(
        &bytes,
    )?))
}

#[cfg(test)]
mod urlhaus_tests {
    use super::*;
    use chrono::{Duration, Utc};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const CSV: &str = concat!(
        "# URLhaus Database Dump (CSV - recent URLs only)\r\n",
        "# id,dateadded,url,url_status,last_online,threat,tags,urlhaus_link,reporter\r\n",
        r#""1","2026-12-19 10:00:00","http://evil.example.com/a,b.exe","online","#,
        r#""2026-12-19 10:00:00","malware_download","elf,mirai","#,
        r#""https://urlhaus.abuse.ch/url/1/","someone""#,
        "\r\n",
    );

    fn listed() -> SharedCache {
        let shared = SharedCache::open_in_memory().expect("shared cache");
        link_check::replace_all(&shared, &parse_urlhaus_csv(CSV)).expect("replace");
        shared
    }

    fn verdict(shared: &SharedCache, url: &str, now: chrono::DateTime<Utc>) -> String {
        verdicts_for(vec![url.into()], shared, now)
            .remove(0)
            .verdict
    }

    /// Serve one canned HTTP response and return a URL pointing at it.
    async fn serve(response: impl Into<Vec<u8>>) -> reqwest::Url {
        let response = response.into();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let _ = sock.write_all(&response).await;
        });
        format!("http://{addr}/secret-key/recent.csv")
            .parse()
            .expect("url")
    }

    #[test]
    fn parses_the_export_and_skips_everything_else() {
        let rows = parse_urlhaus_csv(CSV);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].url, "http://evil.example.com/a,b.exe");
        assert_eq!(rows[0].threat, "malware_download");
        assert_eq!(rows[0].tags, "elf,mirai");
        assert!(rows[0].date_added > 0);

        for not_rows in [
            "<html><body>a,b,c,d,e,f,g</body></html>",
            "id,dateadded,url,url_status,last_online,threat,tags",
        ] {
            assert!(parse_urlhaus_csv(not_rows).is_empty(), "{not_rows}");
        }
    }

    #[test]
    fn unlisted_is_safe_only_with_a_filled_recent_snapshot() {
        let other = "https://example.org/";
        let listed = listed();
        assert_eq!(verdict(&listed, other, Utc::now()), "safe");
        assert_eq!(
            verdict(&listed, other, Utc::now() + Duration::hours(49)),
            "unknown"
        );

        let empty = SharedCache::open_in_memory().expect("shared cache");
        assert_eq!(verdict(&empty, other, Utc::now()), "unknown");
        link_check::replace_all(&empty, &[]).expect("replace");
        assert_eq!(verdict(&empty, other, Utc::now()), "unknown");
    }

    #[test]
    fn matches_in_an_old_snapshot_stay_unsafe() {
        let later = Utc::now() + Duration::days(60);
        let shared = listed();
        for url in [
            "http://evil.example.com/a,b.exe",
            "http://evil.example.com/other",
        ] {
            assert_eq!(verdict(&shared, url, later), "unsafe", "{url}");
        }
    }

    #[test]
    fn key_becomes_one_path_segment() {
        assert_eq!(
            urlhaus_csv_url("abc123").expect("url").as_str(),
            "https://urlhaus-api.abuse.ch/v2/files/exports/abc123/recent.csv"
        );
        assert_eq!(
            urlhaus_csv_url("a?b#c").expect("url").path(),
            "/v2/files/exports/a%3Fb%23c/recent.csv"
        );
        for bad in ["", ".", "..", "a/b", "a\\b", "a b", "a\nb", "ä"] {
            assert_eq!(
                urlhaus_csv_url(bad),
                Err(UrlhausError::InvalidKey),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn codes_match_the_serialised_form() {
        for e in [
            UrlhausError::NoKey,
            UrlhausError::InvalidKey,
            UrlhausError::KeyRejected,
            UrlhausError::Offline,
            UrlhausError::ServerError,
            UrlhausError::BadData,
            UrlhausError::Keychain,
            UrlhausError::Storage,
        ] {
            assert_eq!(serde_json::json!(e), serde_json::json!(e.code()));
        }
    }

    #[tokio::test]
    async fn refresh_stores_a_good_download() {
        let url = serve(format!(
            "HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n{CSV}",
            CSV.len()
        ))
        .await;
        let shared = SharedCache::open_in_memory().expect("shared cache");
        assert_eq!(refresh_urlhaus_from(url, &shared).await, Ok(1));
        assert_eq!(link_check::status(&shared).expect("status").total_urls, 1);
    }

    #[tokio::test]
    async fn refresh_unpacks_a_gzipped_download() {
        use std::io::Write;
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(CSV.as_bytes()).expect("compress");
        let body = gz.finish().expect("compress");
        let mut response = format!(
            "HTTP/1.1 200 OK\r\ncontent-encoding: gzip\r\ncontent-length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        response.extend(body);
        let url = serve(response).await;
        let shared = SharedCache::open_in_memory().expect("shared cache");
        assert_eq!(refresh_urlhaus_from(url, &shared).await, Ok(1));
    }

    #[tokio::test]
    async fn failed_refreshes_are_classified_and_keep_the_snapshot() {
        let shared = listed();
        for (head, body, expected) in [
            ("401 Unauthorized", "", UrlhausError::KeyRejected),
            ("410 Gone", "", UrlhausError::ServerError),
            (
                "302 Found\r\nlocation: http://127.0.0.1:1/",
                "",
                UrlhausError::ServerError,
            ),
            ("200 OK", "{}", UrlhausError::BadData),
            (
                "200 OK\r\ncontent-encoding: gzip",
                "not gzip",
                UrlhausError::BadData,
            ),
        ] {
            let url = serve(format!(
                "HTTP/1.1 {head}\r\ncontent-length: {}\r\n\r\n{body}",
                body.len()
            ))
            .await;
            assert_eq!(
                refresh_urlhaus_from(url, &shared).await,
                Err(expected),
                "{head}"
            );
        }

        // A connection lost halfway must not import half a list.
        let url = serve(format!(
            "HTTP/1.1 200 OK\r\ncontent-length: 99999\r\n\r\n{CSV}"
        ))
        .await;
        assert_eq!(
            refresh_urlhaus_from(url, &shared).await,
            Err(UrlhausError::Offline)
        );

        // Bind and drop, so nothing listens on the port any more.
        let closed = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .expect("addr");
        let url = format!("http://{closed}/secret-key/recent.csv")
            .parse()
            .expect("url");
        assert_eq!(
            refresh_urlhaus_from(url, &shared).await,
            Err(UrlhausError::Offline)
        );
        assert_eq!(link_check::status(&shared).expect("status").total_urls, 1);
    }
}

#[cfg(test)]
mod older_pages_tests {
    use super::*;
    use chrono::{TimeZone, Utc};

    /// `(uid, date)` rows; a higher date is newer.
    fn page(account_id: &str, rows: &[(u32, i64)], next_before_uid: u32) -> AccountOlderPage {
        let envelopes = rows
            .iter()
            .map(|&(uid, date)| {
                serde_json::from_value(serde_json::json!({
                    "uid": uid,
                    "folder": "INBOX",
                    "from": "a@example.com",
                    "subject": "s",
                    "date": Utc.timestamp_opt(date, 0).unwrap(),
                    "is_read": false,
                    "is_starred": false,
                    "account_id": account_id,
                }))
                .expect("envelope")
            })
            .collect();
        AccountOlderPage {
            account_id: account_id.into(),
            envelopes,
            next_before_uid,
        }
    }

    fn uids(page: &OlderEnvelopesPage) -> Vec<(&str, u32)> {
        page.envelopes
            .iter()
            .map(|e| (e.account_id.as_str(), e.uid))
            .collect()
    }

    #[test]
    fn single_account_passes_through() {
        let out = merge_older_pages(vec![page("a", &[(9, 90), (8, 80)], 8)], 2);
        assert_eq!(uids(&out), [("a", 9), ("a", 8)]);
        assert_eq!(out.next_before_uid["a"], 8);
        assert!(out.has_more);
    }

    /// Rows the limit cuts off must be fetched again by the next page.
    #[test]
    fn cursor_stops_at_rows_cut_by_the_limit() {
        let busy = page("busy", &[(50, 500), (49, 490), (48, 480)], 48);
        let quiet = page("quiet", &[(7, 100)], 1);
        let out = merge_older_pages(vec![busy, quiet], 2);
        assert_eq!(uids(&out), [("busy", 50), ("busy", 49)]);
        assert_eq!(out.next_before_uid["busy"], 49);
        assert_eq!(out.next_before_uid["quiet"], 8);
        assert!(out.has_more);
    }

    /// A page emptied by pending local moves isn't the end of the folder.
    #[test]
    fn empty_page_with_cursor_left_has_more() {
        assert!(merge_older_pages(vec![page("a", &[], 40)], 50).has_more);
        assert!(!merge_older_pages(vec![page("a", &[], 1)], 50).has_more);
    }
}

#[cfg(test)]
mod move_cache_tests {
    use super::*;

    fn cache_with(uids: &[u32]) -> Cache {
        let cache = Cache::open_in_memory().expect("in-memory cache");
        let rows: Vec<EmailEnvelope> = uids
            .iter()
            .map(|uid| {
                serde_json::from_value(serde_json::json!({
                    "uid": uid, "folder": "INBOX", "from": "a@example.com",
                    "subject": "s", "date": "2026-01-01T00:00:00Z",
                    "is_read": true, "is_starred": false,
                }))
                .expect("minimal envelope")
            })
            .collect();
        cache.upsert_envelopes_for_account("acc", &rows).unwrap();
        cache
    }

    fn visible(cache: &Cache) -> Vec<u32> {
        let mut uids: Vec<u32> = cache
            .get_envelopes("acc", "INBOX", 50)
            .unwrap()
            .iter()
            .map(|e| e.uid)
            .collect();
        uids.sort_unstable();
        uids
    }

    #[test]
    fn moving_hides_rows_and_success_removes_them() {
        let cache = cache_with(&[1, 2, 3]);
        hide_for_move(&cache, "acc", "INBOX", &[1, 3], "Archive");
        assert_eq!(visible(&cache), [2]);

        settle_move(&cache, "acc", "INBOX", &[1, 3], true);
        assert_eq!(cache.list_envelope_uids("acc", "INBOX").unwrap(), [2]);
    }

    #[test]
    fn failed_move_brings_every_row_back() {
        let cache = cache_with(&[1, 2, 3]);
        hide_for_move(&cache, "acc", "INBOX", &[1, 3], "Archive");
        settle_move(&cache, "acc", "INBOX", &[1, 3], false);
        assert_eq!(visible(&cache), [1, 2, 3]);
    }
}
