//! The long-running loops the shell spawns at startup (#476).
//!
//! Each one takes an [`AppContext`](crate::state::AppContext) and runs
//! until the process exits: mail polling, event / message reminders,
//! outbox draining, settings sync, and the URLhaus refresh.

use std::sync::Arc;
use std::time::Duration;
use unkai_core::UnkaiError;
use unkai_core::models::CalendarEvent;
use unkai_store::Cache;
use unkai_store::SharedCache;
use unkai_store::account_store;
use unkai_store::link_check;
use unkai_store::nextcloud_store;
use unkai_store::settings_bundle;
use unkai_store::settings_sync;

use crate::compose::try_drain_outbox_entry;
use crate::mail::{
    UrlhausError, check_mail_now_inner, fetch_folders, fetch_message_inner, refresh_urlhaus_inner,
    verify_pending_signatures,
};
use crate::notify::{EventReminderPayload, MessageReminderPayload};
use crate::settings::{UNKAI_SETTINGS_DIR, UNKAI_SETTINGS_FILE};
use crate::state::{AppContext, ReminderTurn};
use crate::state::{SharedLocalStorage, SharedSettings};
use crate::support::nextcloud_session;
use crate::system::UNKAI_TEMP_ROOT;

/// Minimum enforced sync interval — guards against a hand-edited
/// `app_settings.json` DOSing the user's mail server.
pub const MIN_SYNC_INTERVAL_SECS: u64 = 30;

/// The folder lists are first refreshed this long after the start, so the
/// inbox and the folder on screen have the connection to themselves.
const FOLDER_COUNTS_DELAY: Duration = Duration::from_secs(30);

/// Pause between two refreshes of the folder lists.  IMAP needs a command
/// per folder for it.
const FOLDER_COUNTS_PAUSE: Duration = Duration::from_secs(15 * 60);

/// How often the outbox is searched for mail whose next attempt is due.
const OUTBOX_TICK_SECS: u64 = 30;

// ── Talk-join reminders (issue #123) ──────────────────────────
//
// Goal: fire a desktop notification ahead of any calendar event
// whose VALARM lead time has just elapsed (issues #123 + #203).
// Lead time is taken from the event's own `VALARM` reminders so
// the user controls timing per-event.  Runs on the fixed tick of
// `reminder_loop`, never on the mail polling, which the user can
// slow down or switch off.  In-memory dedupe keys off
// `(occurrence, minutes_before)` so a second tick within the firing
// window doesn't double-toast.
//
// Two settings flags gate the scanner per event:
//   * `meeting_reminders_enabled` — for events that carry a
//     meeting URL (Talk / Zoom / Meet / Teams / Jitsi / …).
//   * `calendar_reminders_enabled` — for events without one.
// Keeping them separate lets users mute one stream without
// silencing the other (e.g. "remind me about meetings but
// don't nag me about every event with an alarm").

/// Lead time in seconds we'll widen the firing window by, on
/// each side of the reminder's exact moment.  Three ticks, so a
/// slow one doesn't miss the reminder entirely.
pub const EVENT_REMINDER_FIRE_TOLERANCE_SECS: i64 = 90;

/// Pull the first plausible meeting URL out of an event's body
/// text — Nextcloud Talk, Zoom, Teams, Google Meet, Webex, Jitsi,
/// etc.  Any HTTP(S) URL counts; we don't try to be smart about
/// which platform it points at because that ages badly (every
/// quarter brings a new conferencing service).
///
/// Searched fields, in priority order: `URL` (canonical), then
/// `LOCATION` (a common place for join links), then
/// `DESCRIPTION` (where pasted "click to join" links land).
pub fn extract_meeting_url(event: &CalendarEvent) -> Option<String> {
    fn extract_from(s: &str) -> Option<String> {
        // Walk word by word so the trailing punctuation in
        // pasted plain-text bodies ("…click here: <url>.")
        // doesn't end up baked into the captured URL.
        for token in s.split_whitespace() {
            let url = token.trim_matches(|c: char| {
                c == '<'
                    || c == '>'
                    || c == '"'
                    || c == '\''
                    || c == ','
                    || c == '.'
                    || c == ';'
                    || c == ')'
                    || c == '('
            });
            if url.starts_with("http://") || url.starts_with("https://") {
                return Some(url.to_string());
            }
        }
        None
    }
    let url_field = event.url.as_deref().unwrap_or("");
    let loc_field = event.location.as_deref().unwrap_or("");
    let desc_field = event.description.as_deref().unwrap_or("");
    extract_from(url_field)
        .or_else(|| extract_from(loc_field))
        .or_else(|| extract_from(desc_field))
}

