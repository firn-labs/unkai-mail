//! MCP calendar tools (#441).
//!
//! Three read tools (`list_calendars`, `get_events`,
//! `get_availability` — default **on**) and two write tools
//! (`create_event`, `rsvp_event` — default **off**).
//!
//! Reads serve from the local event cache (with the same
//! recurrence expansion the in-app CalendarView uses); the
//! free/busy tool additionally queries the server.  The work itself is
//! done by `unkai_backend::calendar`, which the app uses too.  Only the
//! rules for agents are here: what they may name, and what they get back.
//!
//! ## Outbound-mail side effects
//!
//! Both write tools make the *server* send mail: a PUT with
//! ATTENDEE lines makes Nextcloud's scheduling plugin dispatch
//! iMIP invitation emails, and a PARTSTAT change dispatches the
//! REPLY to the organiser.  The tool descriptions say so — that
//! text is also what the AI settings page shows next to the
//! toggles.

use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use rmcp::ErrorData;
use rmcp::model::{CallToolResult, JsonObject};
use serde_json::{Value, json};
use unkai_backend::calendar::{
    all_day_range, answer_event, answering_address, app_password_of, create_event_of,
    expand_calendar_events_in_range, get_attendee_availability, raw_event_to_rows,
};
use unkai_caldav::RawEvent;
use unkai_core::UnkaiError;
use unkai_core::models::{CalendarEvent, EventAttendee, NextcloudAccount};
use unkai_store::cache::CachedCalendar;

use crate::nc::{account_has_feature, load_nc_accounts, resolve_nc_account};
use crate::registry::{NextcloudFeature, ToolAccess, ToolContext, ToolDescriptor, ToolRegistry};
use crate::util::{
    internal, invalid, json_result, optional_addresses, optional_bool, optional_str,
    optional_str_list, required_addresses, required_datetime, required_day, required_str, schema,
    truncate_chars,
};

/// Cap on `get_events` output — agents work in bounded context
/// windows and a year of a busy calendar can be thousands of rows.
const MAX_EVENTS: usize = 500;

/// Invitations can carry pages of dial-in text.
const MAX_DESCRIPTION_CHARS: usize = 2_000;

/// The longest range one call can ask for.
const MAX_RANGE_DAYS: i64 = 366;

