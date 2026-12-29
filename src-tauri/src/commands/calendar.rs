//! Shims for `unkai_commands::calendar`, see [`super`].

use tauri::ipc::Response;
use tauri::{AppHandle, State};
use unkai_caldav::SeriesScope;
use unkai_commands as cmds;
use unkai_commands::calendar::{
    AttendeeAvailability, CalendarEventInput, CalendarSummary, ImportCalendarReport, InviteSummary,
    NextcloudMapsCapability, SyncCalendarsReport,
};
use unkai_commands::support::SyncStatus;
use unkai_core::UnkaiError;
use unkai_core::bytes::Bytes;
use unkai_core::models::CalendarEvent;

use super::raw;
use crate::dialogs::pick_open_path;
use crate::granted_paths;
use crate::registry::{ProfileRegistry, profile_ctx};

#[tauri::command]
pub async fn create_calendar_event(
    calendar_id: String,
    input: CalendarEventInput,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<CalendarEvent, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::calendar::create_calendar_event(calendar_id, input, &h.ctx.cache, h.ctx.ui.as_ref()).await
}

#[tauri::command]
pub async fn create_nextcloud_calendar(
    nc_id: String,
    display_name: String,
    color: Option<String>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<CalendarSummary, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::calendar::create_nextcloud_calendar(nc_id, display_name, color, &h.ctx.cache).await
}

#[tauri::command]
pub async fn delete_calendar_event(
    event_id: String,
    scope: Option<SeriesScope>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::calendar::delete_calendar_event(event_id, scope, &h.ctx.cache, h.ctx.ui.as_ref()).await
}

#[tauri::command]
pub async fn delete_nextcloud_calendar(
    calendar_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::calendar::delete_nextcloud_calendar(calendar_id, &h.ctx.cache).await
}

#[tauri::command]
pub async fn detect_nc_maps(
    nc_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<NextcloudMapsCapability, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::calendar::detect_nc_maps(nc_id, &h.ctx.cache).await
}

#[tauri::command]
pub async fn dismiss_cancelled_event(
    uid: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::calendar::dismiss_cancelled_event(uid, &h.ctx.cache).await
}

#[tauri::command]
pub fn dismiss_event_reminder(
    key: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::calendar::dismiss_event_reminder(key, &h.ctx.reminders)
}

#[tauri::command]
pub async fn download_calendar_from_message(
    account_id: String,
    folder: String,
    uid: u32,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Response, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    let cache = h.ctx.cache_for(&account_id)?;
    let bytes =
        cmds::calendar::download_calendar_from_message(account_id, folder, uid, &cache).await?;
    Ok(raw(bytes.unwrap_or_default()))
}

#[tauri::command]
pub async fn geocode_search(
    query: String,
    lang: Option<String>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<cmds::geocode::GeocodeResult>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::calendar::geocode_search(query, lang, &h.ctx.cache, &h.ctx.settings).await
}

#[tauri::command]
pub async fn pick_calendar_file(app: AppHandle) -> Result<Option<String>, UnkaiError> {
    let picked = pick_open_path(&app, "Import calendar", ("Calendar", &["ics"])).await?;
    Ok(picked.map(|path| granted_paths::grant(&path)))
}

#[tauri::command]
pub async fn get_attendee_availability(
    nc_id: String,
    attendee_emails: Vec<String>,
    range_start: chrono::DateTime<chrono::Utc>,
    range_end: chrono::DateTime<chrono::Utc>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<AttendeeAvailability>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::calendar::get_attendee_availability(
        nc_id,
        attendee_emails,
        range_start,
        range_end,
        &h.ctx.cache,
    )
    .await
}

#[tauri::command(async)]
pub fn get_cached_calendars(
    nc_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<CalendarSummary>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::calendar::get_cached_calendars(nc_id, &h.ctx.cache)
}

#[tauri::command(async)]
pub fn get_cached_events(
    calendar_ids: Vec<String>,
    range_start: chrono::DateTime<chrono::Utc>,
    range_end: chrono::DateTime<chrono::Utc>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<CalendarEvent>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::calendar::get_cached_events(calendar_ids, range_start, range_end, &h.ctx.cache)
}

#[tauri::command(async)]
pub fn get_calendars_sync_status(
    nc_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<SyncStatus, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::calendar::get_calendars_sync_status(nc_id, &h.ctx.cache)
}