/// Scan upcoming events for ones whose VALARM lead time we've
/// just reached, and emit an `event-reminder` event for each
/// match (gated per-event by the user's two reminder settings —
/// `meeting_reminders_enabled` for events with a meeting URL,
/// `calendar_reminders_enabled` for events without).  Called
/// from [`reminder_loop`]; cheap because it reads from the local
/// cache only.
pub async fn check_event_reminders_inner(ctx: &AppContext) -> Result<(), UnkaiError> {
    use chrono::Utc;

    let settings = &ctx.settings;
    let (meetings_on, calendar_on) = {
        let s = settings.read().await;
        (s.meeting_reminders_enabled, s.calendar_reminders_enabled)
    };
    if !meetings_on && !calendar_on {
        return Ok(());
    }

    // Build the list of calendars whose events should trigger a
    // reminder: every non-hidden, non-muted calendar across every
    // connected NC account.  Mirrors the visibility the user
    // already chose for the agenda grid; muting a calendar there
    // also silences its Talk reminders.
    let cache = &ctx.cache;
    let nc_accounts = nextcloud_store::load_accounts(cache).unwrap_or_default();
    let mut calendar_ids: Vec<String> = Vec::new();
    for acc in &nc_accounts {
        if let Ok(list) = cache.list_calendars(&acc.id) {
            for c in list {
                if !c.hidden && !c.muted {
                    calendar_ids.push(c.id);
                }
            }
        }
    }
    if calendar_ids.is_empty() {
        return Ok(());
    }

    // Window: from now back ~tolerance (so a tick that just
    // crossed the reminder time still catches it) forward 7 days
    // (covers reminders up to "1 week before", the largest
    // preset the editor offers — #236).  An event whose 1-week
    // reminder is approaching has its `start` 7 days from now,
    // so the cache filter must include events that far ahead or
    // the reminder never fires.  Cheap: same per-calendar
    // expansion path the agenda grid already runs, just with a
    // wider date range.
    let now = Utc::now();
    let tolerance = chrono::Duration::seconds(EVENT_REMINDER_FIRE_TOLERANCE_SECS);
    let range_start = now - tolerance;
    let range_end = now + chrono::Duration::days(7) + tolerance;

    let input = match cache.list_events_for_expansion(&calendar_ids, range_start, range_end) {
        Ok(i) => i,
        Err(e) => {
            tracing::warn!("talk-reminder scan: list_events_for_expansion failed: {e}");
            return Ok(());
        }
    };

    // Re-run the same RRULE expansion the agenda grid uses so
    // the recurring-event case is handled once, here, instead of
    // duplicated.
    let events = unkai_caldav::expand_events(
        input.singletons,
        &input.masters,
        &input.overrides,
        &input.time_zones,
        range_start,
        range_end,
    );

    let state = &ctx.reminders;
    let started = now - tolerance;
    // Forget what belongs to occurrences that have started.
    state.retain(
        &events
            .iter()
            .filter(|e| e.start > started)
            .map(occurrence_key)
            .collect(),
    );

    for ev in &events {
        if ev.start <= started {
            continue;
        }
        let meeting_url = extract_meeting_url(ev);
        // Per-event gate.  Events with a meeting URL ride the
        // `meeting_reminders_enabled` flag; everything else
        // rides `calendar_reminders_enabled`.  Either flag being
        // off silences just that bucket.
        let gate_open = if meeting_url.is_some() {
            meetings_on
        } else {
            calendar_on
        };
        if !gate_open {
            continue;
        }
        let key = occurrence_key(ev);
        let fire = |minutes_before: i32| {
            ctx.ui.event_reminder(&EventReminderPayload {
                event_id: ev.id.clone(),
                key: key.clone(),
                summary: ev.summary.clone(),
                start: ev.start,
                end: ev.end,
                location: ev.location.clone(),
                attendees: ev.attendees.iter().map(|a| a.email.clone()).collect(),
                meeting_url: meeting_url.clone(),
                minutes_before,
            });
            tracing::info!("event-reminder fired: {key} ({minutes_before} min before)");
        };

        match state.check(&key, now) {
            ReminderTurn::Silent => {}
            // Stands in for the event's own reminders on this scan.
            ReminderTurn::SnoozeOver => {
                fire(((ev.start - now).num_seconds().max(0) / 60) as i32);
            }
            ReminderTurn::Normal => {
                for reminder in &ev.reminders {
                    let minutes = reminder.trigger_minutes_before;
                    // Negative `minutes_before` means "after start" — out
                    // of scope for a join reminder, skip silently.
                    if minutes < 0 {
                        continue;
                    }
                    let fire_at = ev.start - chrono::Duration::minutes(minutes as i64);
                    // Never before the requested moment, but a bit late
                    // is fine.
                    let elapsed = (now - fire_at).num_seconds();
                    if (0..=EVENT_REMINDER_FIRE_TOLERANCE_SECS).contains(&elapsed)
                        && state.first_time(&key, minutes)
                    {
                        fire(minutes);
                    }
                }
            }
        }
    }

    Ok(())
}