pub(crate) fn register_calendar_tools(registry: &mut ToolRegistry) {
    registry.register(
        ToolDescriptor {
            id: "list_calendars",
            category: "calendar",
            access: ToolAccess::Read,
            requires: Some(NextcloudFeature::Calendar),
            description:
                "List the user's calendars as Unkai Mail has them synced. Each entry carries \
                 the calendar id that get_events and create_event take, plus a read_only flag \
                 — events can only be created in calendars where read_only is false.",
        },
        schema(json!({"type": "object", "properties": {}})),
        Arc::new(|ctx, args| Box::pin(list_calendars(ctx, args))),
    );

    registry.register(
        ToolDescriptor {
            id: "get_events",
            category: "calendar",
            access: ToolAccess::Read,
            requires: Some(NextcloudFeature::Calendar),
            description:
                "List cached calendar events in a time range, recurring events expanded into \
                 concrete occurrences, sorted by start. Defaults to every visible calendar; \
                 pass calendar_ids to narrow. The returned event_id is what rsvp_event takes \
                 (occurrences of a recurring series share their series' id).",
        },
        schema(json!({
            "type": "object",
            "required": ["range_start", "range_end"],
            "properties": {
                "range_start": {
                    "type": "string",
                    "description": "Start of the window, RFC 3339 (e.g. 2026-08-01T00:00:00Z). At most 366 days before range_end."
                },
                "range_end": {
                    "type": "string",
                    "description": "End of the window (exclusive), RFC 3339."
                },
                "calendar_ids": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Restrict to these calendars (see list_calendars). Omit for all visible calendars."
                }
            }
        })),
        Arc::new(|ctx, args| Box::pin(get_events(ctx, args))),
    );

    registry.register(
        ToolDescriptor {
            id: "get_availability",
            category: "calendar",
            access: ToolAccess::Read,
            requires: Some(NextcloudFeature::Calendar),
            description:
                "Check when people are busy in a time range, for scheduling. Attendees on the \
                 same Nextcloud are answered via CalDAV free/busy; everyone else falls back \
                 to events in the user's own calendars that list them as attendee. source \
                 tells which of the two answered ('unknown' means no signal, not 'free').",
        },
        schema(json!({
            "type": "object",
            "required": ["attendee_emails", "range_start", "range_end"],
            "properties": {
                "attendee_emails": {
                    "type": "array",
                    "items": {"type": "string"},
                    "minItems": 1,
                    "description": "Email addresses of the people to check."
                },
                "range_start": {"type": "string", "description": "RFC 3339 start of the window."},
                "range_end": {"type": "string", "description": "RFC 3339 end of the window."},
                "nextcloud_account_id": {
                    "type": "string",
                    "description": "Which connected source to ask. Only needed when several offer calendars."
                }
            }
        })),
        Arc::new(|ctx, args| Box::pin(get_availability(ctx, args))),
    );

    registry.register(
        ToolDescriptor {
            id: "create_event",
            category: "calendar",
            access: ToolAccess::Write,
            requires: Some(NextcloudFeature::Calendar),
            description:
                "Create a calendar event. IMPORTANT: when attendees are listed, the user's \
                 Nextcloud server immediately emails them iMIP calendar invitations on save — \
                 this tool sends real invitations, not a draft. Writes are refused for \
                 calendars marked read_only in list_calendars.",
        },
        schema(json!({
            "type": "object",
            "required": ["calendar_id", "summary", "start", "end"],
            "properties": {
                "calendar_id": {
                    "type": "string",
                    "description": "Target calendar (see list_calendars; must not be read_only)."
                },
                "summary": {"type": "string", "description": "Event title."},
                "start": {"type": "string", "description": "RFC 3339 start time."},
                "end": {"type": "string", "description": "RFC 3339 end time."},
                "all_day": {
                    "type": "boolean",
                    "description": "All-day event: the date parts of start/end are the first and the last covered day (the same for one day)."
                },
                "description": {"type": "string"},
                "location": {"type": "string"},
                "attendees": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Attendee email addresses. Each will receive an iMIP invitation email from the server."
                }
            }
        })),
        Arc::new(|ctx, args| Box::pin(create_event(ctx, args))),
    );

    registry.register(
        ToolDescriptor {
            id: "rsvp_event",
            category: "calendar",
            access: ToolAccess::Write,
            requires: Some(NextcloudFeature::Calendar),
            description:
                "Answer a meeting invitation that is already on the user's calendar: accept, \
                 decline, or mark tentative. The user's server notifies the organiser by \
                 email (iMIP REPLY). Takes the event_id from get_events.",
        },
        schema(json!({
            "type": "object",
            "required": ["event_id", "response"],
            "properties": {
                "event_id": {
                    "type": "string",
                    "description": "The event to respond to (see get_events)."
                },
                "response": {
                    "type": "string",
                    "enum": ["accepted", "declined", "tentative"],
                    "description": "The user's answer."
                }
            }
        })),
        Arc::new(|ctx, args| Box::pin(rsvp_event(ctx, args))),
    );
}

// ── Shared helpers ──────────────────────────────────────────────

fn require_range(args: &Option<JsonObject>) -> Result<(DateTime<Utc>, DateTime<Utc>), ErrorData> {
    let start = required_datetime(args, "range_start")?;
    let end = required_datetime(args, "range_end")?;
    if end <= start {
        return Err(invalid("range_end must be after range_start"));
    }
    if end - start > Duration::days(MAX_RANGE_DAYS) {
        return Err(invalid(format!(
            "the range is longer than {MAX_RANGE_DAYS} days — ask for a part of it"
        )));
    }
    Ok((start, end))
}

fn find_nc_account(ctx: &ToolContext, nc_id: &str) -> Result<NextcloudAccount, ErrorData> {
    load_nc_accounts(&ctx.cache)
        .into_iter()
        .find(|a| a.id == nc_id)
        .ok_or_else(|| {
            internal(format!(
                "the connected source '{nc_id}' referenced by the cache no longer exists"
            ))
        })
}

/// All calendars of sources that offer calendars.
fn synced_calendars(ctx: &ToolContext) -> Result<Vec<CachedCalendar>, ErrorData> {
    let mut out = Vec::new();
    for account in load_nc_accounts(&ctx.cache)
        .iter()
        .filter(|a| account_has_feature(a, NextcloudFeature::Calendar))
    {
        out.extend(
            ctx.cache
                .list_calendars(&account.id)
                .map_err(|e| internal(format!("cache read failed: {e}")))?,
        );
    }
    Ok(out)
}

/// What a failed write means for the agent.
fn write_error(e: UnkaiError) -> ErrorData {
    match e {
        UnkaiError::CalDavWriteForbidden(_) => {
            invalid("the server refused the write — this calendar is read-only")
        }
        other => internal(format!("saving to the calendar failed: {other}")),
    }
}

