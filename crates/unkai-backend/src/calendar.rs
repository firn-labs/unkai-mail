//! Calendar logic the app and the MCP server share: reading events,
//! changing them, answering invites, and who is busy when.

use serde::Serialize;
use unkai_caldav::{BusyKind, NewSeries, RawEvent, WriteOutcome};
use unkai_core::UnkaiError;
use unkai_core::models::{CalendarEvent, NextcloudAccount};
use unkai_nextcloud::{Session, resolve_organizer};
use unkai_store::cache::{CalendarEventRow, CalendarEventServerHandle};
use unkai_store::{Cache, account_store, credentials};

use crate::dav_write::{dav_create_event_for, dav_create_event_with};
use crate::nextcloud::load_nextcloud_account;
use crate::server_answers;

/// Pull events out of the local cache for `calendar_ids` over
/// `[range_start, range_end)`, recurrence-expanded.  Shared by
/// `get_cached_events` (the calendar grid) and
/// `get_attendee_availability` (the planner's local-cache scan
/// for external attendees).
///
/// Mirrors the expansion pipeline documented on `get_cached_events`:
/// singletons + recurring masters + overrides → expand each master
/// against its overrides → sorted chronological list.
pub fn expand_calendar_events_in_range(
    cache: &Cache,
    calendar_ids: &[String],
    range_start: chrono::DateTime<chrono::Utc>,
    range_end: chrono::DateTime<chrono::Utc>,
) -> Result<Vec<CalendarEvent>, UnkaiError> {
    let input = cache
        .list_events_for_expansion(calendar_ids, range_start, range_end)
        .map_err(UnkaiError::from)?;

    let mut out = unkai_caldav::expand_events(
        input.singletons,
        &input.masters,
        &input.overrides,
        &input.time_zones,
        range_start,
        range_end,
    );
    out.sort_by_key(|e| e.start);
    Ok(out)
}

/// Bring one cached calendar up to date. Returns how many events are new
/// or changed, and how many are gone.
pub async fn sync_calendar_of(
    account: &NextcloudAccount,
    app_password: &str,
    calendar_id: &str,
    path: &str,
    ctag: Option<&str>,
    cache: &Cache,
) -> Result<(u32, u32), UnkaiError> {
    if server_answers::sync_unsupported(cache, &account.id, path) {
        return Ok((0, 0));
    }
    let prev_token = cache
        .get_calendar_sync_state(calendar_id)
        .ok()
        .flatten()
        .and_then(|s| s.sync_token);
    let mut delta = unkai_caldav::sync_calendar(
        path,
        &account.username,
        app_password,
        prev_token.as_deref(),
        &account.trusted_certs,
    )
    .await?;
    server_answers::note_sync(cache, &account.id, path, delta.unsupported);
    delta.add_missing(|| cache.event_hrefs(calendar_id))?;

    // One `RawEvent` can carry several VEVENTs (master + overrides
    // at the same href). Flatten into one store row per VEVENT so
    // the range query sees them individually. `ics_raw` is cloned
    // onto every row from the same href — the raw blob stays
    // identical, and the store is optimised for per-row reads,
    // not per-href grouping.
    let upserts: Vec<CalendarEventRow> = delta.upserts.iter().flat_map(raw_event_to_rows).collect();
    cache.apply_event_delta(
        calendar_id,
        &upserts,
        &delta.deleted_hrefs,
        delta.new_sync_token.as_deref(),
        ctag,
    )?;
    Ok((upserts.len() as u32, delta.deleted_hrefs.len() as u32))
}

/// First and last instant of an all-day event that covers these days.
/// `build_ics` recognises all-day events by exactly this shape.
pub fn all_day_range(
    first: chrono::NaiveDate,
    last: chrono::NaiveDate,
) -> (chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>) {
    let end = last.and_time(chrono::NaiveTime::MIN) + chrono::Duration::seconds(86_399);
    (
        first.and_time(chrono::NaiveTime::MIN).and_utc(),
        end.and_utc(),
    )
}