/// Names one occurrence of an event: its UID and its start.
///
/// Dismissing or snoozing it must not silence the rest of a series, nor
/// the same event after it was moved.  Without the calendar, so an event
/// that is in two of them reminds only once.  The cached ID is
/// `{nc_id}::{cal_path}::{uid}`, with a suffix for an occurrence.
fn occurrence_key(event: &CalendarEvent) -> String {
    let uid = event.id.split("::").nth(2).unwrap_or(&event.id);
    format!("{uid}@{}", event.start.timestamp())
}

// ── Message reminders (#415) ────────────────────────────────────
//
// Unlike calendar reminders — whose fire times derive from VALARMs
// on cached events — a message reminder is a single user-chosen
// moment persisted straight into the `messages.reminder_at` column.
// That gives restart-survival for free: the scanner asks the DB
// "anything elapsed?" on every tick, so a reminder that came due
// while the app was closed fires (late) on the first tick after
// the next launch instead of being lost.  No in-memory dedupe
// state is needed either — firing *clears the column*, which is
// the dedupe.

/// Tick length for the reminder scanners.  Deliberately their own
/// loop rather than riding `background_sync_loop`: the sync
/// interval is user-configurable (and sync can be disabled
/// entirely), but a reminder the user explicitly set should fire
/// within moments of its chosen time regardless of how mail
/// polling is configured.  Both scans only read the local database.
pub const REMINDER_TICK_SECS: u64 = 30;

/// One scan: emit a `message-reminder` event for every elapsed
/// reminder, then clear each fired row's `reminder_at`.  Clearing
/// only happens after a successful emit — if the emit fails the
/// row stays put and the next tick retries, which errs on the
/// side of a duplicate toast over a silently lost reminder.
pub async fn check_message_reminders_inner(ctx: &AppContext) -> Result<(), UnkaiError> {
    let now = chrono::Utc::now().timestamp();
    let due = {
        let cache = &ctx.cache;
        cache
            .due_message_reminders(now)
            .map_err(|e| UnkaiError::Other(format!("due_message_reminders failed: {e}")))?
    };
    for r in due {
        let payload = MessageReminderPayload {
            account_id: r.account_id.clone(),
            folder: r.folder.clone(),
            uid: r.uid,
            from: r.from,
            subject: r.subject,
        };
        if let Err(e) = ctx.ui.message_reminder(&payload) {
            tracing::warn!("failed to emit message-reminder event: {e}");
            continue;
        }
        let cache = &ctx.cache;
        if let Err(e) = cache.set_message_reminder(&r.account_id, &r.folder, r.uid, None) {
            tracing::warn!(
                "failed to clear fired reminder for {}/{}/{}: {e}",
                r.account_id,
                r.folder,
                r.uid,
            );
        }
    }
    Ok(())
}

/// Dedicated fixed-cadence loop for the reminders of messages and
/// events.
pub async fn reminder_loop(ctx: AppContext) {
    tracing::info!("reminder loop started");
    loop {
        tokio::time::sleep(Duration::from_secs(REMINDER_TICK_SECS)).await;
        if let Err(e) = check_message_reminders_inner(&ctx).await {
            tracing::warn!("check_message_reminders_inner failed: {e}");
        }
        if let Err(e) = check_event_reminders_inner(&ctx).await {
            tracing::warn!("check_event_reminders_inner failed: {e}");
        }
    }
}

