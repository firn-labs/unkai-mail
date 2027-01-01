<script lang="ts">
  /**
   * EventDay — the day of the event in `EventEditor`, as the calendar shows
   * it: what comes before and after, and the event itself in between.
   *
   * The event can be dragged to another time.  The arrows lead to other days,
   * without moving it: a click or a sweep there does.  Like `DayPanel` it
   * only reads what is cached.
   */

  import CalendarGrid from './CalendarGrid.svelte'
  import type { ShownEvent } from './calendarEvents'
  import { addDays, dayRange } from './calendarRange'
  import { keepFresh, NO_EVENTS, readEvents, type DayEvents } from './dayEvents'
  import { chosenSpan } from './gridDrag'
  import Icon from './Icon.svelte'
  import { isSameDay } from './monthGrid'
  import { m } from '../paraglide/messages'
  import { getLocale } from '../paraglide/runtime'

  interface Props {
    title: string
    start: Date
    end: Date
    /** Of its calendar. */
    color: string | null
    /** The event as it is stored, which `start` and `end` stand in for. */
    eventId?: string
    /** Without it the time is fixed. */
    onpick?: (start: Date, end: Date) => void
  }
  let { title, start, end, color, eventId, onpick }: Props = $props()

  const PICKED = 'picked'
  const startDay = $derived(dayRange(start).start.getTime())
  /** The day the user went to; null follows the event.  It does so again
   *  as soon as the event is on another day. */
  let looked = $derived.by<Date | null>(() => {
    void startDay
    return null
  })
  const shownAt = $derived(looked ? dayRange(looked).start.getTime() : startDay)
  const day = $derived(new Date(shownAt))

  let now = $state(new Date())
  $effect(() => {
    const timer = window.setInterval(() => (now = new Date()), 30_000)
    return () => window.clearInterval(timer)
  })

  let found = $state.raw<DayEvents>(NO_EVENTS)
  $effect(() => {
    const range = dayRange(day)
    let over = false
    const load = () =>
      void readEvents(range)
        .then((events) => {
          if (!over) found = events
        })
        .catch((e) => console.warn('loading the day of the event failed', e))
    load()
    const stop = keepFresh(load, ['calendars-updated'])
    return () => {
      over = true
      stop()
    }
  })

  const events = $derived<ShownEvent[]>([
    ...found.events.filter((e) => e.id !== eventId),
    { id: PICKED, summary: title, start: start.toISOString(), end: end.toISOString() },
  ])

  function show(date: Date) {
    looked = isSameDay(date, start) ? null : date
  }
  function pick(from: Date, to: Date) {
    looked = null
    onpick?.(from, to)
  }
</script>

<section class="uk-col gap-1.5" aria-label={m.day_panel_label()}>
  <div class="uk-r min-h-8 gap-1!">
    <span class="uk-sm uk-s2 uk-el uk-grow" aria-live="polite">
      {day.toLocaleDateString(getLocale(), { weekday: 'long', day: 'numeric', month: 'long' })}
    </span>
    {#if looked}
      <button type="button" class="uk-btn q sml" onclick={() => (looked = null)}>{m.free_busy_to_event()}</button>
    {/if}
    <button type="button" class="uk-ib t" title={m.day_panel_previous()} aria-label={m.day_panel_previous()} onclick={() => show(addDays(day, -1))}>
      <Icon name="nav-backward" size={14} />
    </button>
    <button type="button" class="uk-ib t" title={m.day_panel_next()} aria-label={m.day_panel_next()} onclick={() => show(addDays(day, 1))}>
      <Icon name="nav-forward" size={14} />
    </button>
  </div>
  <div class="flex h-[264px] flex-col overflow-hidden rounded-[9px] bg-(--uk-sheet) shadow-[inset_0_0_0_1px_var(--uk-line2)]">
    <CalendarGrid
      days={[day]}
      {events}
      {now}
      own={found.own}
      colorOf={(e) => (e.id === PICKED ? color : found.colorOf(e)) ?? 'var(--uk-acc)'}
      heads={false}
      picked={PICKED}
      canMove={(e) => e.id === PICKED}
      onmove={onpick && ((_, from, to) => pick(from, to))}
      oncreate={onpick &&
        ((from, to, swept) => {
          const span = chosenSpan(from, to, swept, { start, end })
          pick(span.start, span.end)
        })}
    />
  </div>
</section>