/// Save a new event, whose `id` is a fresh UID.  With attendees the
/// server sends the invitations right away.  Leaves the cache alone, see
/// [`raw_event_to_rows`].
pub async fn create_event_of(
    account: &NextcloudAccount,
    calendar_path: &str,
    event: CalendarEvent,
) -> Result<RawEvent, UnkaiError> {
    // Local sources can't (and needn't) ask who the organizer is (#413).
    let password = app_password_of(account)?;
    let (email, name) = resolve_organizer(account, &password, !event.attendees.is_empty()).await;
    let ics = unkai_caldav::build_ics(&event, Some(&email), name.as_deref());
    // The path is an absolute URL already, discovery stores it that way.
    let outcome = dav_create_event_for(account, calendar_path, &event.id, &ics).await?;
    Ok(RawEvent {
        href: outcome.href,
        etag: outcome.etag,
        ics_raw: ics,
        events: vec![event],
    })
}

/// The address the user answers this invite with.
///
/// Nextcloud only sends the reply if its own profile address, the
/// `ATTENDEE` line and the account in its mail app fit together, so a
/// single source isn't enough.  In this order: `hint` (the address the
/// invite was sent to), the profile address, all mail accounts, and the
/// made-up fallback.  The first one that was invited wins.  If none was,
/// for example with an alias, it is the profile address, which the server
/// is most likely to recognise.
pub async fn answering_address(
    account: &NextcloudAccount,
    app_password: &str,
    hint: Option<&str>,
    ics: &str,
    cache: &Cache,
) -> String {
    let mut candidates: Vec<String> = hint.map(|h| h.trim().to_string()).into_iter().collect();
    // Only a real Nextcloud has a profile (#413).
    let profile_email = if account.is_nextcloud() {
        let profile = async {
            let session = Session::new(account, app_password)?;
            unkai_nextcloud::fetch_current_user(&session).await
        };
        profile
            .await
            .inspect_err(|e| tracing::warn!("RSVP: NC user-profile lookup failed ({e})"))
            .ok()
            .and_then(|p| p.email)
    } else {
        None
    };
    candidates.extend(profile_email.clone());
    if let Ok(accounts) = account_store::load_accounts(cache) {
        candidates.extend(accounts.into_iter().map(|a| a.email));
    }
    candidates.push(account.fallback_organizer().0);
    candidates.retain(|c| !c.trim().is_empty());

    let invited: std::collections::HashSet<String> = unkai_caldav::parse_ics(ics)
        .unwrap_or_default()
        .into_iter()
        .flat_map(|e| e.attendees)
        .map(|a| a.email.to_ascii_lowercase())
        .collect();
    candidates
        .iter()
        .find(|c| invited.contains(&c.to_ascii_lowercase()))
        .cloned()
        .or(profile_email)
        .or_else(|| candidates.into_iter().next())
        .unwrap_or_else(|| account.fallback_organizer().0)
}

/// Write the user's answer into an event that is on the calendar.
///
/// Only the user's own line changes.  With any other difference the
/// server saves the event, but doesn't send the reply.
pub async fn answer_event(
    account: &NextcloudAccount,
    app_password: &str,
    event_id: &str,
    address: &str,
    partstat: &str,
    cache: &Cache,
) -> Result<(), UnkaiError> {
    let written = change_event_of(account, app_password, event_id, cache, &|handle| {
        Ok(Some(unkai_caldav::ical::surgical_set_partstat(
            &handle.ics_raw,
            address,
            partstat,
            true,
        )))
    })
    .await?;
    match written {
        Some(_) => Ok(()),
        None => Err(UnkaiError::Other("The event is gone".into())),
    }
}

/// What to write in place of an event's object.  `None` deletes it.
pub type EventChange<'a> =
    dyn Fn(&CalendarEventServerHandle) -> Result<Option<String>, UnkaiError> + Sync + 'a;

/// Change the object an event is stored in, on the server and in the
/// cache.
///
/// If it changed on the server in the meantime, this gets the new version
/// and runs `change` again on that.  So `change` has to work on the text
/// it is given and never bring one of its own.
///
/// Returns what was written, `None` after deleting.
pub async fn change_event_of(
    account: &NextcloudAccount,
    app_password: &str,
    event_id: &str,
    cache: &Cache,
    change: &EventChange<'_>,
) -> Result<Option<(WriteOutcome, String)>, UnkaiError> {
    let change = |handle: &CalendarEventServerHandle| {
        Ok(ObjectChange {
            body: change(handle)?,
            new_series: None,
        })
    };
    let written = change_series_of(account, app_password, event_id, cache, &change).await?;
    Ok(written.object)
}