/// Sends what waits in the outbox (#276).  Not part of the mail polling:
/// a mail the user sent has to go out even if that is switched off.
pub async fn outbox_loop(ctx: AppContext) {
    loop {
        tokio::time::sleep(Duration::from_secs(OUTBOX_TICK_SECS)).await;
        drain_outbox_sweep(&ctx).await;
    }
}

/// Launch-time message-body prerender (#178).
///
/// For every configured account, fetch the bodies of the newest INBOX
/// envelopes that don't yet have a cached body.  The user clicking
/// any of those messages then reads from disk instead of paying for
/// an IMAP round-trip — eliminates the "open mail → blank pane →
/// content appears" beat on a fresh launch.
///
/// Bounded to `PRERENDER_LIMIT` per account so a brand-new install
/// (every envelope missing a body) doesn't drown the launch in
/// FETCHes.  Accounts run concurrently; within an account we go
/// sequentially because each `fetch_message_inner` opens its own
/// IMAP connection and we don't want N parallel auths against the
/// same server.
pub async fn prerender_inboxes_on_launch(ctx: &AppContext) {
    /// Ten messages per account is a sweet spot — covers the
    /// usually-visible top of the inbox without ballooning the
    /// launch into a body-sync.  Tuning knob if real-world usage
    /// suggests otherwise.
    const PRERENDER_LIMIT: u32 = 10;

    let cache = &ctx.cache;
    let accounts = account_store::load_accounts(cache).unwrap_or_default();

    let mut handles = Vec::new();
    for account in accounts {
        let cache = ctx.cache.clone();
        handles.push(tokio::spawn(async move {
            let uids = match cache.get_envelopes_missing_body(&account.id, "INBOX", PRERENDER_LIMIT)
            {
                Ok(v) => v,
                Err(e) => {
                    tracing::warn!(
                        "prerender: failed to list missing bodies for '{}': {e}",
                        account.id,
                    );
                    return;
                }
            };
            if uids.is_empty() {
                return;
            }
            tracing::info!(
                "prerender: warming {} message body/bodies for '{}'",
                uids.len(),
                account.id,
            );
            for uid in uids {
                if let Err(e) = fetch_message_inner(&account.id, "INBOX", uid, &cache, &cache).await
                {
                    tracing::debug!(
                        "prerender: fetch_message_inner({}, INBOX, {uid}) failed: {e}",
                        account.id,
                    );
                }
            }
        }));
    }
    for h in handles {
        let _ = h.await;
    }
}

/// Whether the user wants background sync, and how often.
async fn sync_settings(ctx: &AppContext) -> (bool, Duration) {
    let s = ctx.settings.read().await;
    (
        s.background_sync_enabled,
        Duration::from_secs(s.background_sync_interval_secs.max(MIN_SYNC_INTERVAL_SECS)),
    )
}

/// Keeps the unread counts of all folders current (#742).  [`background_sync_loop`]
/// only looks at the inbox, and the mail itself is loaded when a folder is
/// opened.
pub async fn folder_counts_loop(ctx: AppContext) {
    tokio::time::sleep(FOLDER_COUNTS_DELAY).await;
    loop {
        let (enabled, interval) = sync_settings(&ctx).await;
        if enabled {
            refresh_folder_counts(&ctx).await;
        }
        // Who wants less traffic than this gets less.
        tokio::time::sleep(interval.max(FOLDER_COUNTS_PAUSE)).await;
    }
}

/// One account after the other, to keep it to one connection.
async fn refresh_folder_counts(ctx: &AppContext) {
    for account in account_store::load_accounts(&ctx.cache).unwrap_or_default() {
        if let Err(e) = fetch_folders(account.id.clone(), &ctx.cache, ctx.ui.as_ref()).await {
            tracing::warn!("folder counts of '{}' not refreshed: {e}", account.id);
        }
    }
}

/// Periodic poll. Re-reads the settings snapshot each tick so the user
/// can toggle sync on/off or change the interval and have it take
/// effect on the next cycle without restarting the loop.
pub async fn background_sync_loop(ctx: AppContext) {
    tracing::info!("background sync loop started");

    // #644: the first poll only happens after a full interval, so run
    // the signature check once now.  Mail that arrived while the app
    // was closed gets its badge without waiting.  Skipped when
    // background sync is off, since it downloads mail too.
    if ctx.settings.read().await.background_sync_enabled {
        verify_pending_signatures(&ctx).await;
    }

    loop {
        let (enabled, interval) = sync_settings(&ctx).await;

        tokio::time::sleep(interval).await;

        if !enabled {
            continue;
        }
        if let Err(e) = check_mail_now_inner(&ctx).await {
            tracing::warn!("background check_mail_now_inner failed: {e}");
        }
    }
}

