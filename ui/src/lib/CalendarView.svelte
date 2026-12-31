<script lang="ts">
  /**
   * CalendarView — week grid layout.
   *
   * Layout: seven day columns with a 24h time axis, events positioned
   * absolutely inside each column, plus an all-day strip above the
   * grid. Navigation is week-at-a-time with a "Today" shortcut.
   *
   * # Fetch strategy
   *
   * On mount we pull a broad window (±6 months) so week navigation
   * feels instant. When the user scrolls past the edge of the loaded
   * window, we extend it (`rangeAround`) and re-query the
   * backend — recurrence expansion is per-query server-side, so this
   * falls out cleanly without any client-side expansion.
   *
   * # Data flow
   *
   * - `init()` → accounts → `reloadFromCache(window)` → background sync.
   * - Week nav → adjust `currentWeekStart` → derived `weekEvents`
   *   filters the in-memory `events` array.
   * - Out-of-window nav → `ensureWindowCovers()` re-fetches with a
   *   widened window.
   *
   * # What's deliberately out of scope
   *
   * Event editing, month/day toggle, click-to-create, drag-to-resize
   * — each of those is its own issue. This component stays a
   * read-only week renderer.
   */

  import { untrack } from 'svelte'
  import * as api from './api'
  import type { ImportCalendarReport } from './api/types'
  import CalendarGrid from './CalendarGrid.svelte'
  import { calendarIdOf } from './calendarEvents'
  import { addDays, rangeAround } from './calendarRange'
  import { anchorRect, cursorAnchor, keepOnScreen } from './coords'
  import { formatError } from './errors'
  import FileImportDialog from './FileImportDialog.svelte'
  import Icon from './Icon.svelte'
  import { m } from '../paraglide/messages'
  import { getLocale } from '../paraglide/runtime'
  import EventEditor, { type SavedEvent } from './EventEditor.svelte'
  import Select from './Select.svelte'
  import MiniMonth from './MiniMonth.svelte'
  import { mondayOf, weekNumber } from './monthGrid'

  interface Props {
    /** When set (by the in-app reminder card's "Show event"
     *  action, #203), CalendarView opens this event's editor
     *  as soon as the matching event is loaded into `events`.
     *  CalendarView fires `oneventfocused` immediately after
     *  to clear the parent's state so the same id doesn't
     *  re-trigger on a later mount. */
    focusEventId?: string | null
    oneventfocused?: () => void
    /** Opens with the week of this day instead of the current one. */
    startDay?: Date | null
  }
  const {
    focusEventId = null,
    oneventfocused,
    startDay = null,
  }: Props = $props()

  // ── Types (mirror the Rust models) ──────────────────────────
  interface NextcloudAccount {
    id: string
    server_url: string
    username: string
    display_name?: string | null
  }
  interface CalendarSummary {
    id: string
    nextcloud_account_id: string
    display_name: string
    color: string | null
    last_synced_at: string | null
    /** Layer 1 (Settings). `true` removes the calendar from the sidebar
     *  entirely. Toggled from NextcloudSettings' per-calendar checkboxes. */
    hidden?: boolean
    /** Layer 2 (sidebar swatch). `true` keeps the calendar in the sidebar
     *  but stops its events from painting on the agenda grid. Toggled via
     *  the coloured swatch button in the CalendarView sidebar. */
    muted?: boolean
    /** CalDAV-derived read-only flag (#236).  Drives the
     *  EventEditor's picker filter + Delete-button hide. */
    read_only?: boolean
  }
  interface EventAttendee {
    email: string
    common_name?: string | null
    status?: string | null
  }
  interface EventReminder {
    trigger_minutes_before: number
    action?: string | null
  }
  interface CalendarEvent {
    id: string
    summary: string
    description: string | null
    start: string // RFC3339
    end: string
    location: string | null
    rrule: string | null
    rdate: string[]
    exdate: string[]
    recurrence_id: string | null
    url?: string | null
    transparency?: string | null
    attendees?: EventAttendee[]
    reminders?: EventReminder[]
  }

  // ── Fetch-window constants ──────────────────────────────────
  // Initial load covers ±6 months — almost every week-nav stays
  // inside this span without hitting the backend. Picked empirically:
  // Nextcloud parsing overhead for a year of events is fine (<200ms
  // on the test account) but memory in Svelte gets chatty past that.
  const INITIAL_PAST_DAYS = 180
  const INITIAL_FUTURE_DAYS = 180

  // ── State ───────────────────────────────────────────────────
  let accounts = $state<NextcloudAccount[]>([])
  let calendars = $state<CalendarSummary[]>([])
  let events = $state<CalendarEvent[]>([])

  let loading = $state(true)
  let syncing = $state(false)
  let error = $state('')
  let syncErrors = $state<string[]>([])

  // Current navigation focus: the Monday of the visible week.
  let currentWeekStart = $state<Date>(mondayOf(untrack(() => startDay) ?? new Date()))
  // Live "now", for the line at the current time and for what is past.
  let now = $state(new Date())
  $effect(() => {
    const id = setInterval(() => {
      now = new Date()
    }, 30_000)
    return () => clearInterval(id)
  })
  // What range of data we currently have fetched. Tracked so week
  // nav can tell whether it's crossing into uncached territory and
  // trigger an extension.
  let loadedRangeStart = $state<Date>(new Date(0))
  let loadedRangeEnd = $state<Date>(new Date(0))

  // Layer 2: muted calendars' events are hidden from the grid. Derived
  // as a Set for O(1) per-event lookup. Newly-discovered calendars
  // default to unmuted automatically (Set of exceptions, not inclusions).
  const mutedCalendarIds = $derived(
    new Set(calendars.filter((c) => c.muted).map((c) => c.id)),
  )
  /** Calendars shown in the sidebar: everything not hidden by Settings
   *  (Layer 1). The muted flag (Layer 2) only affects event rendering. */
  const sidebarCalendars = $derived(calendars.filter((c) => !c.hidden))

  /** Pretty hostname extracted from a Nextcloud `server_url`,
   *  e.g. "https://cloud.example.com/" → "cloud.example.com".
   *  Falls back to the raw URL on parse failure so the user
   *  always sees *something* identifying the server. */
  function ncHostname(serverUrl: string): string {
    try {
      return new URL(serverUrl).host
    } catch {
      return serverUrl
    }
  }
  /** Sidebar calendars grouped by their owning NC account, in
   *  the order the accounts were configured.  Each group gets a
   *  divider + hostname header so users with multiple servers
   *  can tell at a glance which calendars belong where. */
  const sidebarGroups = $derived.by(() => {
    const byNc = new Map<string, CalendarSummary[]>()
    for (const c of sidebarCalendars) {
      const list = byNc.get(c.nextcloud_account_id) ?? []
      list.push(c)
      byNc.set(c.nextcloud_account_id, list)
    }
    const out: { ncId: string; label: string; calendars: CalendarSummary[] }[] = []
    // Walk `accounts` first so the visual order matches the
    // Settings list; fall back to insertion order for any
    // calendar whose account isn't in `accounts` yet (still
    // loading).
    const seen = new Set<string>()
    for (const a of accounts) {
      const list = byNc.get(a.id)
      if (!list) continue
      out.push({
        ncId: a.id,
        label: a.server_url ? ncHostname(a.server_url) : m.nextcloud_settings_kind_local(),
        calendars: list,
      })
      seen.add(a.id)
    }
    for (const [ncId, list] of byNc) {
      if (seen.has(ncId)) continue
      out.push({ ncId, label: ncId, calendars: list })
    }
    return out
  })
  /** Calendars whose events paint on the grid: sidebar calendars that
   *  are also not muted (Layer 2). */
  const visibleCalendars = $derived(sidebarCalendars.filter((c) => !c.muted))

  // ── Calendar management (Issue #82) ─────────────────────────
  // Right-click a calendar row → Rename / Change color / Delete.
  // Top-level `+` button → new calendar modal with name + color.
  // Each operation owns its own `$state` slot, mirroring the
  // folder-management pattern in Sidebar.svelte so the same UX
  // shape carries across the app.

  /** Right-click menu state — anchors a popup at `{x, y}` for the
   *  selected calendar. */
  let calendarContextMenu = $state<{
    calendar: CalendarSummary
    x: number
    y: number
  } | null>(null)

  /** Inline rename — `calendar_id` while the row's text is swapped
   *  for an `<input>`. Matches the folder-rename pattern. */
  let renamingCalendarId = $state<string | null>(null)
  let calendarRenameValue = $state('')

  /** Active color-picker modal, if any. `color` is the current
   *  working swatch — `commit` writes it via `update_calendar`. */
  let colorPicker = $state<{ calendar: CalendarSummary; color: string } | null>(null)

  /** "New calendar" modal state. Only open when non-null; `ncId`
   *  is the target Nextcloud account (auto-picked when there's
   *  only one, user-picked otherwise via a small account select). */
  let newCalendarForm = $state<{
    ncId: string
    displayName: string
    color: string
  } | null>(null)

  /** Destructive-op confirm. */
  let deleteCalendarConfirm = $state<CalendarSummary | null>(null)

  /** Shared busy / error slots — gate double-clicks during an
   *  in-flight CalDAV request, surface errors inline. */
  let calendarOpBusy = $state(false)
  let calendarOpError = $state('')

  const COLOR_PRESETS = [
    '#2bb0ed', '#4caf50', '#8e44ad', '#e67e22', '#e74c3c', '#f39c12',
    '#16a085', '#34495e', '#c0392b', '#d35400', '#27ae60', '#2980b9',
  ]

  function openCalendarContextMenu(e: MouseEvent, calendar: CalendarSummary, at = cursorAnchor(e)) {
    e.preventDefault()
    // Any existing edit loses focus when the menu opens on a
    // different row — cleaner than juggling priorities.
    renamingCalendarId = null
    calendarContextMenu = { calendar, ...at }
    calendarOpError = ''
  }

  function openNewCalendar(ncId: string) {
    calendarContextMenu = null
    renamingCalendarId = null
    calendarOpError = ''
    newCalendarForm = { ncId, displayName: '', color: COLOR_PRESETS[0] }
  }

  function closeCalendarContextMenu() {
    calendarContextMenu = null
    calendarOpError = ''
  }

  $effect(() => {
    if (!calendarContextMenu) return
    const onDocMouseDown = () => closeCalendarContextMenu()
    const onDocKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') closeCalendarContextMenu()
    }
    document.addEventListener('mousedown', onDocMouseDown)
    document.addEventListener('keydown', onDocKey)
    return () => {
      document.removeEventListener('mousedown', onDocMouseDown)
      document.removeEventListener('keydown', onDocKey)
    }
  })

  /** Closes whichever dialog about a calendar is open. */
  function closeCalendarDialog() {
    newCalendarForm = null
    colorPicker = null
    deleteCalendarConfirm = null
    calendarOpError = ''
  }

  // Esc dismisses the dialogs about a calendar — same UX shortcut as
  // the EventEditor.  Skip if the account-picker dropdown is open
  // (its own listbox handles Esc to close just the dropdown).
  $effect(() => {
    if (!newCalendarForm && !colorPicker && !deleteCalendarConfirm) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return
      if (document.querySelector('[role="listbox"]')) return
      e.preventDefault()
      closeCalendarDialog()
    }
    document.addEventListener('keydown', onKey)
    return () => document.removeEventListener('keydown', onKey)
  })

  // Esc dismisses the import modal (#518) — same shortcut as the
  // "New calendar" modal above, with the same listbox guard so an
  // open calendar-picker dropdown closes first.
  $effect(() => {
    if (!importForm) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return
      if (document.querySelector('[role="listbox"]')) return
      if (importBusy) return
      e.preventDefault()
      importForm = null
    }
    document.addEventListener('keydown', onKey)
    return () => document.removeEventListener('keydown', onKey)
  })

  /** Refresh the calendar list + events from the cache after a
   *  mutation. Uses the current visible range so the agenda picks
   *  up any CASCADE deletes from the removed calendar. */
  async function refreshCalendars() {
    if (loadedRangeStart.getTime() > 0) {
      await reloadFromCache(loadedRangeStart, loadedRangeEnd)
    }
  }

  async function commitCalendarRename() {
    if (!renamingCalendarId || calendarOpBusy) return
    const id = renamingCalendarId
    const current = calendars.find((c) => c.id === id)
    const newName = calendarRenameValue.trim()
    if (!current || !newName || newName === current.display_name) {
      renamingCalendarId = null
      calendarRenameValue = ''
      return
    }
    calendarOpBusy = true
    try {
      await api.calendar.updateNextcloudCalendar({
        calendarId: id,
        displayName: newName,
        color: null,
      })
      renamingCalendarId = null
      calendarRenameValue = ''
      await refreshCalendars()
    } catch (e) {
      calendarOpError = formatError(e) || m.calendar_rename_failed()
    } finally {
      calendarOpBusy = false
    }
  }

  function cancelCalendarRename() {
    renamingCalendarId = null
    calendarRenameValue = ''
  }

  async function commitColorChange() {
    if (!colorPicker || calendarOpBusy) return
    const { calendar, color } = colorPicker
    calendarOpBusy = true
    try {
      await api.calendar.updateNextcloudCalendar({
        calendarId: calendar.id,
        displayName: null,
        color,
      })
      colorPicker = null
      await refreshCalendars()
    } catch (e) {
      calendarOpError = formatError(e) || m.calendar_color_failed()
    } finally {
      calendarOpBusy = false
    }
  }

  async function commitNewCalendar() {
    if (!newCalendarForm || calendarOpBusy) return
    const { ncId, displayName, color } = newCalendarForm
    const trimmed = displayName.trim()
    if (!trimmed) return
    calendarOpBusy = true
    try {
      await api.calendar.createNextcloudCalendar({
        ncId,
        displayName: trimmed,
        color,
      })
      newCalendarForm = null
      await refreshCalendars()
    } catch (e) {
      calendarOpError = formatError(e) || m.calendar_new_failed()
    } finally {
      calendarOpBusy = false
    }
  }

  async function confirmCalendarDelete() {
    if (!deleteCalendarConfirm || calendarOpBusy) return
    const { id } = deleteCalendarConfirm
    calendarOpBusy = true
    try {
      await api.calendar.deleteNextcloudCalendar({ calendarId: id })
      deleteCalendarConfirm = null
      await refreshCalendars()
    } catch (e) {
      calendarOpError = formatError(e) || m.calendar_delete_failed()
    } finally {
      calendarOpBusy = false
    }
  }

  async function toggleCalendarMuted(c: CalendarSummary) {
    const newMuted = !c.muted
    // Optimistic update so the UI responds instantly.
    const idx = calendars.findIndex((cal) => cal.id === c.id)
    if (idx !== -1) calendars[idx] = { ...calendars[idx], muted: newMuted }
    try {
      await api.calendar.setNextcloudCalendarMuted({ calendarId: c.id, muted: newMuted })
    } catch (e) {
      // Rollback on failure.
      const i = calendars.findIndex((cal) => cal.id === c.id)
      if (i !== -1) calendars[i] = { ...calendars[i], muted: !newMuted }
      calendarOpError = formatError(e) || m.calendar_visibility_failed()
    }
  }

  // ── Event editor state ──────────────────────────────────────
  // The editor is mounted lazily — only when one of these holds a
  // non-null value. Only one is ever set at a time (see openEditor /
  // openCreate / closeEditor). This keeps the modal a single thing on
  // screen no matter how it was triggered.
  let editingEvent = $state<CalendarEvent | null>(null)
  let creatingDraft = $state<{
    calendarId: string
    start: Date
    end: Date
    allDay?: boolean
  } | null>(null)

  // Derived: calendar id → colour (for the coloured stripe on each
  // event block and the all-day pills).
  const colorById = $derived.by(() => {
    const m = new Map<string, string>()
    for (const c of calendars) {
      if (c.color) m.set(c.id, c.color)
    }
    return m
  })

  // Derived: the seven Date objects (one per column) for the current
  // week. Monday → Sunday.
  const weekDays = $derived.by<Date[]>(() => {
    const out: Date[] = []
    for (let i = 0; i < 7; i++) {
      const d = new Date(currentWeekStart)
      d.setDate(d.getDate() + i)
      out.push(d)
    }
    return out
  })

  // "Uncheck a calendar to hide its events".
  const shownEvents = $derived(events.filter((ev) => !mutedCalendarIds.has(calendarIdOf(ev.id))))

  $effect(() => {
    void init()
  })

  /** Lower-cased addresses we consider "the user".  Drives the
   *  "you declined this event" detection — when an event has
   *  an ATTENDEE row whose email matches one of these AND the
   *  row's PARTSTAT is DECLINED, the grid renders it with the
   *  declined visual treatment (transparent fill, coloured
   *  border) instead of the regular filled block.  Loaded once
   *  on init from `get_accounts` (Unkai mail-account emails);
   *  empty by default so events still render correctly when
   *  the lookup fails. */
  let userIdentities = $state<Set<string>>(new Set())

  async function init() {
    loading = true
    error = ''
    try {
      accounts = await api.nextcloud.getNextcloudAccounts()
      if (accounts.length === 0) {
        error = m.calendar_view_no_account()
        loading = false
        return
      }
      // Best-effort identity load — failure leaves the set
      // empty and "user-declined" detection silently no-ops
      // (events render normally).
      try {
        const mailAccounts = await api.accounts.getAccounts()
        const set = new Set<string>()
        for (const a of mailAccounts) {
          if (a.email) set.add(a.email.toLowerCase())
        }
        userIdentities = set
      } catch (e) {
        console.warn('CalendarView: identity load failed', e)
      }
      const now = new Date()
      const start = addDays(now, -INITIAL_PAST_DAYS)
      const end = addDays(now, INITIAL_FUTURE_DAYS)
      const range = rangeAround(currentWeekStart, { start, end }) ?? { start, end }
      await reloadFromCache(range.start, range.end)
    } catch (e) {
      error = formatError(e) || m.calendar_view_load_failed()
    } finally {
      loading = false
    }
    // Background sync for anything new server-side. Completes silently
    // except for the banner below the header when errors occur.
    void syncInBackground()
  }

  /** Counts the reloads: a slow answer must not replace a newer one. */
  let reloadNo = 0
  async function reloadFromCache(windowStart: Date, windowEnd: Date) {
    const no = ++reloadNo
    // Collect cached calendars across every connected NC account so a
    // user with multiple Nextclouds sees everything overlaid on one
    // grid.
    const allCalendars: CalendarSummary[] = []
    for (const a of accounts) {
      try {
        const cs = await api.calendar.getCachedCalendars({
          ncId: a.id,
        })
        allCalendars.push(...cs)
      } catch (e) {
        console.warn('get_cached_calendars failed for', a.id, e)
      }
    }
    if (no !== reloadNo) return
    calendars = allCalendars
    if (allCalendars.length === 0) {
      events = []
      loadedRangeStart = windowStart
      loadedRangeEnd = windowEnd
      return
    }
    try {
      const found = await api.calendar.getCachedEvents({
        calendarIds: allCalendars.map((c) => c.id),
        rangeStart: windowStart.toISOString(),
        rangeEnd: windowEnd.toISOString(),
      })
      if (no !== reloadNo) return
      events = found
      loadedRangeStart = windowStart
      loadedRangeEnd = windowEnd
    } catch (e) {
      console.warn('get_cached_events failed:', e)
      if (no === reloadNo) events = []
    }
  }

  /** `askAgain` is for the sync button, see `api.calendar`. */
  async function syncInBackground(askAgain = false) {
    if (syncing) return
    syncing = true
    syncErrors = []
    try {
      for (const a of accounts) {
        try {
          const report = await api.calendar.syncNextcloudCalendars(
            { ncId: a.id, askAgain },
          )
          if (report.errors.length > 0) {
            syncErrors.push(...report.errors)
          }
        } catch (e) {
          console.warn('sync_nextcloud_calendars failed for', a.id, e)
          syncErrors.push(formatError(e) || m.calendar_view_sync_failed({ account: a.display_name || a.username }))
        }
      }
      // Re-query the same window — fresh events from the sync appear
      // without the user doing anything.
      await reloadFromCache(loadedRangeStart, loadedRangeEnd)
    } finally {
      syncing = false
    }
  }

  // ── Navigation ──────────────────────────────────────────────
  function goToToday() {
    void navigateTo(mondayOf(new Date()))
  }
  function prevWeek() {
    void navigateTo(addDays(currentWeekStart, -7))
  }
  function nextWeek() {
    void navigateTo(addDays(currentWeekStart, 7))
  }

  /** Move the visible week, extending the cached window on demand. */
  async function navigateTo(target: Date) {
    currentWeekStart = target
    const range = rangeAround(target, { start: loadedRangeStart, end: loadedRangeEnd })
    if (range) await reloadFromCache(range.start, range.end)
  }

  // ── Formatting & geometry helpers ───────────────────────────

  function weekRangeLabel(): string {
    // Leaves out what both days share, in the order of the language.
    return new Intl.DateTimeFormat(getLocale(), { month: 'long', day: 'numeric', year: 'numeric' }).formatRange(
      weekDays[0],
      weekDays[6],
    )
  }

  function eventColor(ev: CalendarEvent): string {
    return colorById.get(calendarIdOf(ev.id)) ?? '#2bb0ed'
  }

  // ── Editor open / close ─────────────────────────────────────
  /** Pick a sensible default calendar for a fresh `+ New event`.
      Prefers a calendar that is writable, sidebar-visible, and not
      muted; then a writable calendar regardless of mute; then any
      writable calendar at all.  Read-only calendars are skipped
      (#236) so the EventEditor's create-mode picker — which
      filters them out — never lands on a value missing from its
      own options list. */
  const editorCalendars = $derived(
    [visibleCalendars, sidebarCalendars, calendars].find((list) => list.some((c) => !c.read_only)) ??
      visibleCalendars,
  )
  function defaultCalendarId(): string {
    for (const c of sidebarCalendars) {
      if (!c.muted && !c.read_only) return c.id
    }
    for (const c of sidebarCalendars) {
      if (!c.read_only) return c.id
    }
    return calendars.find((c) => !c.read_only)?.id ?? ''
  }

  function openCreateBlank() {
    if (calendars.length === 0) return
    const start = new Date()
    // Round to the next half-hour so the prefilled time looks
    // intentional rather than "11:37".
    start.setMinutes(start.getMinutes() < 30 ? 30 : 60, 0, 0)
    const end = new Date(start)
    end.setHours(end.getHours() + 1)
    creatingDraft = {
      calendarId: defaultCalendarId(),
      start,
      end,
    }
    editingEvent = null
  }

  /** For the time the user swept over in the grid. */
  function openCreateAt(start: Date, end: Date) {
    creatingDraft = { calendarId: defaultCalendarId(), start, end }
    editingEvent = null
  }

  function openEditor(ev: CalendarEvent) {
    editingEvent = ev
    creatingDraft = null
  }

  /** Honour `focusEventId` from the parent (#203 reminder card's
   *  "Show event" action).  Runs whenever either the prop or
   *  the loaded `events` list changes — covers both the case
   *  where the user clicks "Show event" while CalendarView is
   *  already mounted (events already loaded) and the case
   *  where the parent flips to `currentView = 'calendar'` and
   *  CalendarView mounts fresh (events arrive after the
   *  initial fetch resolves).  Looks first in `events` for an
   *  occurrence match (id ends with `::occ::<epoch>` for
   *  recurrence expansions); falls back to a UID-prefix match
   *  so the master event opens when the specific occurrence
   *  hasn't been expanded into the current window. */
  $effect(() => {
    if (!focusEventId) return
    if (events.length === 0) return
    let match = events.find((e) => e.id === focusEventId)
    if (!match) {
      // Try UID-prefix match — `{nc}::{cal}::{uid}` is a prefix
      // of `{nc}::{cal}::{uid}::occ::{epoch}`, so the master
      // catches both directions.
      const parts = focusEventId.split('::')
      if (parts.length >= 3) {
        const prefix = parts.slice(0, 3).join('::')
        match = events.find((e) => e.id.startsWith(prefix))
      }
    }
    if (match) {
      openEditor(match)
      oneventfocused?.()
    }
  })

  function closeEditor() {
    editingEvent = null
    creatingDraft = null
  }

  async function onEditorSaved(_saved?: SavedEvent) {
    // Re-query the loaded window so the new/updated/deleted event
    // shows up.  Outbound iMIP invites for events with attendees
    // are now sent server-side by Nextcloud's iMIP plugin (NC 30+
    // Mail Provider routes them through the user's own SMTP) —
    // nothing for the client to do beyond refreshing the grid.
    await reloadFromCache(loadedRangeStart, loadedRangeEnd)
  }

  // ── Import from file (#518) ─────────────────────────────────
  // Mirrors the ContactsView import modal: pick an `.ics` file +
  // target calendar, run the backend import, show the report in
  // place so the user sees what was skipped and why.
  let importForm = $state<{ calendarId: string; path: string } | null>(null)
  let importBusy = $state(false)
  let importError = $state('')
  let importReport = $state<ImportCalendarReport | null>(null)

  /** Calendars the import can target: everything in the sidebar
      that isn't read-only (#236). Muted calendars stay eligible —
      hiding a calendar's events from the grid doesn't make it a
      wrong place to file new ones. */
  const importableCalendars = $derived(sidebarCalendars.filter((c) => !c.read_only))

  function openImport() {
    importError = ''
    importReport = null
    importForm = { calendarId: defaultCalendarId(), path: '' }
  }

  async function pickImportFile() {
    const picked = await api.calendar.pickCalendarFile()
    if (picked && importForm) {
      importForm.path = picked
      importReport = null
      importError = ''
    }
  }

  /** Display name for the picked file — the dialog returns an
      absolute path; the basename is all the modal needs to show. */
  function importFileName(path: string): string {
    return path.split(/[\\/]/).pop() ?? path
  }

  async function runImport() {
    if (!importForm || !importForm.path || !importForm.calendarId || importBusy) return
    importBusy = true
    importError = ''
    try {
      importReport = await api.calendar.importCalendarFile({
        calendarId: importForm.calendarId,
        path: importForm.path,
      })
      await reloadFromCache(loadedRangeStart, loadedRangeEnd)
    } catch (e) {
      importError = formatError(e)
    } finally {
      importBusy = false
    }
  }

  /** Listen for `calendars-updated` events from the backend
   *  (#236 follow-up).  The CalDAV write-failure fallback fires
   *  this whenever it flips a calendar's `read_only` flag in the
   *  cache after a 403/404 — re-pulling the calendar list here
   *  refreshes EventEditor's `calendars` prop so the
   *  `currentCalendarReadOnly` derived flips and Save/Delete
   *  hide on the in-flight editor instance. */
  $effect(() => {
    // Re-read the cache; the loaded range stays the same.
    return api.subscribe('calendars-updated', () =>
      void reloadFromCache(loadedRangeStart, loadedRangeEnd),
    )
  })