/// What to write in place of an object, and beside it.
pub struct ObjectChange {
    /// `None` deletes the object.
    pub body: Option<String>,
    /// A series that was split off and becomes an object of its own.
    pub new_series: Option<NewSeries>,
}

pub struct ChangeWritten {
    /// `None` after deleting.
    pub object: Option<(WriteOutcome, String)>,
    /// The event ID of the series that was split off.
    pub new_series_id: Option<String>,
}

/// Like [`change_event_of`], for a change that can divide a series in two.
pub async fn change_series_of(
    account: &NextcloudAccount,
    app_password: &str,
    event_id: &str,
    cache: &Cache,
    change: &(dyn Fn(&CalendarEventServerHandle) -> Result<ObjectChange, UnkaiError> + Sync),
) -> Result<ChangeWritten, UnkaiError> {
    let mut handle = load_event_handle(cache, event_id)?;
    let mut new = change(&handle)?;
    let mut result = write_change(account, app_password, &handle, &new, cache).await;
    if matches!(result, Err(UnkaiError::EtagMismatch(_))) {
        tracing::info!("the event changed on the server, merging");
        refresh_calendar_of(account, app_password, &handle.calendar_path, cache).await?;
        handle = load_event_handle(cache, event_id)?;
        new = change(&handle)?;
        result = write_change(account, app_password, &handle, &new, cache).await;
    }
    let (outcome, created) = result?;

    let calendar_id = &handle.calendar_id;
    let mut new_series_id = None;
    if let Some((created, series)) = created.zip(new.new_series) {
        cache_written(cache, calendar_id, &created, &series.ics)?;
        new_series_id = Some(format!("{calendar_id}::{}", series.uid));
    }
    let object = outcome.zip(new.body);
    match &object {
        Some((outcome, body)) => cache_written(cache, calendar_id, outcome, body)?,
        None => cache.apply_event_delta(calendar_id, &[], &[handle.href], None, None)?,
    }
    Ok(ChangeWritten {
        object,
        new_series_id,
    })
}

/// Put an object into the cache that is on the server now.
fn cache_written(
    cache: &Cache,
    calendar_id: &str,
    outcome: &WriteOutcome,
    body: &str,
) -> Result<(), UnkaiError> {
    // The whole object, because all parts of a series share the etag.
    match unkai_caldav::parse_ics(body) {
        Ok(events) => {
            let rows = raw_event_to_rows(&RawEvent {
                href: outcome.href.clone(),
                etag: outcome.etag.clone(),
                ics_raw: body.to_string(),
                events,
            });
            cache.apply_event_delta(calendar_id, &rows, &[], None, None)?;
        }
        // It is saved, and the next sync brings it.
        Err(e) => tracing::warn!("could not read the event just written: {e}"),
    }
    Ok(())
}

/// Write the series that was split off, then the object itself.  In the
/// other order a failure in between would lose events.
async fn write_change(
    account: &NextcloudAccount,
    app_password: &str,
    handle: &CalendarEventServerHandle,
    change: &ObjectChange,
    cache: &Cache,
) -> Result<(Option<WriteOutcome>, Option<WriteOutcome>), UnkaiError> {
    let created = match &change.new_series {
        Some(new) => {
            let path = &handle.calendar_path;
            Some(dav_create_event_with(account, app_password, path, &new.uid, &new.ics).await?)
        }
        None => None,
    };
    let result = write_event(account, app_password, handle, change.body.as_deref()).await;
    let error = match result {
        Ok(outcome) => return Ok((outcome, created)),
        Err(error) => error,
    };
    let Some(created) = created.filter(|_| !account.is_local()) else {
        return Err(error);
    };
    // Take the new series back, unless the old one was shortened after
    // all: the answer can get lost on its way.
    let is_refused = matches!(
        error,
        UnkaiError::EtagMismatch(_) | UnkaiError::CalDavWriteForbidden(_)
    );
    if is_refused || is_unchanged(account, app_password, handle, cache).await {
        let (user, certs) = (&account.username, &account.trusted_certs);
        let href = &created.href;
        if let Err(e) = unkai_caldav::delete_new_event(href, user, app_password, certs).await {
            tracing::warn!("could not take back the new series: {e}");
        }
    }
    Err(error)
}

