<script lang="ts">
  /**
   * CalendarInviteCard — RSVP UI for inbound mail carrying a
   * `text/calendar; method=REQUEST` attachment (#58, iMIP).
   *
   * Surfaced by `MailView` whenever the open message has at least
   * one `text/calendar` attachment.  The card shows the invite's
   * title + time slot + location/url so the user can sanity-check
   * the slot before responding, then sends an RSVP via
   * `send_event_rsvp` (silent — no Compose modal).
   *
   * The full ICS bytes ride through `raw_ics` so the REPLY can
   * preserve the original UID and propagate the user's PARTSTAT
   * back without re-fetching anything.
   */

  import * as api from './api'
  import { formatError } from './errors'
  import Avatar from './Avatar.svelte'
  import Icon from './Icon.svelte'
  import Select from './Select.svelte'
  import { partstatLabel } from './partstat'
  import { m } from '../paraglide/messages'
  import { getLocale } from '../paraglide/runtime'

  /** Mirrors the Rust `EventAttendee` struct.  Optional fields
   *  are `null` over IPC; we treat them as missing. */
  interface InviteAttendee {
    email: string
    common_name?: string | null
    status?: string | null
  }

  /** Mirrors the Rust `InviteSummary` returned by
   *  `parse_event_invite`.  `rawIcs` is the original ICS body —
   *  passed back verbatim to `send_event_rsvp` so the REPLY
   *  carries the right UID / DTSTAMP / SEQUENCE. */
  export interface InviteSummary {
    /** Calendar-level METHOD (REQUEST / REPLY / CANCEL …).
     *  `MailView` filters on this to suppress the card for
     *  non-REQUEST messages. */
    method: string | null
    uid: string
    summary: string
    start: string
    end: string
    location: string | null
    url: string | null
    organizerEmail: string | null
    organizerName: string | null
    attendees: InviteAttendee[]
    rawIcs: string
  }

  let {
    invite,
    onresponded,
  }: {
    invite: InviteSummary
    /** Fires after a successful RSVP so the parent can
     *  optimistically update the mail's read state, hide the
     *  card, etc. */
    onresponded?: (partstat: 'ACCEPTED' | 'DECLINED' | 'TENTATIVE') => void
  } = $props()

  /** Calendar picker rows mirroring `CalendarSummary` — fetched
   *  from every connected Nextcloud account so the user can drop
   *  the accepted event into any of their calendars. */
  interface CalendarRow {
    id: string
    nextcloud_account_id: string
    display_name: string
    color: string | null
    last_synced_at: string | null
    hidden?: boolean
    /** Layer-2 visibility — set from the calendar sidebar's
     *  swatch toggle.  Muted calendars stay in the picker
     *  (the user might still want to drop the accepted event
     *  there), but their events are excluded from the day
     *  preview so the "what's already on my day" view matches
     *  what the user actually has visible in CalendarView. */
    muted?: boolean
    /** CalDAV-derived read-only flag (#236).  The accept-into
     *  picker filters these out — accepting an invite into a
     *  read-only calendar would fail server-side. */
    read_only?: boolean
  }
  /** Slim mirror of the Rust `CalendarEvent` — we only consume
   *  the fields needed to lay the preview out (id for calendar
   *  lookup + key, start/end for positioning, summary for the
   *  hover title). */
  interface PreviewEvent {
    id: string
    summary: string
    start: string
    end: string
    /** Attendee list — used to detect the current user's
     *  PARTSTAT so we can render existing events with the
     *  same tentative/declined treatment as the agenda grid. */
    attendees?: InviteAttendee[] | null
  }
  let calendars = $state<CalendarRow[]>([])
  let selectedCalendarId = $state<string | null>(null)
  let calendarsLoading = $state(true)
  /** Best-effort hint for the backend: the address from the
   *  inbound ATTENDEE list that matches one of the user's
   *  configured mail accounts.  Backend treats it as the
   *  highest-priority candidate when picking the row to mutate
   *  + identify with on Sabre's principal CUA.  Stays `null`
   *  when the invite uses an address Unkai doesn't have a
   *  matching account for; backend falls back to NC profile
   *  email + mail-account list. */
  let attendeeHint = $state<string | null>(null)

  /** Lower-cased email addresses identifying the current user.
   *  Loaded from the configured mail accounts on mount and
   *  used to find the user's own ATTENDEE row in any preview
   *  event so we can apply the same tentative / declined
   *  visuals the agenda grid uses. */
  let userIdentities = $state<Set<string>>(new Set())
  $effect(() => {
    void api.accounts.getAccounts()
      .then((rows) => {
        const set = new Set<string>()
        for (const r of rows) if (r.email) set.add(r.email.toLowerCase())
        userIdentities = set
      })
      .catch(() => {})
  })

  /** Return the user's PARTSTAT on an existing preview event,
   *  or `null` if the event has no attendee row matching the
   *  user — matches the semantics of CalendarView's
   *  `userPartstatIs`. */
  function userPartstatOn(ev: PreviewEvent): string | null {
    if (userIdentities.size === 0) return null
    for (const a of ev.attendees ?? []) {
      if (userIdentities.has(a.email.toLowerCase())) {
        return (a.status ?? '').toUpperCase() || null
      }
    }
    return null
  }

  // ── The user's day ──────────────────────────────────────────
  // What else is on the calendars that day, next to the invitation.
  let previewLoading = $state(false)
  let previewError = $state('')
  /** Currently-displayed day in the preview.  Initialised to
   *  the invite's local day on first open; the prev/next day
   *  arrows mutate this without changing the invite itself.
   *  Reads `invite.start` via the locally-ignored hint so the
   *  Svelte 5 compiler knows we deliberately seed once and
   *  don't track invite updates here (the auto-scroll effect
   *  re-targets the slot whenever the invite uid changes). */
  // svelte-ignore state_referenced_locally
  let previewDate = $state<Date>(new Date(invite.start))
  /** Events keyed by `YYYY-MM-DD` so navigating back to a
   *  previously-loaded day is instant — IPC + expansion only
   *  hits the cache the first time the user lands on a date. */
  let previewEventsByDate = $state<Map<string, PreviewEvent[]>>(new Map())
  function dayKey(d: Date): string {
    return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`
  }
  let previewEvents = $derived(previewEventsByDate.get(dayKey(previewDate)) ?? [])
  let previewLoaded = $derived(previewEventsByDate.has(dayKey(previewDate)))

  /** Map calendar id → row, for colour + display-name lookup
   *  in the preview block.  `eventCalendarId(ev.id)` recovers
   *  the calendar id from the composite event id. */
  const calendarsById = $derived.by(() => {
    const m = new Map<string, CalendarRow>()
    for (const c of calendars) m.set(c.id, c)
    return m
  })
  function eventCalendarId(id: string): string {
    return id.split('::').slice(0, 2).join('::')
  }

  async function loadPreviewForDate(d: Date) {
    const key = dayKey(d)
    if (previewEventsByDate.has(key) || previewLoading) return
    previewLoading = true
    previewError = ''
    try {
      const dayStart = new Date(d.getFullYear(), d.getMonth(), d.getDate())
      const dayEnd = new Date(dayStart)
      dayEnd.setDate(dayEnd.getDate() + 1)
      const activeIds = calendars
        .filter((c) => !c.hidden && !c.muted)
        .map((c) => c.id)
      const ev =
        activeIds.length === 0
          ? []
          : await api.calendar.getCachedEvents({
              calendarIds: activeIds,
              rangeStart: dayStart.toISOString(),
              rangeEnd: dayEnd.toISOString(),
            })
      // Re-bind so Svelte's reactivity picks up the new entry.
      const next = new Map(previewEventsByDate)
      next.set(key, ev)
      previewEventsByDate = next
    } catch (e) {
      previewError = formatError(e) || m.invite_preview_failed()
    } finally {
      previewLoading = false
    }
  }

  // Once the calendars are known: the invited day, with this invitation in it.
  $effect(() => {
    if (cardReady && !calendarsLoading && !previewLoaded && !previewError) void loadPreviewForDate(previewDate)
  })
  function shiftPreviewDay(deltaDays: number) {
    const next = new Date(
      previewDate.getFullYear(),
      previewDate.getMonth(),
      previewDate.getDate() + deltaDays,
    )
    previewDate = next
    if (!previewEventsByDate.has(dayKey(next))) void loadPreviewForDate(next)
  }

  // ── Mini day-grid layout ───────────────────────────────────
  // All 24 hours, scrolled to an hour before the invitation.
  const HOUR_PX = 34
  const PREVIEW_TOTAL_PX = 24 * HOUR_PX

  /** Local-midnight of the currently-displayed day. */
  let previewDayStart = $derived(
    new Date(
      previewDate.getFullYear(),
      previewDate.getMonth(),
      previewDate.getDate(),
    ),
  )
  let previewDayEnd = $derived.by(() => {
    const d = new Date(previewDayStart)
    d.setDate(d.getDate() + 1)
    return d
  })
  function minutesFromDayStart(iso: string, dayStart: Date): number {
    return (new Date(iso).getTime() - dayStart.getTime()) / 60000
  }
  /** Top + height (px) on the full-day axis, clamped to the
   *  visible 24h window of `previewDayStart`.  Events that
   *  spill in from the previous day clamp to top:0, and events
   *  that bleed past midnight clamp to the bottom — instead of
   *  silently dropping. */
  function blockGeometry(
    startISO: string,
    endISO: string,
  ): { top: number; height: number } | null {
    const s = Math.max(0, minutesFromDayStart(startISO, previewDayStart))
    const e = Math.min(
      24 * 60,
      minutesFromDayStart(endISO, previewDayStart),
    )
    if (e <= s) return null
    return {
      top: (s / 60) * HOUR_PX,
      height: ((e - s) / 60) * HOUR_PX,
    }
  }
  /** True iff the invite's slot intersects the day currently
   *  being previewed.  When the user has navigated to a
   *  different day with the arrows, the proposed slot is
   *  hidden because it doesn't belong on that day. */
  let proposedOnPreviewedDay = $derived.by(() => {
    const start = new Date(invite.start).getTime()
    const end = new Date(invite.end).getTime()
    return (
      end > previewDayStart.getTime() && start < previewDayEnd.getTime()
    )
  })

  /** Localised "Wed, Apr 29" label for the day currently
   *  shown in the preview — drives the centre label between
   *  the prev/next day arrows. */
  let previewDayLabel = $derived(
    previewDate.toLocaleDateString(getLocale(), {
      weekday: 'short',
      month: 'short',
      day: 'numeric',
    }),
  )

  // Auto-scroll the preview to the proposed slot the first time
  // the user opens the details panel, then once again whenever
  // they navigate to a different invite (different uid).  Avoids
  // both (a) opening on the 00:00–08:00 dead zone and (b)
  // re-snapping if the user manually scrolls within the panel.
  let previewScrollEl: HTMLDivElement | undefined = $state()
  // Track the (uid, day) pair we last auto-scrolled for so
  // arrow-day-navigation re-centers the viewport on the new
  // day's "interesting hours" (proposed slot if present, else
  // 08:00 as a sensible default), but doesn't fight the user
  // if they manually scroll within a day.
  let lastScrollKey = $state<string | null>(null)
  $effect(() => {
    if (!previewScrollEl) return
    const key = `${invite.uid}|${dayKey(previewDate)}`
    if (lastScrollKey === key) return
    let targetMin: number
    if (proposedOnPreviewedDay) {
      targetMin = Math.max(
        0,
        minutesFromDayStart(invite.start, previewDayStart),
      )
    } else {
      targetMin = 8 * 60
    }
    const target = Math.max(0, (targetMin / 60) * HOUR_PX - HOUR_PX)
    previewScrollEl.scrollTop = target
    lastScrollKey = key
  })

  /** Display name preference for an attendee chip: "You" when
   *  the row matches one of the user's configured mail account
   *  identities (the address the invite landed on), CN if
   *  given, else the local-part of the email so a list of bare
   *  emails doesn't fill the panel with redundant "@domain"
   *  suffixes. */
  function attendeeName(a: InviteAttendee): string {
    if (userIdentities.has(a.email.toLowerCase())) return m.event_you()
    if (a.common_name && a.common_name.trim()) return a.common_name.trim()
    const at = a.email.indexOf('@')
    return at > 0 ? a.email.slice(0, at) : a.email
  }

  /** Two-letter avatar fallback for the attendee chips — same
   *  pattern EventEditor's chips use so the visual rhythm
   *  carries across surfaces. */
  function attendeeInitials(a: InviteAttendee): string {
    const src = attendeeName(a).trim()
    if (!src) return '?'
    const parts = src.split(/\s+/).filter(Boolean)
    if (parts.length === 1) return parts[0][0].toUpperCase()
    return (parts[0][0] + parts[parts.length - 1][0]).toUpperCase()
  }

  // ── Contact-photo lookup for attendee chips (#179) ──────────
  // Mirrors EventEditor's pattern: warm a small per-card cache
  // keyed by lowercase email, then resolve `<img src>` against
  // the `contact-photo://` scheme.  Falls back to initials when
  // the address has no vCard photo.
  interface ContactEmail {
    kind: string
    value: string
  }
  interface ContactRow {
    id: string
    display_name: string
    email: ContactEmail[]
    organization: string | null
    photo_mime: string | null
  }
  let contactsByEmail = $state<Map<string, ContactRow>>(new Map())
  $effect(() => {
    void api.contacts.searchContacts({ query: '', limit: 500 })
      .then((rows) => {
        const map = new Map<string, ContactRow>()
        for (const c of rows) {
          for (const e of c.email) {
            if (e.value) map.set(e.value.toLowerCase(), c)
          }
        }
        contactsByEmail = map
      })
      .catch(() => {})
  })
  function attendeePhotoUrl(a: InviteAttendee): string | null {
    const c = contactsByEmail.get(a.email.toLowerCase())
    if (!c || !c.photo_mime) return null
    return api.platform.assetUrl(c.id, 'contact-photo')
  }

  /** Optimistic PARTSTAT overrides keyed by lower-cased email,
   *  applied on top of the static `invite.attendees` snapshot
   *  so the user's chip flips to their just-picked response
   *  the moment the RSVP IPC succeeds — without waiting for a
   *  CalDAV round-trip + resync to land a fresh `invite` prop. */
  let attendeeStatusOverrides = $state<Map<string, string>>(new Map())
  function effectiveStatus(a: InviteAttendee): string {
    // 1) In-session override — set when the user clicks Accept /
    //    Tentative / Decline.
    const override = attendeeStatusOverrides.get(a.email.toLowerCase())
    if (override) return override.toUpperCase()
    // 2) Persisted PARTSTAT from `respondedAs`, which the mount
    //    effect hydrates from the cached calendar event (and the
    //    fallback `rsvp_responses` table).  This keeps the user's
    //    own chip stamped with their answer when they reopen the
    //    invite later — without it, the chip would reset to the
    //    static `invite.attendees` PARTSTAT (typically NEEDS-
    //    ACTION on the original REQUEST body).
    if (respondedAs && userIdentities.has(a.email.toLowerCase())) {
      return respondedAs
    }
    return (a.status ?? 'NEEDS-ACTION').toUpperCase()
  }
  /** `HH:MM` from an ISO timestamp, in local time — matches the
   *  display the rest of the card uses for `timeRange`. */
  function fmtClock(iso: string): string {
    return new Date(iso).toLocaleTimeString(undefined, {
      hour: '2-digit',
      minute: '2-digit',
    })
  }
  let proposedRangeLabel = $derived(`${fmtClock(invite.start)}–${fmtClock(invite.end)}`)

  /** Recover the bare VEVENT UID from a composite calendar
   *  event id (`{nc_id}::{cal_path}::{uid}` or
   *  `{…}::{uid}::occ::{epoch}`).  Used to detect whether the
   *  proposed invite already lives on one of the user's
   *  calendars. */
  function eventUid(id: string): string {
    const parts = id.split('::')
    return parts[2] ?? ''
  }
  /** When the proposed event is *already* on a visible
   *  calendar (e.g. the user accepted earlier), pull that row
   *  out of the preview list so we can render the proposed
   *  slot in its real calendar colour + PARTSTAT visual
   *  instead of the generic "primary outline" placeholder. */
  let matchedExistingEvent = $derived(
    previewEvents.find((ev) => eventUid(ev.id) === invite.uid) ?? null,
  )
  let proposedExistsInCalendar = $derived(matchedExistingEvent !== null)
  let proposedCalendarColor = $derived(
    matchedExistingEvent
      ? (calendarsById.get(eventCalendarId(matchedExistingEvent.id))?.color ?? '#2bb0ed')
      : null,
  )

  // Fetch calendars + the user's default-calendar setting on
  // mount.  Both go through Tauri.  We don't gate the card on
  // these completing (the user can read the invite while the
  // picker spins up), but we do disable the buttons until the
  // selection is established.
  $effect(() => {
    calendarsLoading = true
    void Promise.all([
      api.settings.getAppSettings(),
      (async () => {
        const accounts = await api.nextcloud.getNextcloudAccounts()
        const all: CalendarRow[] = []
        for (const acc of accounts) {
          try {
            const cs = await api.calendar.getCachedCalendars({
              ncId: acc.id,
            })
            all.push(...cs)
          } catch (e) {
            console.warn('CalendarInviteCard: get_cached_calendars failed', e)
          }
        }
        return all.filter((c) => !c.hidden)
      })(),
      (async () => {
        // Match the invite's ATTENDEE list against the user's
        // configured mail accounts so the backend has a verified
        // address-that-is-actually-in-the-invite to use as the
        // mutation target.  Skips silently when the lookup
        // fails — backend has its own fallbacks.
        try {
          const list = await api.accounts.getAccounts()
          const owned = new Set(
            list.map((a) => a.email.toLowerCase()).filter(Boolean),
          )
          return (
            invite.attendees
              .map((a) => a.email)
              .find((addr) => owned.has(addr.toLowerCase())) ?? null
          )
        } catch {
          return null
        }
      })(),
    ])
      .then(([settings, list, hint]) => {
        calendars = list
        attendeeHint = hint
        const def = settings.default_calendar_id
        if (def && list.some((c) => c.id === def)) {
          selectedCalendarId = def
        } else if (list.length > 0) {
          selectedCalendarId = list[0].id
        }
      })
      .catch((e) => {
        console.warn('CalendarInviteCard: failed to load calendars', e)
      })
      .finally(() => {
        calendarsLoading = false
      })
  })

  type Partstat = 'ACCEPTED' | 'DECLINED' | 'TENTATIVE'
  let busy = $state<Partstat | null>(null)
  let respondedAs = $state<Partstat | null>(null)
  let error = $state('')
  /** True until the partstat lookup for the *current* invite
   *  has completed at least once.  The action row is suppressed
   *  while this is true so the user never sees the fresh
   *  Accept/Decline buttons flash and snap to the post-reply
   *  state — the row appears in its final shape directly.
   *
   *  Tracked per-UID so navigating to a different invite
   *  re-gates rendering, but in-place reactivity (e.g.
   *  `attendeeHint` arriving from a parallel effect) does NOT
   *  re-trigger the gate: the previously-resolved state stays
   *  visible while we re-query in the background, no flicker. */
  let partstatLoadedUid = $state<string | null>(null)
  /** Tracks completion of the parallel cancellation probe
   *  (`is_invite_cancelled` + `is_event_in_calendar`).  Paired
   *  with `partstatLoadedUid` to gate the *entire card* — not
   *  just the action row.  Without that broader gate the
   *  outer flavour (blue REQUEST border vs red CANCEL border,
   *  the title strikethrough, the leading icon) paints in
   *  REQUEST mode for a moment and then snaps to CANCEL once
   *  `cancelledLater` lands, which the user reads as a
   *  flicker.  Holding the card until both probes are in lets
   *  it appear in its final flavour from the first paint. */
  let cancellationProbedUid = $state<string | null>(null)
  let cardReady = $derived(
    !!invite.uid &&
      partstatLoadedUid === invite.uid &&
      cancellationProbedUid === invite.uid,
  )
  /** Set when MailView has previously seen a `METHOD:CANCEL`
   *  mail for this UID — flips the card to the cancelled
   *  flavour even when the user is viewing the original
   *  REQUEST.  Probed once on mount via `is_invite_cancelled`;
   *  null until the lookup resolves (treated as "not cancelled
   *  yet" — the card renders the regular RSVP UI in that
   *  window so we never *hide* the buttons by mistake while
   *  waiting). */
  let cancelledLater = $state(false)
  // Card flavour:
  //   - REQUEST → Accept / Tentative / Decline RSVP UI (unless
  //     post-hoc cancellation has been recorded for the UID,
  //     in which case it flips to the cancelled banner so the
  //     user can't unwittingly answer a cancelled meeting).
  //   - CANCEL  → "Remove from my calendar" affordance.
  let isCancel = $derived(
    (invite.method ?? '').toUpperCase() === 'CANCEL' || cancelledLater,
  )
  let dismissingCancel = $state(false)
  let dismissed = $state(false)
  /** Whether a calendar entry for this UID currently exists
   *  locally — drives the CANCEL flavour's affordance.  Probed
   *  on mount via `is_event_in_calendar`; null until the lookup
   *  resolves.  When the event isn't in any cached calendar
   *  (user never accepted, or already removed it), we hide the
   *  "Remove from my calendar" button and show a passive line
   *  instead — there's nothing to remove. */
  let eventInCalendar = $state<boolean | null>(null)
  $effect(() => {
    const uid = invite.uid
    // Same logic as the partstat effect: only reset on UID
    // changes, never on incidental re-fires — so the resolved
    // state stays visible while we re-probe.
    if (cancellationProbedUid !== uid) {
      eventInCalendar = null
      cancelledLater = false
    }
    if (!uid) return
    void Promise.all([
      api.calendar.isEventInCalendar({ uid }),
      api.calendar.isInviteCancelled({ uid }),
    ])
      .then(([present, cancelled]) => {
        if (invite.uid !== uid) return
        eventInCalendar = present
        cancelledLater = cancelled
      })
      .catch((e) => {
        console.warn('cancellation/in-calendar probe failed', e)
      })
      .finally(() => {
        if (invite.uid === uid) cancellationProbedUid = uid
      })
  })
  async function dismissCancelledEvent() {
    if (dismissingCancel || dismissed) return
    error = ''
    dismissingCancel = true
    try {
      await api.calendar.dismissCancelledEvent({ uid: invite.uid })
      dismissed = true
    } catch (e) {
      error = formatError(e) || m.invite_remove_failed()
    } finally {
      dismissingCancel = false
    }
  }

  // Re-hydrate the post-reply state whenever the invite changes
  // (the user clicked through to a different mail).  Source of
  // truth = the user's ATTENDEE PARTSTAT on the cached calendar
  // event (synced from CalDAV), which captures changes made via
  // NC web UI / phone / any other client too.  Falls back to the
  // local `rsvp_responses` table when the event isn't in the
  // calendar cache yet (e.g. first-time render before the
  // background sync completes).  Keyed by UID since a single
  // invite can show up in multiple folders / accounts and
  // should agree everywhere.
  // Hydrate the post-reply state whenever the open invite
  // changes.  Two sources of truth, in priority order:
  //   1. The cached calendar event's user-PARTSTAT (after a
  //      CalDAV delta sync).  Authoritative server-side state
  //      — captures changes made via NC web UI / phone / any
  //      other CalDAV client.
  //   2. The local `rsvp_responses` table — last-resort
  //      fallback used only when (1) returns null (the event
  //      isn't on any calendar any more — common after a CANCEL
  //      flow or after the user manually removed the event).
  //      Without this, the card would forget the user's
  //      previous response the moment the calendar entry is
  //      gone.  We only trust it when the cached event is
  //      genuinely missing — never when it's present with a
  //      different PARTSTAT — so stale rsvp_responses entries
  //      don't override authoritative server state.
  // Render is NOT gated on either lookup resolving:
  // `respondedAs` starts null so fresh Accept/Decline buttons
  // render immediately and only get replaced when a valid
  // prior PARTSTAT comes back.
  $effect(() => {
    const uid = invite.uid
    // Only reset the post-reply state when the user actually
    // navigated to a different invite — not on incidental
    // reactive re-fires (e.g. `attendeeHint` arriving later).
    // That keeps the resolved state visible while a background
    // re-query runs, and prevents the "fresh buttons flash and
    // snap" the user complained about.
    if (partstatLoadedUid !== uid) {
      respondedAs = null
      error = ''
    }
    if (!uid) return
    void (async () => {
      try {
        const valid = (s: string | null): s is Partstat =>
          s === 'ACCEPTED' || s === 'DECLINED' || s === 'TENTATIVE'
        const partstat = await api.calendar.getEventPartstatForUser(
          { uid, attendeeHint: attendeeHint },
        )
        if (invite.uid !== uid) return
        if (valid(partstat)) {
          respondedAs = partstat
        } else {
          // No PARTSTAT on a calendar event — try the local
          // persistence table.
          const local = await api.calendar.getRsvpResponse({ uid })
          if (invite.uid !== uid) return
          respondedAs = valid(local) ? local : null
        }
      } catch (e) {
        console.warn('partstat hydration failed', e)
      } finally {
        if (invite.uid === uid) partstatLoadedUid = uid
      }
    })()
  })

  /** Pre-reply (or "change to") imperative label for each option. */
  function actionLabel(p: Partstat): string {
    if (p === 'ACCEPTED') return m.invite_accept()
    if (p === 'DECLINED') return m.invite_decline()
    return m.invite_tentative()
  }

  /** Format the meeting slot the user is being asked to commit to.
   *  Same shape as the body block Compose injects (sameDay → one
   *  date, otherwise two full timestamps) so the visual language
   *  stays consistent across "I'm sending one" and "I got one". */
  let timeRange = $derived.by(() => {
    const start = new Date(invite.start)
    const end = new Date(invite.end)
    const sameDay =
      start.getFullYear() === end.getFullYear() &&
      start.getMonth() === end.getMonth() &&
      start.getDate() === end.getDate()
    // Dates have words in them and follow the app's language, times
    // follow the system (12 or 24 hours).
    const day = (d: Date, weekday?: 'short') =>
      d.toLocaleDateString(getLocale(), { weekday, year: 'numeric', month: 'short', day: 'numeric' })
    return sameDay
      ? `${day(start, 'short')} · ${fmtClock(invite.start)} – ${fmtClock(invite.end)}`
      : `${day(start)}, ${fmtClock(invite.start)} – ${day(end)}, ${fmtClock(invite.end)}`
  })

  /** Approximate duration string ("1h 30m") for the time slot —
   *  helps the user decide quickly whether they can fit the
   *  meeting in. */
  let durationLabel = $derived.by(() => {
    const ms = new Date(invite.end).getTime() - new Date(invite.start).getTime()
    if (!isFinite(ms) || ms <= 0) return ''
    const totalMin = Math.round(ms / 60_000)
    const hours = Math.floor(totalMin / 60)
    const mins = totalMin % 60
    if (hours === 0) return m.duration_minutes({ minutes: mins })
    if (mins === 0) return m.duration_hours({ hours })
    return m.duration_hours_minutes({ hours, minutes: mins })
  })

  async function rsvp(partstat: Partstat) {
    // Allow clicking the same response again as a no-op, but
    // skip while a request's already in flight so a double-click
    // doesn't double-PUT.
    if (busy) return
    if (respondedAs === partstat) return
    if (!selectedCalendarId) {
      error = m.invite_pick_calendar()
      return
    }
    error = ''
    busy = partstat
    try {
      // The backend writes the user's PARTSTAT into the chosen
      // calendar via CalDAV.  Nextcloud's iMIP plugin (NC 30+
      // Mail Provider) handles the REPLY mail to the organiser
      // automatically — the client never touches SMTP for RSVPs.
      // For DECLINED, the backend PUT-then-DELETEs so the
      // organiser is notified but the entry doesn't clutter the
      // user's calendar.
      await api.calendar.respondToInvite({
        calendarId: selectedCalendarId,
        rawIcs: invite.rawIcs,
        partstat,
        attendeeHint,
      })
      respondedAs = partstat
      onresponded?.(partstat)
      // Optimistically flip the user's row in the attendee chip
      // strip so the emoji reflects the just-picked response
      // without waiting for a fresh `invite` prop to land.
      // Keyed by the resolved attendee email if we have one, else
      // every userIdentities entry (covers aliases / address
      // variants so the right row matches whichever address NC
      // has on the ATTENDEE line).
      const next = new Map(attendeeStatusOverrides)
      const targets = attendeeHint
        ? [attendeeHint.toLowerCase()]
        : Array.from(userIdentities)
      for (const t of targets) next.set(t, partstat)
      attendeeStatusOverrides = next
      // Drop the per-day events cache so the day preview re-fetches
      // and immediately reflects the just-recorded RSVP — the
      // proposed slot's "is this on my calendar?" detection and
      // the matched event's PARTSTAT visual both depend on
      // `previewEvents`.  Reset the auto-scroll key so the
      // viewport snaps back to the proposed slot like a fresh
      // open (otherwise the user would have to scroll manually
      // to see the new "✉ invite" treatment land).
      previewEventsByDate = new Map()
      lastScrollKey = null
    } catch (e) {
      error = formatError(e) || m.invite_answer_failed()
    } finally {
      busy = null
    }
  }
</script>

{#snippet block(title: string, start: string, end: string, colour: string | undefined, status: string | null, tip: string)}
  {const at = $derived(blockGeometry(start, end))}
  {#if at}
    <div
      class={['uk-ce absolute! left-9 right-0', status !== 'ACCEPTED' && status !== null && 'ten', status === 'DECLINED' && 'line-through']}
      style="top: {at.top}px; height: {Math.max(at.height, 17)}px; {at.height < 26 ? 'padding-block: 0; font-size: 12px;' : ''} {colour ? `--k: ${colour}` : ''}"
      title={tip}
    >
      <b>{title}{at.height < 26 ? `, ${fmtClock(start)}` : ''}</b>
    </div>
  {/if}
{/snippet}

{#if cardReady}
  {const title = $derived(invite.summary || m.event_untitled())}
  <section class="uk-card grid @container grid-cols-1 bg-(--uk-sheet)" aria-label={title}>
    <div class="grid @xl:grid-cols-[minmax(0,1fr)_294px]">
      <div class="uk-col gap-4 p-[22px]">
        <div class="uk-col gap-1">
          <span class="uk-r flex-wrap">
            <b class={['text-[17px] font-semibold leading-[22px]', isCancel && 'line-through']}>{title}</b>
            {#if isCancel}<span class="uk-chip err">{m.invite_cancelled()}</span>{/if}
          </span>
          <!-- First of all "does this fit" -->
          <span class="uk-s2">{timeRange}{durationLabel ? ` (${durationLabel})` : ''}</span>
        </div>

        <dl class="uk-kv grid-cols-[96px_minmax(0,1fr)]!">
          {#if invite.location}
            <dt>{m.invite_where()}</dt>
            <dd>{invite.location}</dd>
          {/if}
          {#if invite.url}
            <dt>{m.invite_link()}</dt>
            <dd class="uk-el"><a class="uk-lnk" href={invite.url}>{invite.url}</a></dd>
          {/if}
          {#if invite.attendees.length > 0}
            <dt>{m.invite_attendees_label()}</dt>
            <dd class="flex flex-wrap gap-1.5">
              {#each invite.attendees as a (a.email)}
                {const status = $derived(effectiveStatus(a).toUpperCase())}
                <span class="uk-chip pl-1!" title={`${a.email}, ${partstatLabel(status)}`}>
                  <Avatar photo={attendeePhotoUrl(a)} displayName={attendeeName(a)} size={18} />
                  <span class="uk-el max-w-[150px]">{attendeeName(a)}</span>
                  {#if status === 'ACCEPTED' || status === 'DECLINED' || status === 'TENTATIVE'}
                    <span
                      class={status === 'ACCEPTED' ? 'text-ok' : status === 'DECLINED' ? 'text-err' : 'text-warn'}
                      aria-label={m.partstat_response({ answer: partstatLabel(status) })}
                    >
                      <Icon name={status === 'ACCEPTED' ? 'rsvp-accept' : status === 'DECLINED' ? 'rsvp-decline' : 'rsvp-tentative'} size={14} />
                    </span>
                  {/if}
                </span>
              {/each}
            </dd>
          {/if}
          <!-- Where the event goes.  Gone after an answer: moving it would
               need another way. -->
          {#if !isCancel && !respondedAs && calendars.length > 1}
            <dt class="self-center">{m.invite_add_to()}</dt>
            <dd>
              <Select
                id="rsvp-calendar"
                size="sm"
                class="w-full"
                ariaLabel={m.invite_add_to()}
                bind:value={selectedCalendarId}
                options={calendars.map((c) => ({ value: c.id, label: c.display_name }))}
                disabled={calendarsLoading}
              />
            </dd>
          {/if}
        </dl>

        {#if error}<p class="uk-sm text-err" role="alert">{error}</p>{/if}

        {#if isCancel}
          <!-- The organiser dropped the meeting: all that is left is to
               remove the own copy. -->
          <p class="uk-s2">{m.invite_organizer_cancelled()}</p>
          {#if dismissed}
            <p class="uk-m">{m.invite_removed()}</p>
          {:else if eventInCalendar === false}
            <p class="uk-m">{m.invite_not_in_calendar()}</p>
          {:else}
            <button
              class="uk-btn sml dng self-start"
              disabled={dismissingCancel || eventInCalendar === null}
              onclick={() => void dismissCancelledEvent()}
            >
              <Icon name={dismissingCancel ? 'loading' : 'trash'} size={16} />
              {dismissingCancel ? m.invite_removing() : m.invite_remove()}
            </button>
          {/if}
        {:else}
          <div class="uk-r flex-wrap" role="group" aria-label={m.invite_your_answer()}>
            {#each ['ACCEPTED', 'TENTATIVE', 'DECLINED'] as Partstat[] as p (p)}
              {const chosen = $derived(respondedAs === p)}
              <button
                class={['uk-btn sml', chosen && 'sel']}
                aria-pressed={chosen}
                disabled={busy !== null}
                title={!respondedAs
                  ? actionLabel(p)
                  : chosen
                    ? m.invite_current_answer()
                    : m.invite_change_answer_title({ answer: partstatLabel(p) })}
                onclick={() => void rsvp(p)}
              >
                {#if busy === p}
                  <Icon name="loading" size={16} />
                {:else if chosen}
                  <Icon name="check" size={16} />
                {/if}
                {chosen ? partstatLabel(p) : actionLabel(p)}
              </button>
            {/each}
          </div>
        {/if}
      </div>

      <div class="uk-col gap-2 bg-(--uk-raised) px-[18px] pb-0 pt-3.5">
        <div class="uk-r">
          <span class="uk-grow uk-sm uk-s2">
            {dayKey(previewDate) === dayKey(new Date(invite.start)) ? m.invite_your_day() : previewDayLabel}
          </span>
          <button class="uk-ib t" title={m.invite_previous_day()} aria-label={m.invite_previous_day()} onclick={() => shiftPreviewDay(-1)}>
            <Icon name="nav-backward" size={14} />
          </button>
          <button class="uk-ib t" title={m.invite_next_day()} aria-label={m.invite_next_day()} onclick={() => shiftPreviewDay(1)}>
            <Icon name="nav-forward" size={14} />
          </button>
        </div>
        {#if previewError}
          <p class="uk-sm text-err pb-3.5">{previewError}</p>
        {:else}
          <!-- `contain: size` lets the text on the left decide the height. -->
          <div bind:this={previewScrollEl} class="uk-scr relative min-h-[200px]!" style="contain: size">
            <div class="relative" style="height: {PREVIEW_TOTAL_PX}px">
              {#each { length: 24 } as _, h (h)}
                <span class="uk-m absolute left-0 text-xs leading-4" style="top: {h * HOUR_PX - (h ? 8 : 0)}px">{h}</span>
                <span class="absolute left-7 right-0 h-px bg-(--uk-line)" style="top: {h * HOUR_PX}px"></span>
              {/each}
              {#each previewEvents.filter((ev) => eventUid(ev.id) !== invite.uid) as ev (ev.id)}
                {const cal = $derived(calendarsById.get(eventCalendarId(ev.id)))}
                {@render block(
                  ev.summary || m.event_untitled(),
                  ev.start,
                  ev.end,
                  cal?.color ?? undefined,
                  userPartstatOn(ev) ?? 'ACCEPTED',
                  `${ev.summary || m.event_untitled()}, ${fmtClock(ev.start)}–${fmtClock(ev.end)}${cal ? `, ${cal.display_name}` : ''}`,
                )}
              {/each}
              <!-- This invitation: in the colour of its calendar once it is in
                   one (#236), striped before. -->
              {#if proposedOnPreviewedDay}
                {@render block(
                  title,
                  invite.start,
                  invite.end,
                  proposedCalendarColor ?? undefined,
                  proposedExistsInCalendar ? (respondedAs ?? 'ACCEPTED') : 'NEEDS-ACTION',
                  proposedExistsInCalendar
                    ? m.invite_tooltip_in_calendar({ title, answer: partstatLabel(respondedAs ?? 'ACCEPTED') })
                    : m.invite_tooltip_proposed({ title }),
                )}
              {/if}
            </div>
          </div>
        {/if}
      </div>
    </div>
  </section>
{/if}