</script>

<aside class="uk-side" aria-label={m.calendar_view_calendars()}>
  <button class="uk-btn pri flex-none" disabled={calendars.length === 0} title={m.calendar_view_new_event_title()} onclick={openCreateBlank}>
    <Icon name="plus" size={18} />
    {m.calendar_view_new_event()}
  </button>

  <MiniMonth week={currentWeekStart} today={now} onpick={(day) => void navigateTo(mondayOf(day))} />

  {#each sidebarGroups as g (g.ncId)}
    <div class="uk-nh">
      <span class="uk-el" title={g.label}>{g.label}</span>
      <button
        class="uk-ib t"
        title={m.calendar_new_title()}
        aria-label={m.calendar_new_title()}
        disabled={calendarOpBusy}
        onclick={() => openNewCalendar(g.ncId)}
      >
        <Icon name="plus" size={16} />
      </button>
    </div>
    {#each g.calendars as c (c.id)}
      {const colour = $derived(c.color ?? 'var(--uk-acc)')}
      {#if renamingCalendarId === c.id}
        <div class="uk-nr hover:bg-transparent!">
          <span class="uk-sq" style="background: {colour}"></span>
          <!-- svelte-ignore a11y_autofocus -->
          <input
            type="text"
            class="uk-fld h-7! px-2!"
            aria-label={m.calendar_menu_rename()}
            bind:value={calendarRenameValue}
            disabled={calendarOpBusy}
            autofocus
            onkeydown={(e) => {
              if (e.key === 'Enter') {
                e.preventDefault()
                void commitCalendarRename()
              } else if (e.key === 'Escape') {
                e.preventDefault()
                cancelCalendarRename()
              }
            }}
            onblur={() => {
              if (renamingCalendarId) void commitCalendarRename()
            }}
          />
        </div>
      {:else}
        <div class="uk-nw" role="listitem" oncontextmenu={(e) => openCalendarContextMenu(e, c)}>
          <!-- Filled: its events are shown.  Outlined: they are not. -->
          <button
            class={['uk-nr', c.muted && 'text-(--uk-muted)!']}
            aria-pressed={!c.muted}
            title={c.muted ? m.calendar_view_show_events() : m.calendar_view_hide_events()}
            onclick={() => void toggleCalendarMuted(c)}
          >
            <span class="uk-sq" style="background: {c.muted ? 'transparent' : colour}; box-shadow: inset 0 0 0 1.5px {colour}"></span>
            <span class="uk-el">{c.display_name}</span>
          </button>
          <button
            class={['uk-ib t uk-hov', calendarContextMenu?.calendar.id === c.id && 'on']}
            title={m.maillist_more()}
            aria-label={m.maillist_more()}
            aria-haspopup="menu"
            onclick={(e) => {
              const box = anchorRect(e.currentTarget)
              openCalendarContextMenu(e, c, { x: box.left, y: box.bottom + 4 })
            }}
          >
            <Icon name="more" size={16} />
          </button>
        </div>
      {/if}
    {/each}
  {/each}
  {#if sidebarCalendars.length === 0 && calendars.length > 0}
    <p class="uk-sm uk-m px-2.5 pt-4">{m.calendar_view_all_hidden()}</p>
  {/if}
  {#if calendarOpError}
    <p class="uk-sm px-2.5 pt-2 text-err wrap-anywhere" role="alert">{calendarOpError}</p>
  {/if}
</aside>

<main class="uk-sheet flex-col">
  <div class="uk-r h-14 flex-none gap-0.5! pl-5 pr-3.5">
    <h2 class="uk-h2 uk-el">{weekRangeLabel()}</h2>
    <span class="uk-sm uk-m whitespace-nowrap pl-2.5">{m.calendar_view_week({ week: weekNumber(currentWeekStart) })}</span>
    <span class="uk-grow"></span>
    <button class="uk-ib" title={m.calendar_view_previous_week()} aria-label={m.calendar_view_previous_week()} onclick={prevWeek}>
      <Icon name="nav-backward" size={16} />
    </button>
    <button class="uk-btn sml" title={m.calendar_view_today()} onclick={goToToday}>{m.date_field_today()}</button>
    <button class="uk-ib" title={m.calendar_view_next_week()} aria-label={m.calendar_view_next_week()} onclick={nextWeek}>
      <Icon name="nav-forward" size={16} />
    </button>
    <span class="uk-sep"></span>
    <button
      class="uk-ib"
      disabled={accounts.length === 0 || syncing}
      title={syncing ? m.calendar_view_syncing() : m.calendar_view_sync_title()}
      aria-label={syncing ? m.calendar_view_syncing() : m.calendar_view_sync()}
      onclick={() => void syncInBackground(true)}
    >
      <Icon name={syncing ? 'loading' : 'sync'} size={18} />
    </button>
    <!-- Import .ics (#518) -->
    <button
      class="uk-ib"
      disabled={importableCalendars.length === 0}
      title={m.calendar_import_title()}
      aria-label={m.calendar_import_button()}
      onclick={openImport}
    >
      <Icon name="upload" size={18} />
    </button>
  </div>

  {#if syncErrors.length > 0}
    <div class="uk-note warn mx-3.5 mb-3 flex-none" role="alert">
      <span class="text-warn"><Icon name="warning" size={18} /></span>
      <span class="uk-tx wrap-anywhere"><b class="font-semibold">{m.calendar_view_sync_errors()}</b> {syncErrors.join(' ')}</span>
    </div>
  {/if}

  {#if loading}
    <p class="uk-empty">{m.calendar_view_loading()}</p>
  {:else if error}
    <div class="uk-note err mx-3.5" role="alert"><span class="uk-tx">{error}</span></div>
  {:else if calendars.length === 0}
    <p class="uk-empty">{@html m.calendar_view_empty_html()}</p>
  {:else}
    <CalendarGrid
      days={weekDays}
      events={shownEvents}
      {now}
      own={userIdentities}
      colorOf={eventColor}
      onopen={openEditor}
      oncreate={openCreateAt}
    />
  {/if}
</main>

{#if creatingDraft}
  <!-- Only pass the *visible* calendars to the editor — the
       dropdown is how the user picks where a new event lands, and
       a hidden calendar shouldn't be a reachable destination. Edit
       mode is unreachable on hidden calendars anyway (their events
       never paint on the grid), so the same filter applies there. -->
  <EventEditor
    mode="create"
    calendars={editorCalendars}
    draft={creatingDraft}
    onclose={closeEditor}
    onsaved={onEditorSaved}
  />
{:else if editingEvent}
  <EventEditor
    mode="edit"
    calendars={sidebarCalendars}
    event={editingEvent}
    onclose={closeEditor}
    onsaved={onEditorSaved}
  />
{/if}

<!-- Right-click context menu for a calendar row. `position: fixed`
     at the click point, z-60 so it sits above modal overlays. -->
{#if calendarContextMenu}
  <div
    class="uk-menu fixed! z-60!"
    style="left: {calendarContextMenu.x}px; top: {calendarContextMenu.y}px;"
    {@attach keepOnScreen}
    role="menu"
    tabindex="-1"
    onmousedown={(e) => e.stopPropagation()}
  >
    <button
      class="uk-mi"
      disabled={calendarOpBusy}
      onclick={() => {
        const c = calendarContextMenu!.calendar
        calendarContextMenu = null
        renamingCalendarId = c.id
        calendarRenameValue = c.display_name
      }}
    >{m.calendar_menu_rename()}</button>
    <button
      class="uk-mi"
      disabled={calendarOpBusy}
      onclick={() => {
        const c = calendarContextMenu!.calendar
        calendarContextMenu = null
        colorPicker = { calendar: c, color: c.color ?? COLOR_PRESETS[0] }
      }}
    >{m.calendar_menu_color()}</button>
    <button
      class="uk-mi d"
      disabled={calendarOpBusy}
      onclick={() => {
        const c = calendarContextMenu!.calendar
        calendarContextMenu = null
        deleteCalendarConfirm = c
      }}
    >{m.calendar_menu_delete()}</button>
  </div>
{/if}

{#snippet swatches(chosen: string, onpick: (color: string) => void)}
  <div class="flex flex-wrap gap-2">
    {#each COLOR_PRESETS as swatch (swatch)}
      <button
        type="button"
        class={[
          'size-7 rounded-full',
          chosen === swatch && 'shadow-[0_0_0_2px_var(--uk-sheet),0_0_0_4px_var(--uk-acc)]',
        ]}
        style="background-color: {swatch}"
        title={swatch}
        aria-label={m.calendar_color_swatch({ color: swatch })}
        aria-pressed={chosen === swatch}
        onclick={() => onpick(swatch)}
      ></button>
    {/each}
  </div>
{/snippet}

{#snippet opError()}
  {#if calendarOpError}
    <div class="uk-note err" role="alert"><span class="uk-tx wrap-break-word">{calendarOpError}</span></div>
  {/if}
{/snippet}

{#if newCalendarForm}
  {const form = $derived(newCalendarForm)}
  <div
    class="uk-veil dim"
    role="dialog"
    aria-modal="true"
    aria-labelledby="new-cal-title"
    tabindex="-1"
    onmousedown={(e) => {
      if (e.target === e.currentTarget) closeCalendarDialog()
    }}
  >
    <div class="uk-dlg">
      <h2 class="uk-h2" id="new-cal-title">{m.calendar_new_title()}</h2>
      {#if accounts.length > 1}
        <div class="uk-lab">
          <span>{m.calendar_new_account()}</span>
          <Select
            class="w-full"
            ariaLabel={m.calendar_new_account()}
            bind:value={newCalendarForm.ncId}
            disabled={calendarOpBusy}
            options={accounts.map((a) => ({
              value: a.id,
              label: `${a.display_name || a.username}, ${a.server_url ? ncHostname(a.server_url) : m.nextcloud_settings_kind_local()}`,
            }))}
          />
        </div>
      {/if}
      <label class="uk-lab">
        <span>{m.calendar_new_name()}</span>
        <!-- svelte-ignore a11y_autofocus -->
        <input
          type="text"
          class="uk-fld"
          placeholder={m.calendar_new_name_placeholder()}
          bind:value={newCalendarForm.displayName}
          disabled={calendarOpBusy}
          autofocus
          onkeydown={(e) => {
            if (e.key === 'Enter' && form.displayName.trim()) {
              e.preventDefault()
              void commitNewCalendar()
            }
          }}
        />
      </label>
      <div class="uk-lab">
        <span>{m.calendar_color()}</span>
        {@render swatches(form.color, (color) => (form.color = color))}
      </div>
      {@render opError()}
      <div class="uk-r justify-end">
        <button class="uk-btn q" disabled={calendarOpBusy} onclick={() => closeCalendarDialog()}>{m.calendar_cancel()}</button>
        <button class="uk-btn pri" disabled={calendarOpBusy || !form.displayName.trim()} onclick={() => void commitNewCalendar()}>
          {calendarOpBusy ? m.calendar_new_creating() : m.calendar_new_create()}
        </button>
      </div>
    </div>
  </div>
{/if}

{#if colorPicker}
  {const picker = $derived(colorPicker)}
  <div
    class="uk-veil dim"
    role="dialog"
    aria-modal="true"
    aria-labelledby="cal-color-title"
    tabindex="-1"
    onmousedown={(e) => {
      if (e.target === e.currentTarget) closeCalendarDialog()
    }}
  >
    <div class="uk-dlg">
      <div class="uk-col gap-0.5">
        <h2 class="uk-h2" id="cal-color-title">{m.calendar_color_title()}</h2>
        <p class="uk-m">{picker.calendar.display_name}</p>
      </div>
      {@render swatches(picker.color, (color) => (picker.color = color))}
      <label class="uk-r">
        <span class="uk-s2">{m.calendar_color_custom()}</span>
        <input type="color" class="h-8 w-12 rounded-lg" bind:value={colorPicker.color} disabled={calendarOpBusy} />
        <span class="uk-mono uk-m">{picker.color}</span>
      </label>
      {@render opError()}
      <div class="uk-r justify-end">
        <button class="uk-btn q" disabled={calendarOpBusy} onclick={() => closeCalendarDialog()}>{m.calendar_cancel()}</button>
        <button class="uk-btn pri" disabled={calendarOpBusy} onclick={() => void commitColorChange()}>
          {calendarOpBusy ? m.calendar_color_saving() : m.calendar_color_save()}
        </button>
      </div>
    </div>
  </div>
{/if}

<!-- Most servers can't bring a calendar back. -->
{#if deleteCalendarConfirm}
  <div
    class="uk-veil dim"
    role="alertdialog"
    aria-modal="true"
    aria-labelledby="cal-delete-title"
    tabindex="-1"
    onmousedown={(e) => {
      if (e.target === e.currentTarget) closeCalendarDialog()
    }}
  >
    <div class="uk-dlg">
      <h2 class="uk-h2" id="cal-delete-title">{m.calendar_delete_title()}</h2>
      <p class="uk-s2">{m.calendar_delete_body({ name: deleteCalendarConfirm.display_name })}</p>
      {@render opError()}
      <div class="uk-r justify-end">
        <button class="uk-btn q" disabled={calendarOpBusy} onclick={() => closeCalendarDialog()}>{m.calendar_cancel()}</button>
        <button class="uk-btn dng" disabled={calendarOpBusy} onclick={() => void confirmCalendarDelete()}>
          {calendarOpBusy ? m.calendar_delete_busy() : m.calendar_delete_submit()}
        </button>
      </div>
    </div>
  </div>
{/if}

{#if importForm}
  {const form = $derived(importForm)}
  <FileImportDialog
    title={m.calendar_import_title()}
    intro={m.calendar_import_intro()}
    fileName={form.path ? importFileName(form.path) : ''}
    ready={!!form.path && !!form.calendarId}
    busy={importBusy}
    error={importError}
    result={importReport
      ? {
          summary: m.calendar_import_summary({
            imported: importReport.imported,
            total: importReport.total,
            skipped: importReport.skipped_duplicates,
          }),
          errors: importReport.errors,
        }
      : undefined}
    onpickfile={() => void pickImportFile()}
    onrun={() => void runImport()}
    onclose={() => (importForm = null)}
  >
    <div class="uk-lab">
      <span>{m.calendar_import_label_calendar()}</span>
      <Select
        class="w-full"
        ariaLabel={m.calendar_import_label_calendar()}
        value={form.calendarId}
        options={importableCalendars.map((c) => ({ value: c.id, label: c.display_name }))}
        onchange={(v) => {
          if (importForm) importForm.calendarId = v
        }}
      />
    </div>
  </FileImportDialog>
{/if}