/// Does the server still have the version of the object we know?  Not if
/// it can't be asked.
async fn is_unchanged(
    account: &NextcloudAccount,
    app_password: &str,
    handle: &CalendarEventServerHandle,
    cache: &Cache,
) -> bool {
    let path = &handle.calendar_path;
    let refreshed = refresh_calendar_of(account, app_password, path, cache).await;
    let id = format!("{}::{}", handle.calendar_id, handle.uid);
    refreshed.is_ok()
        && matches!(cache.get_event_server_handle(&id), Ok(Some(now)) if now.etag == handle.etag)
}

/// Replace or delete an object, if it is still the version we know.
async fn write_event(
    account: &NextcloudAccount,
    app_password: &str,
    handle: &CalendarEventServerHandle,
    body: Option<&str>,
) -> Result<Option<WriteOutcome>, UnkaiError> {
    let (href, user, etag) = (&handle.href, &account.username, &handle.etag);
    let certs = &account.trusted_certs;
    match body {
        // Local events only exist in the cache (#413).
        Some(_) if account.is_local() => Ok(Some(WriteOutcome {
            href: href.clone(),
            etag: uuid::Uuid::new_v4().to_string(),
        })),
        None if account.is_local() => Ok(None),
        Some(body) => unkai_caldav::update_event(href, user, app_password, etag, body, certs)
            .await
            .map(Some),
        None => unkai_caldav::delete_event(href, user, app_password, etag, certs)
            .await
            .map(|()| None),
    }
}

/// Local sources have no password.
pub fn app_password_of(account: &NextcloudAccount) -> Result<String, UnkaiError> {
    if account.is_local() {
        return Ok(String::new());
    }
    credentials::get_nextcloud_password(&account.id)
}

/// Pull the latest events for one calendar via CalDAV
/// sync-collection and apply the delta to the local cache.
/// Same plumbing as `sync_nextcloud_calendars`'s inner loop, but
/// scoped to a single calendar so the inbound-RSVP path can
/// freshen its cache before deciding create-vs-update.  Soft
/// failures (server transient, no auth, anything) bubble back as
/// `Err`; the caller decides whether to fall through.
pub async fn refresh_calendar_cache(
    cache: &Cache,
    nc_id: &str,
    calendar_path: &str,
) -> Result<(), UnkaiError> {
    let account = load_nextcloud_account(cache, nc_id)?;
    let app_password = app_password_of(&account)?;
    refresh_calendar_of(&account, &app_password, calendar_path, cache).await
}

pub async fn refresh_calendar_of(
    account: &NextcloudAccount,
    app_password: &str,
    calendar_path: &str,
    cache: &Cache,
) -> Result<(), UnkaiError> {
    // Nothing to refresh for a local-only source (#413) — the cache
    // is already the freshest state there is.
    if account.is_local() {
        return Ok(());
    }
    // Look up the local calendar id by path so we can fetch its
    // sync token and apply the delta against it.
    let calendars = cache.list_calendars(&account.id)?;
    let cal = calendars
        .into_iter()
        .find(|c| c.path == calendar_path)
        .ok_or_else(|| {
            UnkaiError::Other(format!(
                "calendar '{calendar_path}' is not in the local cache"
            ))
        })?;
    let ctag = cal.ctag.as_deref();
    sync_calendar_of(account, app_password, &cal.id, &cal.path, ctag, cache).await?;
    Ok(())
}

pub fn load_event_handle(
    cache: &Cache,
    event_id: &str,
) -> Result<CalendarEventServerHandle, UnkaiError> {
    cache
        .get_event_server_handle(event_id)
        .map_err(UnkaiError::from)?
        .ok_or_else(|| {
            UnkaiError::Other(format!(
                "event '{event_id}' is not in the local cache — refresh and try again"
            ))
        })
}

/// Flatten one CalDAV resource (href-with-ics) into one store row per
/// VEVENT it contains. Master + recurrence-id overrides all share the
/// same `href`, `etag`, and `ics_raw` — `apply_event_delta` keys the
/// wipe-on-upsert by href, so re-syncing an href with fewer overrides
/// correctly removes the ones that vanished server-side.
pub fn raw_event_to_rows(raw: &RawEvent) -> Vec<CalendarEventRow> {
    raw.events
        .iter()
        .map(|e| CalendarEventRow {
            // The caldav parser stores the VEVENT UID in `id`.
            uid: e.id.clone(),
            recurrence_id: e.recurrence_id,
            href: raw.href.clone(),
            etag: raw.etag.clone(),
            summary: e.summary.clone(),
            description: e.description.clone(),
            start: e.start,
            end: e.end,
            location: e.location.clone(),
            rrule: e.rrule.clone(),
            rdate: e.rdate.clone(),
            exdate: e.exdate.clone(),
            url: e.url.clone(),
            transparency: e.transparency.clone(),
            attendees: e.attendees.clone(),
            reminders: e.reminders.clone(),
            latitude: e.latitude,
            longitude: e.longitude,
            ics_raw: raw.ics_raw.clone(),
        })
        .collect()
}