/// Try every mail in the outbox that is due again.  One after the other,
/// to keep it to one SMTP connection.
pub async fn drain_outbox_sweep(ctx: &AppContext) {
    let due = match ctx.cache.due_outbox_ids(chrono::Utc::now().timestamp()) {
        Ok(ids) => ids,
        // Normal while the profile is locked.
        Err(e) => return tracing::debug!("can't read the outbox: {e}"),
    };
    for id in due {
        try_drain_outbox_entry(ctx.ui.as_ref(), &ctx.cache, id).await;
    }
}

/// One push attempt.  Best-effort folder creation, then PUT.
/// Folder creates are intentionally swallowed because
/// `create_directory` returns `UnkaiError::Nextcloud` for the
/// idempotent "folder already exists" case — it's not actually
/// an error from our perspective.
pub async fn push_settings_to_nc(
    cache: &Cache,
    app_settings_file: &std::path::Path,
    local_storage: std::collections::HashMap<String, String>,
    nc_id: &str,
) -> Result<(), UnkaiError> {
    let bundle = settings_bundle::build_bundle(cache, app_settings_file, local_storage)?;
    let json = settings_bundle::serialise(&bundle)?;

    let session = nextcloud_session(cache, nc_id).await?;

    // Idempotent folder creates.  The Office viewer code already
    // ensures `/Unkai Mail` for the temp area, but a user who
    // hasn't opened any Office attachments won't have triggered
    // that path yet — we make sure both rungs of the hierarchy
    // exist before the PUT.
    for dir in [UNKAI_TEMP_ROOT, UNKAI_SETTINGS_DIR] {
        unkai_nextcloud::ensure_directory(&session, dir).await?;
    }

    unkai_nextcloud::upload_file(
        &session,
        UNKAI_SETTINGS_FILE,
        json.into_bytes(),
        Some("application/json"),
    )
    .await?;
    Ok(())
}

/// Auto-sync worker.  Wakes on either a `notify_one()` from a
/// settings-changed event or a 5-minute periodic tick (the retry
/// path for "user changed a setting while offline and never
/// changed another"), and pushes the bundle to the configured NC
/// account if one is set.  Failures keep `pending=true` so the
/// next opportunity tries again.
pub async fn settings_sync_worker(
    ctx: AppContext,
    local_storage: SharedLocalStorage,
    notify: Arc<tokio::sync::Notify>,
) {
    use tokio::time::{Duration, MissedTickBehavior, interval, sleep};

    // The worker reads/writes its profile's settings_sync.json for
    // its whole lifetime (#531/#533) — the profile rides in on the
    // context, like every other loop.
    let cache = ctx.cache.clone();
    let sync_file = ctx.profile.settings_sync_file();

    let mut retry_tick = interval(Duration::from_secs(300));
    retry_tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    // The first `tick()` returns immediately — burn it so the
    // periodic path doesn't fire on launch.  A push left over from
    // last time goes out when the first window reports its snapshot.
    retry_tick.tick().await;

    loop {
        tokio::select! {
            _ = notify.notified() => {
                // Debounce: a burst of changes (e.g. dragging
                // the UI scale slider) coalesces into one push.
                sleep(Duration::from_secs(2)).await;
            }
            _ = retry_tick.tick() => {
                // Periodic retry — only meaningful if we have
                // something to flush, so peek the disk state.
                let state = settings_sync::load_state(&sync_file).unwrap_or_default();
                if !state.pending || state.target_nc_id.is_none() {
                    continue;
                }
            }
        }

        // Read the disk state fresh; the user may have flipped
        // the toggle off between the wake and now.
        let state = match settings_sync::load_state(&sync_file) {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!("settings_sync load_state failed: {e}");
                continue;
            }
        };
        let Some(target) = state.target_nc_id.clone() else {
            // Sync turned off — clear any stale pending flag so
            // a re-enable doesn't immediately fire a stale push.
            set_pending(&sync_file, None, false);
            continue;
        };

        // Without the snapshot, that part of the backup would be lost.
        // The first window that opens reports it and wakes us again.
        let Some(snapshot) = local_storage.read().await.clone() else {
            set_pending(&sync_file, Some(&target), true);
            continue;
        };
        match push_settings_to_nc(&cache, &ctx.profile.app_settings_file(), snapshot, &target).await
        {
            Ok(()) => {
                tracing::info!("Settings bundle synced to Nextcloud '{target}'");
                set_pending(&sync_file, Some(&target), false);
            }
            Err(e) => {
                // Silent in the UI; warn-level in the log so a
                // developer chasing "why isn't my NC backup
                // updating" can see what went wrong.
                tracing::warn!("Settings sync to '{target}' failed (will retry later): {e}");
                set_pending(&sync_file, Some(&target), true);
            }
        }
    }
}

