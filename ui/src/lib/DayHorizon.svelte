<script lang="ts">
  /**
   * DayHorizon — the bar at the bottom of the window: today as a line.
   *
   * On it are the events of all visible calendars, the tasks due today and
   * the mails the user wants to be reminded of, with a marker at the current
   * time.  Left of it is when mail was last fetched, right of it what comes
   * next and the drafts put aside.
   *
   * It only reads what is cached, so it costs no request: the calendars and
   * tasks are synced by their own views and loops.  The user can switch the
   * line off in the settings; the rest of the bar stays.
   */

  import { untrack } from 'svelte'
  import * as api from './api'
  import type { CalendarEvent, MessageReminder } from './api'
  import { hoursOf, minutesOf, nextOf, placeEvents, positionOf, spanOf } from './dayHorizon'
  import Icon from './Icon.svelte'
  import { meetingUrl } from './meetingUrl'
  import type { MessageRef } from './messageRef'
  import { isNextcloudSource } from './ncSources'
  import { formatDistance } from './relativeTime'
  import { dueDate } from './taskDue'
  import { m } from '../paraglide/messages'
  import { getLocale } from '../paraglide/runtime'

  interface Draft {
    id: string
    subject: string
  }

  interface Props {
    /** Show the line of the day. */
    enabled: boolean
    /** Mail is being fetched. */
    syncing: boolean
    /** When mail was last fetched. */
    syncedAt: Date | null
    /** Names of the accounts the last attempt couldn't reach. */
    unreachable: string[]
    /** Drafts put aside with "minimise". */
    drafts: Draft[]
    /** Goes up when calendars may have changed. */
    refreshToken?: number
    onsync: () => void
    onopencalendar: () => void
    onopentasks: () => void
    onopenmail: (mail: MessageRef) => void
    onrestoredraft: (id: string) => void
    ondiscarddraft: (id: string) => void
  }
  let {
    enabled,
    syncing,
    syncedAt,
    unreachable,
    drafts,
    refreshToken = 0,
    onsync,
    onopencalendar,
    onopentasks,
    onopenmail,
    onrestoredraft,
    ondiscarddraft,
  }: Props = $props()

  interface Entry {
    id: string
    title: string
    start: Date
    end: Date
    place: string | null
    color: string | null
    tentative: boolean
    url: string | null
  }

  let now = $state(new Date())
  let events = $state<Entry[]>([])
  interface DueTask {
    uid: string
    summary: string
    /** Due on the day, without a time. */
    isDay: boolean
    due: Date
  }
  let tasks = $state<DueTask[]>([])
  let reminders = $state<MessageReminder[]>([])
  let ownAddresses: string[] = []

  $effect(() => {
    const timer = window.setInterval(() => (now = new Date()), 30_000)
    return () => window.clearInterval(timer)
  })

  const DAY_MS = 86_400_000
  function dayOf(date: Date): { from: Date; to: Date } {
    const from = new Date(date.getFullYear(), date.getMonth(), date.getDate())
    return { from, to: new Date(date.getFullYear(), date.getMonth(), date.getDate() + 1) }
  }

  function isTentative(event: CalendarEvent): boolean {
    return (event.attendees ?? []).some(
      (a: { email: string; status?: string | null }) =>
        a.status?.toUpperCase() === 'TENTATIVE' && ownAddresses.includes(a.email.toLowerCase()),
    )
  }

  /** Requests are numbered: a slow answer must not replace a newer one. */
  let latest = 0
  async function load() {
    const call = ++latest
    const { from, to } = dayOf(new Date())
    try {
      const accounts = await api.nextcloud.getNextcloudAccounts()
      ownAddresses = (await api.accounts.getAccounts()).map((a) => a.email.toLowerCase())
      const calendars = (
        await Promise.all(accounts.map((a) => api.calendar.getCachedCalendars({ ncId: a.id })))
      )
        .flat()
        .filter((c) => !c.hidden && !c.muted)
      const colors = new Map(calendars.map((c) => [c.id, c.color]))
      const found = calendars.length
        ? await api.calendar.getCachedEvents({
            calendarIds: calendars.map((c) => c.id),
            rangeStart: from.toISOString(),
            rangeEnd: to.toISOString(),
          })
        : []
      const lists = await Promise.all(
        accounts
          .filter((a) => isNextcloudSource(a) && a.capabilities?.tasks)
          .map((a) => api.tasks.listNextcloudTasks({ ncId: a.id }).catch(() => [])),
      )
      const due = await api.mail.listMessageReminders({
        until: Math.floor(to.getTime() / 1000),
      })
      if (call !== latest) return
      events = found
        .map((e) => ({
          id: e.id,
          title: e.summary || m.event_untitled(),
          start: new Date(e.start),
          end: new Date(e.end),
          place: e.location && !/^https?:/i.test(e.location) ? e.location : null,
          color: colors.get(calendarOf(e.id, colors)) ?? null,
          tentative: isTentative(e),
          url: meetingUrl(e),
        }))
        // All-day events have no place on a line of hours.
        .filter((e) => e.end.getTime() - e.start.getTime() < DAY_MS && e.end > from && e.start < to)
        .sort((a, b) => a.start.getTime() - b.start.getTime())
      tasks = lists
        .flat()
        .filter((t) => t.due && t.status !== 'COMPLETED' && t.status !== 'CANCELLED')
        .map((t) => ({ uid: t.uid, summary: t.summary, isDay: t.due_is_day, due: dueDate(t) }))
        .filter((t): t is DueTask => t.due !== null && t.due >= from && t.due < to)
      reminders = due
    } catch (e) {
      console.warn('loading the day horizon failed', e)
    }
  }

  /** Event IDs start with the ID of their calendar. */
  function calendarOf(eventId: string, calendars: Map<string, unknown>): string {
    for (const id of calendars.keys()) if (eventId.startsWith(`${id}::`)) return id
    return ''
  }

  // Again when something may have changed, every five minutes, and at
  // midnight, when `today` becomes another day.
  const today = $derived(dayOf(now).from.getTime())
  $effect(() => {
    void refreshToken
    void today
    if (!enabled) return
    untrack(() => void load())
    const timer = window.setInterval(() => void load(), 300_000)
    const unlisten = (['calendars-updated', 'message-reminder'] as const).map((name) =>
      api.subscribe(name, () => void load()),
    )
    return () => {
      window.clearInterval(timer)
      for (const fn of unlisten) fn()
    }
  })

  // ── What is drawn ───────────────────────────────────────────
  const span = $derived(spanOf(events, now))
  const at = (date: Date) => positionOf(minutesOf(date, now), span)
  const next = $derived(enabled ? nextOf(events, now) : null)

  const placed = $derived(placeEvents(events, span, now))

  const dayTasks = $derived(tasks.filter((t) => t.isDay))
  const ticks = $derived([
    // Tasks without a time share a mark where the day begins.
    ...(dayTasks.length
      ? [{
          key: 'tasks-of-the-day',
          x: 0,
          tip: m.horizon_day_tasks_tip({ titles: dayTasks.map((t) => t.summary).join(', ') }),
          open: onopentasks,
        }]
      : []),
    ...tasks.filter((t) => !t.isDay).map((t) => ({
      key: `task-${t.uid}`,
      x: at(t.due),
      tip: m.horizon_task_tip({ title: t.summary, time: clock(t.due) }),
      open: onopentasks,
    })),
    ...reminders.map((r) => ({
      key: `mail-${r.account_id}-${r.folder}-${r.uid}`,
      x: at(new Date(r.remind_at * 1000)),
      tip: m.horizon_reminder_tip({
        title: r.subject || m.mail_no_subject(),
        time: clock(new Date(r.remind_at * 1000)),
      }),
      open: () => onopenmail({ accountId: r.account_id, folder: r.folder, uid: r.uid }),
    })),
  ])

  function clock(date: Date): string {
    return date.toLocaleTimeString(getLocale(), { hour: '2-digit', minute: '2-digit' })
  }
  const range = (e: Entry) => m.horizon_time_range({ start: clock(e.start), end: clock(e.end) })

  function join(url: string) {
    openEvent = null
    void api.system.openUrl({ url }).catch((e) => console.warn('open_url for a meeting failed', e))
  }

  // ── The event the user clicked ──────────────────────────────
  let openEvent = $state<(Entry & { x: number }) | null>(null)
  $effect(() => {
    if (!openEvent) return
    const close = () => (openEvent = null)
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && close()
    const timer = setTimeout(() => document.addEventListener('mousedown', close), 0)
    document.addEventListener('keydown', onKey)
    return () => {
      clearTimeout(timer)
      document.removeEventListener('mousedown', close)
      document.removeEventListener('keydown', onKey)
    }
  })

  const syncText = $derived(
    syncing
      ? m.horizon_syncing()
      : unreachable.length > 0
        ? m.horizon_unreachable({ accounts: unreachable.join(', ') })
        : syncedAt
          ? m.horizon_synced({ time: clock(syncedAt) })
          : m.horizon_not_synced(),
  )