fn event_json(event: CalendarEvent) -> Value {
    let (description, truncated) =
        truncate_chars(event.description.unwrap_or_default(), MAX_DESCRIPTION_CHARS);
    json!({
        "event_id": event.id,
        "summary": event.summary,
        "description": description,
        "description_truncated": truncated,
        "start": event.start.to_rfc3339(),
        "end": event.end.to_rfc3339(),
        "all_day": unkai_caldav::ical::is_all_day_window(event.start, event.end),
        "location": event.location,
        "url": event.url,
        "transparency": event.transparency,
        "recurring": event.rrule.is_some() || event.recurrence_id.is_some(),
        "attendees": event.attendees.iter().map(|a| json!({
            "email": a.email,
            "name": a.common_name,
            "status": a.status,
        })).collect::<Vec<_>>(),
    })
}

// ── Read handlers ───────────────────────────────────────────────

async fn list_calendars(
    ctx: ToolContext,
    _args: Option<JsonObject>,
) -> Result<CallToolResult, ErrorData> {
    let calendars: Vec<Value> = synced_calendars(&ctx)?
        .iter()
        .map(|c| {
            json!({
                "id": c.id,
                "name": c.display_name,
                "color": c.color,
                "read_only": c.read_only,
                "hidden": c.hidden,
                "nextcloud_account_id": c.nextcloud_account_id,
            })
        })
        .collect();
    Ok(json_result(json!({"calendars": calendars})))
}

async fn get_events(
    ctx: ToolContext,
    args: Option<JsonObject>,
) -> Result<CallToolResult, ErrorData> {
    let (range_start, range_end) = require_range(&args)?;
    let requested = optional_str_list(&args, "calendar_ids")?;

    let calendars = synced_calendars(&ctx)?;
    let calendar_ids: Vec<String> = if requested.is_empty() {
        // What the user sees.
        calendars
            .into_iter()
            .filter(|c| !c.hidden)
            .map(|c| c.id)
            .collect()
    } else {
        // An empty answer would look like a free calendar.
        if let Some(unknown) = requested
            .iter()
            .find(|id| !calendars.iter().any(|c| c.id == **id))
        {
            return Err(invalid(format!(
                "unknown calendar '{unknown}' — call list_calendars for valid ids"
            )));
        }
        requested
    };

    let events = expand_calendar_events_in_range(&ctx.cache, &calendar_ids, range_start, range_end)
        .map_err(|e| internal(format!("cache read failed: {e}")))?;
    let truncated = events.len() > MAX_EVENTS;
    let events: Vec<Value> = events
        .into_iter()
        .take(MAX_EVENTS)
        .map(event_json)
        .collect();

    Ok(json_result(json!({
        "result_count": events.len(),
        "truncated": truncated,
        "events": events,
    })))
}