/// Note whether `target` still misses a change.  Does nothing if the
/// user chose another target since.
fn set_pending(sync_file: &std::path::Path, target: Option<&str>, pending: bool) {
    let saved = settings_sync::update_state(sync_file, |state| {
        if state.target_nc_id.as_deref() == target {
            state.pending = pending;
        }
    });
    if let Err(e) = saved {
        tracing::warn!("can't save the state of the settings sync: {e}");
    }
}

/// Snapshot provider for [`urlhaus_refresh_worker`]'s toggle gate:
/// returns the settings handle of every currently-open profile
/// context.  A closure rather than a concrete registry type because
/// the registry lives in the desktop shell — this crate stays
/// Tauri-free (#476).  Called on every decision point so profiles
/// opened or deleted mid-run are picked up naturally.
pub type ProfileSettingsSnapshot = Arc<dyn Fn() -> Vec<SharedSettings> + Send + Sync>;

/// Background refresh worker — **one per process** since #532, not
/// one per profile: the snapshot lives in the machine-level
/// `shared.db`, so a second profile no longer means a second hourly
/// download.  Driven by an hourly tick plus a startup-time decision:
/// if the shared snapshot is empty or older than 24 h, refresh
/// immediately; otherwise wait.
///
/// Without an abuse.ch Auth-Key (machine-scoped, OS keychain) every
/// refresh is a quiet no-op until the user enters one in Settings.
///
/// The `link_check_enabled` master toggle is a per-profile setting,
/// so the machine-level gate is its natural lift: refresh while
/// **any** open profile has the checker on, sleep only when every
/// profile has it off.  (Each profile's lookup path still honours
/// its own toggle — `check_urls` returns "off" verdicts without
/// touching the shared DB.)
pub async fn urlhaus_refresh_worker(shared: SharedCache, profiles: ProfileSettingsSnapshot) {
    use tokio::time::{Duration, MissedTickBehavior, interval};

    // "Any open profile wants the checker" — the per-tick gate.
    // Snapshots the handle list first (sync, cheap) and awaits the
    // settings locks outside the provider call.
    async fn any_profile_enabled(profiles: &ProfileSettingsSnapshot) -> bool {
        for settings in profiles() {
            if settings.read().await.link_check_enabled {
                return true;
            }
        }
        false
    }

    // Initial decision based on the on-disk snapshot.  We
    // intentionally do *not* gate the staleness *check* on the
    // toggle: a user who turned the feature off probably wants the
    // pre-existing list scrubbed too, but we also don't want
    // to re-download on every restart for a feature they
    // disabled.  Compromise: only the "stale" path triggers an
    // initial refresh, and that path still respects the toggle.
    let stale = match link_check::status(&shared) {
        Ok(s) => match s.last_refreshed_at {
            None => true, // never refreshed
            Some(ts) => {
                let age = chrono::Utc::now().signed_duration_since(ts).num_hours();
                age >= 24 || s.total_urls == 0
            }
        },
        Err(_) => true,
    };
    if stale && any_profile_enabled(&profiles).await {
        refresh_urlhaus_logged(&shared).await;
    }

    let mut tick = interval(Duration::from_secs(60 * 60));
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    // Burn the immediate first tick so we don't stack on top
    // of the startup refresh above.
    tick.tick().await;

    loop {
        tick.tick().await;
        if !any_profile_enabled(&profiles).await {
            continue;
        }
        refresh_urlhaus_logged(&shared).await;
    }
}

async fn refresh_urlhaus_logged(shared: &SharedCache) {
    match refresh_urlhaus_inner(shared).await {
        Ok(_) => {}
        // A normal state, not worth an hourly warning.
        Err(UrlhausError::NoKey) => {
            tracing::debug!("URLhaus refresh skipped: no abuse.ch Auth-Key stored");
        }
        Err(e) => tracing::warn!("URLhaus refresh failed (will retry next tick): {e}"),
    }
}