</script>

<footer class="uk-hz" data-tour="horizon">
  <div class="uk-st">
    <button
      class="uk-ib t -ml-2"
      title={m.horizon_sync_now()}
      aria-label={m.horizon_sync_now()}
      disabled={syncing}
      onclick={onsync}
    >
      <Icon name="sync" size={16} class={syncing ? 'animate-spin' : ''} />
    </button>
    <span class={['uk-tx uk-el', unreachable.length > 0 && !syncing && 'text-warn']} title={syncText} aria-live="polite">{syncText}</span>
  </div>

  {#if enabled}
    <div
      class="uk-tr"
      role="group"
      aria-label={m.horizon_label({
        date: now.toLocaleDateString(getLocale(), { weekday: 'long', day: 'numeric', month: 'long' }),
      })}
    >
      <div class="uk-bl"></div>
      {#each hoursOf(span) as h (h)}
        <span class="uk-hr" style="left: {positionOf(h * 60, span)}%">{h}</span>
      {/each}
      {#each placed as e (e.id)}
        {const tip = $derived(m.horizon_event_tip({ title: e.title, time: range(e) }))}
        <button
          class={['uk-ev', e.past && 'past', e.tentative && 'ten']}
          style="left: {e.x}%; width: {e.width}%; --uk-ev: {e.color ?? 'var(--uk-acc)'}"
          title={tip}
          aria-label={tip}
          onclick={() => (openEvent = e)}
        >
          <span class="uk-tl" style="width: {e.titleShare}%">{e.past ? '' : e.title}</span>
          <span class="uk-bk" style="width: {e.barShare}%"></span>
        </button>
      {/each}
      {#each ticks as t (t.key)}
        <button class="uk-tk" style="left: {t.x}%" title={t.tip} aria-label={t.tip} onclick={t.open}>
          <span></span>
        </button>
      {/each}
      <span class="uk-nowl" style="left: {at(now)}%"></span>
      <span class="uk-nowt" style="left: {at(now)}%"></span>

      {#if openEvent}
        <div
          class="uk-menu bottom-14 w-[340px] gap-3 p-4"
          style="left: clamp(0px, {openEvent.x}%, calc(100% - 340px))"
          role="dialog"
          tabindex="-1"
          aria-label={openEvent.title}
          onmousedown={(e) => e.stopPropagation()}
        >
          <div class="uk-col gap-0.5">
            <b class="text-base font-semibold leading-[22px]">{openEvent.title}</b>
            <span class="uk-s2">{range(openEvent)}</span>
            {#if openEvent.place}<span class="uk-sm uk-m">{openEvent.place}</span>{/if}
          </div>
          <div class="uk-r">
            {#if openEvent.url}
              {const url = $derived(openEvent.url)}
              <button class="uk-btn pri sml" onclick={() => join(url)}>{m.horizon_join()}</button>
            {/if}
            <button
              class="uk-btn sml"
              onclick={() => {
                openEvent = null
                onopencalendar()
              }}
            >
              {m.horizon_open_calendar()}
            </button>
          </div>
        </div>
      {/if}
    </div>
  {:else}
    <div class="uk-grow"></div>
  {/if}

  <div class="uk-nx">
    {#each drafts as draft (draft.id)}
      {const subject = $derived(draft.subject || m.compose_minimized_no_subject())}
      <span class="uk-tk2 h-9! bg-sheet! pr-1 pl-3 shadow-[0_0_0_1px_var(--uk-line)]">
        <button
          class="uk-r uk-el max-w-[180px]"
          title={m.compose_minimized_item_title({ subject })}
          onclick={() => onrestoredraft(draft.id)}
        >
          <Icon name="drafts" size={16} class="shrink-0" />
          <span class="uk-el">{subject}</span>
        </button>
        <button
          class="uk-ib t"
          title={m.compose_minimized_item_close_title()}
          aria-label={m.compose_minimized_item_close_aria_label()}
          onclick={() => ondiscarddraft(draft.id)}
        >
          <Icon name="close" size={14} />
        </button>
      </span>
    {/each}
    {#if next}
      <span class="uk-col uk-sm text-right leading-[17px]!">
        <span class="uk-m block first-letter:uppercase">{formatDistance(next.start, now)}</span>
        <span class="uk-el max-w-[168px]">{next.title}</span>
      </span>
      {#if next.url}
        {const url = $derived(next.url)}
        <button class="uk-btn sml" onclick={() => join(url)}>{m.horizon_join()}</button>
      {/if}
    {/if}
  </div>
</footer>