async fn get_availability(
    ctx: ToolContext,
    args: Option<JsonObject>,
) -> Result<CallToolResult, ErrorData> {
    let attendee_emails = required_addresses(&args, "attendee_emails")?;
    let (range_start, range_end) = require_range(&args)?;
    let account = resolve_nc_account(&ctx, &args, NextcloudFeature::Calendar)?;

    let attendees = get_attendee_availability(
        account.id,
        attendee_emails,
        range_start,
        range_end,
        &ctx.cache,
    )
    .await
    .map_err(|e| internal(format!("could not look up availability: {e}")))?;

    let attendees: Vec<Value> = attendees
        .into_iter()
        .map(|a| {
            json!({
                "email": a.email,
                "display_name": a.display_name,
                "source": a.source,
                "busy_periods": a.busy_periods.iter().map(|p| json!({
                    "start": p.start.to_rfc3339(),
                    "end": p.end.to_rfc3339(),
                    "kind": p.kind,
                    "summary": p.summary,
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    Ok(json_result(json!({"attendees": attendees})))
}

// ── Write path ──────────────────────────────────────────────────

/// Everything `create_event` needs beyond the target calendar.
pub(crate) struct EventSpec {
    pub summary: String,
    pub description: Option<String>,
    pub location: Option<String>,
    pub url: Option<String>,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    /// Attendee email addresses.  Non-empty means the server WILL
    /// send iMIP invitation mails on the PUT.
    pub attendees: Vec<String>,
}

/// A successfully created event, with everything needed to mirror
/// it into the cache — or roll it back (#441 composite).
pub(crate) struct CreatedEvent {
    pub event_id: String,
    pub calendar_id: String,
    nc_account_id: String,
    raw: RawEvent,
}

/// Resolve `calendar_id` to its `(nc_account_id, server_path)`
/// and refuse read-only calendars before any network traffic —
/// the flag is the server's own privilege answer from discovery.
/// Shared by `create_event` and the composite's pre-check (which
/// must fail *before* it creates a Talk room it would then have
/// to roll back).
pub(crate) fn validate_writable_calendar(
    ctx: &ToolContext,
    calendar_id: &str,
) -> Result<(String, String), ErrorData> {
    let (nc_id, calendar_path) = ctx
        .cache
        .get_calendar_server_path(calendar_id)
        .map_err(|e| internal(format!("cache read failed: {e}")))?
        .ok_or_else(|| {
            invalid(format!(
                "calendar '{calendar_id}' is not in the local cache — call list_calendars \
                 for valid ids"
            ))
        })?;

    let read_only = ctx
        .cache
        .list_calendars(&nc_id)
        .map_err(|e| internal(format!("cache read failed: {e}")))?
        .iter()
        .find(|c| c.id == calendar_id)
        .is_some_and(|c| c.read_only);
    if read_only {
        return Err(invalid(format!(
            "calendar '{calendar_id}' is read-only — pick a calendar with read_only=false \
             from list_calendars"
        )));
    }
    Ok((nc_id, calendar_path))
}

/// Shared implementation behind the `create_event` tool and the
/// `create_meeting_invite` composite.  Deliberately does NOT touch the
/// cache — the caller decides when the event is final
/// (`cache_created_event`), which lets the composite roll back cleanly.
pub(crate) async fn create_event_impl(
    ctx: &ToolContext,
    calendar_id: &str,
    spec: EventSpec,
) -> Result<CreatedEvent, ErrorData> {
    let (nc_id, calendar_path) = validate_writable_calendar(ctx, calendar_id)?;
    if spec.end <= spec.start {
        return Err(invalid("end must be after start"));
    }
    let account = find_nc_account(ctx, &nc_id)?;
    let uid = format!("urn:uuid:{}", uuid::Uuid::new_v4());
    let event = CalendarEvent {
        id: uid.clone(),
        summary: spec.summary,
        description: spec.description,
        start: spec.start,
        end: spec.end,
        location: spec.location,
        rrule: None,
        rdate: vec![],
        exdate: vec![],
        recurrence_id: None,
        url: spec.url,
        transparency: None,
        attendees: spec
            .attendees
            .into_iter()
            .map(|email| EventAttendee {
                email,
                common_name: None,
                status: None,
                role: None,
                force_send_reply: false,
            })
            .collect(),
        reminders: vec![],
        latitude: None,
        longitude: None,
    };
    let raw = create_event_of(&account, &calendar_path, event)
        .await
        .map_err(|e| {
            // Remembered as in the app, so that the next attempt is
            // refused without asking the server.
            if matches!(e, UnkaiError::CalDavWriteForbidden(_))
                && let Err(flip) = ctx.cache.set_calendar_read_only(calendar_id, true)
            {
                tracing::warn!("MCP: could not flag calendar read-only: {flip}");
            }
            write_error(e)
        })?;
    Ok(CreatedEvent {
        event_id: format!("{calendar_id}::{uid}"),
        calendar_id: calendar_id.to_string(),
        nc_account_id: nc_id,
        raw,
    })
}

/// Show a created event without waiting for the next sync.
///
/// Never an error: the event exists and the invitations are out, so the
/// agent must not try again.
pub(crate) fn cache_created_event(ctx: &ToolContext, created: &CreatedEvent) {
    for row in raw_event_to_rows(&created.raw) {
        if let Err(e) = ctx.cache.upsert_single_event(&created.calendar_id, &row) {
            tracing::warn!("MCP: created event not mirrored into cache: {e}");
        }
    }
}

/// Best-effort server-side removal of a just-created event —
/// the composite's rollback.  Deleting an event with attendees
/// makes the server send iMIP CANCEL notices, which is exactly
/// what should follow an invite that was already sent.
pub(crate) async fn rollback_created_event(
    ctx: &ToolContext,
    created: &CreatedEvent,
) -> Result<(), String> {
    let account =
        find_nc_account(ctx, &created.nc_account_id).map_err(|e| e.message.to_string())?;
    if account.is_local() {
        return Ok(());
    }
    let app_password = app_password_of(&account).map_err(|e| e.to_string())?;
    unkai_caldav::delete_new_event(
        &created.raw.href,
        &account.username,
        &app_password,
        &account.trusted_certs,
    )
    .await
    .map_err(|e| e.to_string())
}

async fn create_event(
    ctx: ToolContext,
    args: Option<JsonObject>,
) -> Result<CallToolResult, ErrorData> {
    let calendar_id = required_str(&args, "calendar_id")?;
    let (start, end) = if optional_bool(&args, "all_day")?.unwrap_or(false) {
        all_day_range(required_day(&args, "start")?, required_day(&args, "end")?)
    } else {
        (
            required_datetime(&args, "start")?,
            required_datetime(&args, "end")?,
        )
    };
    let spec = EventSpec {
        summary: required_str(&args, "summary")?,
        description: optional_str(&args, "description")?,
        location: optional_str(&args, "location")?,
        url: None,
        start,
        end,
        attendees: optional_addresses(&args, "attendees")?,
    };
    let had_attendees = !spec.attendees.is_empty();

    let created = create_event_impl(&ctx, &calendar_id, spec).await?;
    cache_created_event(&ctx, &created);

    let note = if had_attendees {
        "The event was created and the server is sending iMIP invitation emails to the attendees."
    } else {
        "The event was created. No attendees were listed, so no invitations were sent."
    };
    Ok(json_result(json!({
        "status": "event_created",
        "event_id": created.event_id,
        "calendar_id": created.calendar_id,
        "note": note,
    })))
}

async fn rsvp_event(
    ctx: ToolContext,
    args: Option<JsonObject>,
) -> Result<CallToolResult, ErrorData> {
    let event_id = required_str(&args, "event_id")?;
    let partstat = match required_str(&args, "response")?
        .to_ascii_lowercase()
        .as_str()
    {
        "accepted" => "ACCEPTED",
        "declined" => "DECLINED",
        "tentative" => "TENTATIVE",
        other => {
            return Err(invalid(format!(
                "response must be 'accepted', 'declined', or 'tentative' (got '{other}')"
            )));
        }
    };

    let handle = ctx
        .cache
        .get_event_server_handle(&event_id)
        .map_err(|e| internal(format!("cache read failed: {e}")))?
        .ok_or_else(|| {
            invalid("event not found in the local cache — use an event_id from get_events")
        })?;
    let account = find_nc_account(&ctx, &handle.nextcloud_account_id)?;
    let app_password =
        app_password_of(&account).map_err(|e| internal(format!("no app password: {e}")))?;

    let invited = unkai_caldav::parse_ics(&handle.ics_raw)
        .map_err(|e| internal(format!("could not parse the cached event: {e}")))?
        .iter()
        .any(|event| !event.attendees.is_empty());
    if !invited {
        return Err(invalid(
            "this event has no attendees, so there is no invitation to answer",
        ));
    }
    let address =
        answering_address(&account, &app_password, None, &handle.ics_raw, &ctx.cache).await;
    answer_event(
        &account,
        &app_password,
        &event_id,
        &address,
        partstat,
        &ctx.cache,
    )
    .await
    .map_err(write_error)?;
    // Only for the card in the mail.  The answer itself is saved.
    if let Err(e) = ctx.cache.upsert_rsvp_response(&handle.uid, partstat) {
        tracing::warn!("MCP: could not remember the RSVP answer: {e}");
    }

    let note = if account.is_local() {
        "The response was recorded locally. This calendar has no server, so no reply email \
         was sent to the organiser."
    } else {
        "The response was saved to the calendar; the server notifies the organiser by email."
    };
    Ok(json_result(json!({
        "status": "rsvp_recorded",
        "event_id": event_id,
        "response": partstat,
        "responded_as": address,
        "note": note,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nc::test_support::{caps, nc_account};
    use crate::testutil::{invoke, mail_account, result_payload, test_context};
    use chrono::TimeZone;
    use serde_json::json;
    use unkai_core::models::DavSourceKind;
    use unkai_store::cache::{CalendarEventRow, CalendarRow};
    use unkai_store::{account_store, nextcloud_store};

    const CAL_PATH: &str = "local://acc/cal";

    /// Seed a connected local source with one calendar; returns
    /// the calendar's cache id.
    fn seed_calendar(ctx: &ToolContext, read_only: bool) -> String {
        nextcloud_store::upsert_account(
            &ctx.cache,
            nc_account("acc", DavSourceKind::Local, Some(caps(false, true, true))),
        )
        .unwrap();
        ctx.cache
            .upsert_calendars(
                "acc",
                &[CalendarRow {
                    path: CAL_PATH.into(),
                    display_name: "Personal".into(),
                    color: Some("#2bb0ed".into()),
                    ctag: None,
                    hidden: false,
                    muted: false,
                    read_only,
                }],
            )
            .unwrap();
        format!("acc::{CAL_PATH}")
    }

    fn seed_event(ctx: &ToolContext, calendar_id: &str, uid: &str, attendee: &str) {
        let start = Utc.with_ymd_and_hms(2026, 8, 1, 9, 0, 0).unwrap();
        let end = Utc.with_ymd_and_hms(2026, 8, 1, 10, 0, 0).unwrap();
        let ics = format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:{uid}\r\n\
             DTSTART:20260801T090000Z\r\nDTEND:20260801T100000Z\r\nSUMMARY:Standup\r\n\
             ATTENDEE;CN=Alex;PARTSTAT=NEEDS-ACTION;ROLE=REQ-PARTICIPANT:mailto:{attendee}\r\n\
             END:VEVENT\r\nEND:VCALENDAR\r\n"
        );
        let row = CalendarEventRow {
            uid: uid.into(),
            recurrence_id: None,
            href: format!("{CAL_PATH}/{uid}.ics"),
            etag: "etag-1".into(),
            summary: "Standup".into(),
            description: None,
            start,
            end,
            location: None,
            rrule: None,
            rdate: vec![],
            exdate: vec![],
            url: None,
            transparency: None,
            attendees: vec![EventAttendee {
                email: attendee.into(),
                common_name: Some("Alex".into()),
                status: Some("NEEDS-ACTION".into()),
                role: Some("REQ-PARTICIPANT".into()),
                force_send_reply: false,
            }],
            reminders: vec![],
            latitude: None,
            longitude: None,
            ics_raw: ics,
        };
        ctx.cache.upsert_single_event(calendar_id, &row).unwrap();
    }

    #[tokio::test]
    async fn list_calendars_exposes_the_read_only_flag() {
        let ctx = test_context();
        seed_calendar(&ctx, true);
        let result = invoke(&ctx, "list_calendars", json!({})).await.unwrap();
        let payload = result_payload(&result);
        let calendars = payload["calendars"].as_array().unwrap();
        assert_eq!(calendars.len(), 1);
        assert_eq!(calendars[0]["name"], "Personal");
        assert_eq!(calendars[0]["read_only"], true);
        assert_eq!(calendars[0]["nextcloud_account_id"], "acc");
    }

    #[tokio::test]
    async fn get_events_returns_cached_events_in_range() {
        let ctx = test_context();
        let calendar_id = seed_calendar(&ctx, false);
        seed_event(&ctx, &calendar_id, "evt-1", "alex@example.com");

        let result = invoke(
            &ctx,
            "get_events",
            json!({
                "range_start": "2026-08-01T00:00:00Z",
                "range_end": "2026-08-02T00:00:00Z",
            }),
        )
        .await
        .unwrap();
        let payload = result_payload(&result);
        assert_eq!(payload["result_count"], 1);
        assert_eq!(payload["truncated"], false);
        let event = &payload["events"][0];
        assert_eq!(event["summary"], "Standup");
        assert_eq!(event["event_id"], format!("{calendar_id}::evt-1"));
        assert_eq!(event["attendees"][0]["email"], "alex@example.com");

        // Outside the window: nothing.
        let result = invoke(
            &ctx,
            "get_events",
            json!({
                "range_start": "2026-09-01T00:00:00Z",
                "range_end": "2026-09-02T00:00:00Z",
            }),
        )
        .await
        .unwrap();
        assert_eq!(result_payload(&result)["result_count"], 0);
    }

    #[tokio::test]
    async fn get_events_rejects_inverted_ranges() {
        let ctx = test_context();
        let err = invoke(
            &ctx,
            "get_events",
            json!({
                "range_start": "2026-08-02T00:00:00Z",
                "range_end": "2026-08-01T00:00:00Z",
            }),
        )
        .await
        .expect_err("inverted range should error");
        assert!(err.message.contains("range_end"));
    }

    #[tokio::test]
    async fn create_event_rejects_read_only_calendars_before_any_network() {
        let ctx = test_context();
        let calendar_id = seed_calendar(&ctx, true);
        let err = invoke(
            &ctx,
            "create_event",
            json!({
                "calendar_id": calendar_id,
                "summary": "Planning",
                "start": "2026-08-01T09:00:00Z",
                "end": "2026-08-01T10:00:00Z",
            }),
        )
        .await
        .expect_err("read-only calendar should refuse writes");
        assert!(err.message.contains("read-only"));
    }

    #[tokio::test]
    async fn create_event_rejects_unknown_calendars_and_bad_attendees() {
        let ctx = test_context();
        let err = invoke(
            &ctx,
            "create_event",
            json!({
                "calendar_id": "nope::x",
                "summary": "Planning",
                "start": "2026-08-01T09:00:00Z",
                "end": "2026-08-01T10:00:00Z",
            }),
        )
        .await
        .expect_err("unknown calendar should error");
        assert!(err.message.contains("list_calendars"));

        let calendar_id = seed_calendar(&ctx, false);
        let err = invoke(
            &ctx,
            "create_event",
            json!({
                "calendar_id": calendar_id,
                "summary": "Planning",
                "start": "2026-08-01T09:00:00Z",
                "end": "2026-08-01T10:00:00Z",
                "attendees": ["not-an-email"],
            }),
        )
        .await
        .expect_err("non-email attendee should error");
        assert!(err.message.contains("not-an-email"));
    }

    #[tokio::test]
    async fn create_event_on_a_local_calendar_lands_in_the_cache() {
        let ctx = test_context();
        let calendar_id = seed_calendar(&ctx, false);
        let result = invoke(
            &ctx,
            "create_event",
            json!({
                "calendar_id": calendar_id,
                "summary": "Planning",
                "start": "2026-08-03T09:00:00Z",
                "end": "2026-08-03T10:00:00Z",
            }),
        )
        .await
        .unwrap();
        let payload = result_payload(&result);
        assert_eq!(payload["status"], "event_created");
        assert!(payload["note"].as_str().unwrap().contains("No attendees"));

        let events = expand_calendar_events_in_range(
            &ctx.cache,
            &[calendar_id],
            Utc.with_ymd_and_hms(2026, 8, 3, 0, 0, 0).unwrap(),
            Utc.with_ymd_and_hms(2026, 8, 4, 0, 0, 0).unwrap(),
        )
        .unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].summary, "Planning");
    }

    #[tokio::test]
    async fn rsvp_records_the_answer_for_a_local_calendar() {
        let ctx = test_context();
        let calendar_id = seed_calendar(&ctx, false);
        seed_event(&ctx, &calendar_id, "evt-1", "alex@example.com");
        // The identity resolution matches the invite's ATTENDEE row
        // against the user's configured mail-account addresses.
        account_store::add_account(&ctx.cache, mail_account("mail-1")).unwrap();

        let event_id = format!("{calendar_id}::evt-1");
        let result = invoke(
            &ctx,
            "rsvp_event",
            json!({"event_id": event_id, "response": "accepted"}),
        )
        .await
        .unwrap();
        let payload = result_payload(&result);
        assert_eq!(payload["status"], "rsvp_recorded");
        assert_eq!(payload["response"], "ACCEPTED");
        assert_eq!(payload["responded_as"], "alex@example.com");
        // Local source: the note must say no reply email went out.
        assert!(payload["note"].as_str().unwrap().contains("no reply email"));

        // The RSVP bookkeeping the invite cards read is updated…
        assert_eq!(
            ctx.cache.get_rsvp_response("evt-1").unwrap().as_deref(),
            Some("ACCEPTED")
        );
        // …and the cached body carries the surgical PARTSTAT edit.
        let handle = ctx
            .cache
            .get_event_server_handle(&format!("{calendar_id}::evt-1"))
            .unwrap()
            .unwrap();
        assert!(handle.ics_raw.contains("PARTSTAT=ACCEPTED"));
    }

    #[tokio::test]
    async fn an_all_day_event_covers_the_days_that_were_named() {
        let ctx = test_context();
        let calendar_id = seed_calendar(&ctx, false);
        // Midnight in Berlin is the evening before in UTC.
        let args = json!({
            "calendar_id": calendar_id,
            "summary": "Holiday",
            "start": "2026-08-03T00:00:00+02:00",
            "end": "2026-08-03",
            "all_day": true,
        });
        invoke(&ctx, "create_event", args).await.unwrap();
        let args = json!({
            "range_start": "2026-08-01T00:00:00Z",
            "range_end": "2026-08-10T00:00:00Z",
        });
        let result = invoke(&ctx, "get_events", args).await.unwrap();
        let event = &result_payload(&result)["events"][0];
        assert_eq!(event["all_day"], true);
        assert_eq!(event["start"], "2026-08-03T00:00:00+00:00");
        assert_eq!(event["end"], "2026-08-03T23:59:59+00:00");
    }

    #[tokio::test]
    async fn get_events_refuses_what_it_cannot_answer() {
        let ctx = test_context();
        seed_calendar(&ctx, false);
        let ask = |calendar: &str, end: &str| {
            json!({
                "range_start": "2026-08-01T00:00:00Z",
                "range_end": end,
                "calendar_ids": [calendar],
            })
        };
        let args = ask("acc::typo", "2026-08-02T00:00:00Z");
        let err = invoke(&ctx, "get_events", args).await.unwrap_err();
        assert!(err.message.contains("list_calendars"));
        let args = ask("acc::local://acc/cal", "2099-08-02T00:00:00Z");
        let err = invoke(&ctx, "get_events", args).await.unwrap_err();
        assert!(err.message.contains("366"));
    }

    #[tokio::test]
    async fn no_signal_is_not_the_same_as_free() {
        let ctx = test_context();
        let calendar_id = seed_calendar(&ctx, false);
        seed_event(&ctx, &calendar_id, "evt-1", "alex@example.com");
        let args = json!({
            "attendee_emails": ["alex@example.com", "stranger@example.com"],
            "range_start": "2026-08-01T00:00:00Z",
            "range_end": "2026-08-02T00:00:00Z",
        });
        let result = invoke(&ctx, "get_availability", args).await.unwrap();
        let people = result_payload(&result)["attendees"].clone();
        assert_eq!(people[0]["source"], "local-cache");
        assert_eq!(people[0]["busy_periods"][0]["summary"], "Standup");
        assert_eq!(people[1]["source"], "unknown");
    }

    #[tokio::test]
    async fn an_answer_keeps_the_rest_of_a_series() {
        let ctx = test_context();
        let calendar_id = seed_calendar(&ctx, false);
        account_store::add_account(&ctx.cache, mail_account("mail-1")).unwrap();
        // The changed occurrence comes first, which is allowed.
        let part = |extra: &str, summary: &str| {
            format!(
                "BEGIN:VEVENT\r\nUID:s\r\nSUMMARY:{summary}\r\n{extra}\r\n\
                 ORGANIZER:mailto:boss@example.com\r\n\
                 ATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:alex@example.com\r\nEND:VEVENT\r\n"
            )
        };
        let changed = "RECURRENCE-ID:20260802T090000Z\r\nDTSTART:20260802T120000Z\r\n\
                       DTEND:20260802T130000Z";
        let master = "RRULE:FREQ=DAILY;COUNT=3\r\nDTSTART:20260801T090000Z\r\n\
                      DTEND:20260801T100000Z";
        let ics_raw = format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{}{}END:VCALENDAR\r\n",
            part(changed, "Late"),
            part(master, "Daily"),
        );
        let rows = raw_event_to_rows(&RawEvent {
            href: format!("{CAL_PATH}/s.ics"),
            etag: "1".into(),
            events: unkai_caldav::parse_ics(&ics_raw).unwrap(),
            ics_raw,
        });
        ctx.cache
            .apply_event_delta(&calendar_id, &rows, &[], None, None)
            .unwrap();

        let args = json!({"event_id": format!("{calendar_id}::s"), "response": "accepted"});
        invoke(&ctx, "rsvp_event", args).await.unwrap();

        let args = json!({
            "range_start": "2026-08-01T00:00:00Z",
            "range_end": "2026-08-10T00:00:00Z",
        });
        let result = invoke(&ctx, "get_events", args).await.unwrap();
        let events = result_payload(&result)["events"].clone();
        let events = events.as_array().unwrap();
        let titles: Vec<_> = events
            .iter()
            .map(|e| e["summary"].as_str().unwrap())
            .collect();
        assert_eq!(titles, ["Daily", "Late", "Daily"]);
        for event in events {
            assert_eq!(event["attendees"][0]["status"], "ACCEPTED");
        }

        // An agent only sees the IDs of the occurrences.
        let args = json!({"event_id": events[2]["event_id"], "response": "declined"});
        invoke(&ctx, "rsvp_event", args).await.unwrap();
    }

    #[tokio::test]
    async fn an_own_event_has_nothing_to_answer() {
        let ctx = test_context();
        let calendar_id = seed_calendar(&ctx, false);
        let args = json!({
            "calendar_id": calendar_id,
            "summary": "Focus",
            "start": "2026-08-03T09:00:00Z",
            "end": "2026-08-03T10:00:00Z",
        });
        let result = invoke(&ctx, "create_event", args).await.unwrap();
        let event_id = result_payload(&result)["event_id"].clone();
        let args = json!({"event_id": event_id, "response": "accepted"});
        let err = invoke(&ctx, "rsvp_event", args).await.unwrap_err();
        assert!(err.message.contains("no attendees"));
    }

    #[tokio::test]
    async fn rsvp_rejects_unknown_events_and_answers() {
        let ctx = test_context();
        let err = invoke(
            &ctx,
            "rsvp_event",
            json!({"event_id": "nope::x::y", "response": "accepted"}),
        )
        .await
        .expect_err("unknown event should error");
        assert!(err.message.contains("get_events"));

        let err = invoke(
            &ctx,
            "rsvp_event",
            json!({"event_id": "nope::x::y", "response": "maybe"}),
        )
        .await
        .expect_err("bad response value should error");
        assert!(err.message.contains("tentative"));
    }
}