#[tauri::command]
pub async fn get_event_partstat_for_user(
    uid: String,
    attendee_hint: Option<String>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Option<String>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::calendar::get_event_partstat_for_user(uid, attendee_hint, &h.ctx.cache).await
}

#[tauri::command]
pub async fn get_rsvp_response(
    uid: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Option<String>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::calendar::get_rsvp_response(uid, &h.ctx.cache).await
}

#[tauri::command]
pub async fn import_calendar_file(
    calendar_id: String,
    path: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<ImportCalendarReport, UnkaiError> {
    let path = granted_paths::check(path)?;
    let h = profile_ctx(&window, &reg)?;
    cmds::calendar::import_calendar_file(calendar_id, path, &h.ctx.cache, h.ctx.ui.as_ref()).await
}

#[tauri::command(async)]
pub fn is_event_in_calendar(
    uid: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<bool, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::calendar::is_event_in_calendar(uid, &h.ctx.cache)
}

#[tauri::command(async)]
pub fn is_invite_cancelled(
    uid: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<bool, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::calendar::is_invite_cancelled(uid, &h.ctx.cache)
}

#[tauri::command]
pub async fn list_nextcloud_calendars(
    nc_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<Vec<CalendarSummary>, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::calendar::list_nextcloud_calendars(nc_id, &h.ctx.cache).await
}

#[tauri::command(async)]
pub fn parse_event_invite(bytes: Bytes) -> Result<InviteSummary, UnkaiError> {
    cmds::calendar::parse_event_invite(bytes.0)
}

#[tauri::command(async)]
pub fn parse_ics_file(path: String) -> Result<Vec<unkai_core::models::CalendarEvent>, UnkaiError> {
    cmds::calendar::parse_ics_file(granted_paths::check(path)?)
}

#[tauri::command(async)]
pub fn record_cancelled_invite(
    uid: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::calendar::record_cancelled_invite(uid, &h.ctx.cache)
}

#[tauri::command]
pub async fn respond_to_invite(
    calendar_id: String,
    raw_ics: String,
    partstat: String,
    attendee_hint: Option<String>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::calendar::respond_to_invite(calendar_id, raw_ics, partstat, attendee_hint, &h.ctx.cache)
        .await
}

#[tauri::command]
pub async fn rsvp_existing_event(
    event_id: String,
    partstat: String,
    attendee_hint: Option<String>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::calendar::rsvp_existing_event(event_id, partstat, attendee_hint, &h.ctx.cache).await
}

#[tauri::command]
pub fn set_nextcloud_calendar_hidden(
    calendar_id: String,
    hidden: bool,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::calendar::set_nextcloud_calendar_hidden(calendar_id, hidden, &h.ctx.cache)
}

#[tauri::command]
pub fn set_nextcloud_calendar_muted(
    calendar_id: String,
    muted: bool,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::calendar::set_nextcloud_calendar_muted(calendar_id, muted, &h.ctx.cache)
}

#[tauri::command]
pub fn snooze_event_reminder(
    key: String,
    snooze_until_iso: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::calendar::snooze_event_reminder(key, snooze_until_iso, &h.ctx.reminders)
}

#[tauri::command]
pub async fn sync_calendar_by_id(
    calendar_id: String,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::calendar::sync_calendar_by_id(calendar_id, &h.ctx.cache).await
}

#[tauri::command]
pub async fn sync_nextcloud_calendars(
    nc_id: String,
    ask_again: Option<bool>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<SyncCalendarsReport, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::calendar::sync_nextcloud_calendars(nc_id, ask_again.unwrap_or(false), &h.ctx.cache).await
}

#[tauri::command]
pub async fn update_calendar_event(
    event_id: String,
    input: CalendarEventInput,
    original: Option<CalendarEventInput>,
    scope: Option<SeriesScope>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<CalendarEvent, UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::calendar::update_calendar_event(
        event_id,
        input,
        original,
        scope,
        &h.ctx.cache,
        h.ctx.ui.as_ref(),
    )
    .await
}

#[tauri::command]
pub async fn update_nextcloud_calendar(
    calendar_id: String,
    display_name: Option<String>,
    color: Option<String>,
    window: tauri::Window,
    reg: State<'_, ProfileRegistry>,
) -> Result<(), UnkaiError> {
    let h = profile_ctx(&window, &reg)?;
    cmds::calendar::update_nextcloud_calendar(calendar_id, display_name, color, &h.ctx.cache).await
}