// ── Scheduling-assistant availability (#137) ─────────────────
//
// `get_attendee_availability` powers the EventPlanner UI: given a
// list of attendee email addresses and a time window, return each
// person's busy slots so the UI can render a free/busy grid.
//
// Resolution order per attendee:
//
//   1. **Sharees lookup** — does this address belong to a local NC
//      user?  If yes, run a CalDAV `free-busy-query` REPORT against
//      their calendar home.  Returns busy periods only (no event
//      details), so the privacy story is identical to the standard
//      Nextcloud / Outlook free-busy lookup users already expect.
//   2. **Free-busy succeeded** → emit them with `source =
//      "nc-freebusy"`.  This is the authoritative signal.
//   3. **Free-busy failed** (server refused, calendar not shared,
//      network blip) → fall through to the local-cache scan.
//   4. **Not an NC user, or NC lookup failed** → scan our own
//      calendars for events where this address is listed as an
//      attendee.  Surfaces the meetings *we* know about that the
//      person was invited to.  Issued via `source = "local-cache"`.
//   5. **Anything else** → empty list with `source = "unknown"`.
//      The UI renders the row as "no signal — assume free".
//
// The local-cache scan piggybacks on the existing recurrence-
// expanded `expand_calendar_events_in_range` so a series the
// attendee was invited to surfaces every occurrence in the window.

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AttendeeBusyPeriod {
    pub start: chrono::DateTime<chrono::Utc>,
    pub end: chrono::DateTime<chrono::Utc>,
    /// One of "busy", "tentative", "unavailable", "free".  The
    /// planner UI maps these to its own colour palette.
    pub kind: String,
    /// Source event's summary, when the period came from our
    /// local-cache scan (the user's own calendars where the
    /// attendee is listed).  CalDAV free-busy responses
    /// deliberately don't carry titles — privacy — so this
    /// stays `None` for `nc-freebusy` periods.  Surfacing it
    /// in the planner is fine because the user already owns
    /// the event whose title we're showing.
    pub summary: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AttendeeAvailability {
    pub email: String,
    pub display_name: Option<String>,
    /// "nc-freebusy" | "local-cache" | "unknown" — see resolution
    /// order in the module-level comment above.
    pub source: String,
    pub busy_periods: Vec<AttendeeBusyPeriod>,
}

pub fn busy_kind_to_string(k: BusyKind) -> String {
    match k {
        BusyKind::Busy => "busy",
        BusyKind::Tentative => "tentative",
        BusyKind::Unavailable => "unavailable",
        BusyKind::Free => "free",
    }
    .to_string()
}

pub async fn get_attendee_availability(
    nc_id: String,
    attendee_emails: Vec<String>,
    range_start: chrono::DateTime<chrono::Utc>,
    range_end: chrono::DateTime<chrono::Utc>,
    cache: &Cache,
) -> Result<Vec<AttendeeAvailability>, UnkaiError> {
    let account = load_nextcloud_account(cache, &nc_id)?;
    // Sharees lookup + free-busy are Nextcloud OCS/scheduling
    // features. Non-Nextcloud sources (#413) skip every network
    // step below (the sharees gate keeps `nc_match` at None) and
    // degrade to the local-cache scan — the empty password is
    // never sent anywhere.
    let app_password = if account.is_nextcloud() {
        credentials::get_nextcloud_password(&nc_id)?
    } else {
        String::new()
    };

    // Pre-load the local-cache events once so the per-attendee
    // scan loop doesn't repeat the SQL + expansion work.
    let calendar_ids: Vec<String> = cache
        .list_calendars(&nc_id)?
        .into_iter()
        .map(|c| c.id)
        .collect();
    let local_events =
        expand_calendar_events_in_range(cache, &calendar_ids, range_start, range_end)?;

    // `None` for sources that aren't a Nextcloud.
    let session = Session::new(&account, &app_password).ok();
    let mut out: Vec<AttendeeAvailability> = Vec::with_capacity(attendee_emails.len());

    for email in attendee_emails {
        let lower = email.trim().to_ascii_lowercase();
        if lower.is_empty() {
            continue;
        }

        // Step 1: sharees lookup.  Soft-fail (None) on errors so a
        // single bad lookup doesn't blank out the planner.  Skipped
        // entirely for non-Nextcloud sources (#413) — no OCS there.
        let nc_match = match &session {
            None => None,
            Some(session) => match unkai_nextcloud::find_user_by_email(session, &email).await {
                Ok(m) => m,
                Err(e) => {
                    tracing::info!("sharees lookup for '{email}' failed: {e}");
                    None
                }
            },
        };

        // Always pre-compute the local-cache hits — events from
        // the user's own calendars (which include shared/subscribed
        // calendars in NC) where this person is listed.  Used both
        // as the fallback when free-busy fails AND as a title
        // source to enrich free-busy periods that come back without
        // names attached.
        let local_for_attendee: Vec<(
            chrono::DateTime<chrono::Utc>,
            chrono::DateTime<chrono::Utc>,
            Option<String>,
        )> = local_events
            .iter()
            // Neither an event shown as free nor a declined one keeps
            // the person busy.
            .filter(|ev| ev.transparency.as_deref() != Some("TRANSPARENT"))
            .filter(|ev| {
                ev.attendees.iter().any(|a| {
                    a.email.to_ascii_lowercase() == lower
                        && !a
                            .status
                            .as_deref()
                            .is_some_and(|s| s.eq_ignore_ascii_case("DECLINED"))
                })
            })
            .map(|ev| {
                (
                    ev.start,
                    ev.end,
                    if ev.summary.trim().is_empty() {
                        None
                    } else {
                        Some(ev.summary.clone())
                    },
                )
            })
            .collect();

        // Step 2: NC user → free-busy-query.
        if let Some(m) = nc_match.as_ref() {
            let principal_url = unkai_caldav::nc_principal_home(&account.server_url, &m.user_id);
            match unkai_caldav::query_free_busy(
                &principal_url,
                &account.username,
                &app_password,
                range_start,
                range_end,
                &account.trusted_certs,
            )
            .await
            {
                Ok(periods) => {
                    out.push(AttendeeAvailability {
                        email,
                        display_name: Some(m.display_name.clone()),
                        source: "nc-freebusy".into(),
                        busy_periods: periods
                            .into_iter()
                            .map(|p| AttendeeBusyPeriod {
                                start: p.start,
                                end: p.end,
                                kind: busy_kind_to_string(p.kind),
                                // Free-busy responses themselves
                                // don't carry titles by design,
                                // but if we *also* have the same
                                // event in our local cache (the
                                // attendee invited us, or their
                                // calendar is shared with us),
                                // surface its title — that's not
                                // a privacy regression because we
                                // already own the data on our
                                // side.  Match on start time;
                                // server-side regeneration of
                                // free-busy uses the source
                                // event's DTSTART verbatim.
                                summary: local_for_attendee
                                    .iter()
                                    .find(|(s, _, _)| *s == p.start)
                                    .and_then(|(_, _, sum)| sum.clone()),
                            })
                            .collect(),
                    });
                    continue;
                }
                Err(e) => {
                    // Common case: the calendar isn't shared with
                    // us, so the REPORT 403/404s.  Drop down to the
                    // local-cache scan.
                    tracing::info!(
                        "free-busy-query unavailable for {} ({email}): {e}",
                        m.user_id
                    );
                }
            }
        }

        // Step 3: local-cache fallback — events in the user's own
        // calendars where this person is listed as an attendee.
        let busy: Vec<AttendeeBusyPeriod> = local_for_attendee
            .iter()
            .map(|(start, end, summary)| AttendeeBusyPeriod {
                start: *start,
                end: *end,
                kind: "busy".into(),
                summary: summary.clone(),
            })
            .collect();

        let display_name = nc_match.as_ref().map(|m| m.display_name.clone());
        // Without a single event we know nothing about this person, which
        // isn't the same as free.
        let source = if busy.is_empty() {
            "unknown"
        } else {
            "local-cache"
        }
        .to_string();

        out.push(AttendeeAvailability {
            email,
            display_name,
            source,
            busy_periods: busy,
        });
    }

    Ok(out)
}
