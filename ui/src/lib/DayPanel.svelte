<script lang="ts">
  /**
   * DayPanel — the bar at the right of the mail: one day as the calendar
   * shows it, with buttons for the day before and after.
   *
   * It stands in for the line of the day (`DayHorizon`) if the user chose so
   * in the settings.  Like it, it only reads what is cached.  In a narrow
   * window it is a drawer (`uk-day` in `components.css`).
   */

  import { untrack } from 'svelte'
  import CalendarGrid from './CalendarGrid.svelte'
  import { cardOf, type EventCardData, type ShownEvent } from './calendarEvents'
  import { addDays, dayRange } from './calendarRange'
  import { anchorRect, keepOnScreen } from './coords'
  import { keepFresh, NO_EVENTS, readEvents, type DayEvents } from './dayEvents'
  import EventCard from './EventCard.svelte'
  import Icon from './Icon.svelte'
  import { isSameDay } from './monthGrid'
  import { m } from '../paraglide/messages'
  import { getLocale } from '../paraglide/runtime'

  interface Props {
    /** Goes up when calendars may have changed. */
    refreshToken?: number
    onopencalendar: (day: Date) => void
  }
  let { refreshToken = 0, onopencalendar }: Props = $props()

  let now = $state(new Date())
  $effect(() => {
    const timer = window.setInterval(() => (now = new Date()), 30_000)
    return () => window.clearInterval(timer)
  })

  /** The day the user went to; null follows today, also over midnight. */
  let picked = $state.raw<Date | null>(null)
  // As a number, so that it only changes with the day and not with `now`.
  const shownAt = $derived(dayRange(picked ?? now).start.getTime())
  const day = $derived(new Date(shownAt))

  function show(date: Date | null) {
    card = null
    picked = date && !isSameDay(date, new Date()) ? date : null
  }

  let shown = $state.raw<DayEvents>(NO_EVENTS)
  let failed = $state(false)

  /** Requests are numbered: going through the days quickly, a slow answer
   *  must not replace a newer one. */
  let latest = 0
  async function load() {
    const call = ++latest
    try {
      const found = await readEvents(dayRange(day))
      if (call !== latest) return
      shown = found
      failed = false
    } catch (e) {
      console.warn('loading the day failed', e)
      if (call === latest) failed = true
    }
  }

  $effect(() => {
    void refreshToken
    void shownAt
    untrack(() => void load())
    return keepFresh(() => void load(), ['calendars-updated'])
  })

  // ── The event the user clicked ──────────────────────────────
  let card = $state.raw<{ event: EventCardData; x: number; y: number } | null>(null)
  let panel: HTMLElement
  /** Left of the bar, so that the day stays readable. */
  function openCard(event: ShownEvent, el: HTMLElement) {
    card = { event: cardOf(event), x: Math.max(8, anchorRect(panel).left - 348), y: anchorRect(el).top }
  }

  const long = $derived(
    day.toLocaleDateString(getLocale(), { weekday: 'long', day: 'numeric', month: 'long', year: 'numeric' }),
  )
</script>

<aside bind:this={panel} class="uk-day" aria-label={m.day_panel_label()} data-tour="horizon">
  <div class="uk-r h-14 flex-none gap-0.5! pl-5 pr-3.5">
    <h2 class="uk-h2 uk-el uk-grow" title={long} aria-label={long} aria-live="polite">
      {day.toLocaleDateString(getLocale(), { weekday: 'short', day: 'numeric', month: 'short' })}
    </h2>
    <button class="uk-ib" title={m.day_panel_previous()} aria-label={m.day_panel_previous()} onclick={() => show(addDays(day, -1))}>
      <Icon name="nav-backward" size={16} />
    </button>
    <button class="uk-btn sml" title={m.calendar_view_today()} onclick={() => show(null)}>{m.date_field_today()}</button>
    <button class="uk-ib" title={m.day_panel_next()} aria-label={m.day_panel_next()} onclick={() => show(addDays(day, 1))}>
      <Icon name="nav-forward" size={16} />
    </button>
  </div>
  {#if failed}
    <div class="uk-note err mx-3.5 mb-3 flex-none" role="alert"><span class="uk-tx">{m.calendar_view_load_failed()}</span></div>
  {/if}
  <CalendarGrid
    days={[day]}
    events={shown.events}
    {now}
    own={shown.own}
    colorOf={(event) => shown.colorOf(event) ?? 'var(--uk-acc)'}
    heads={false}
    onopen={openCard}
  />
  {#if card}
    {#key card}
      <EventCard
        event={card.event}
        class="fixed!"
        style="left: {card.x}px; top: {card.y}px"
        place={keepOnScreen}
        onclose={() => (card = null)}
        onopencalendar={() => onopencalendar(day)}
      />
    {/key}
  {/if}
</aside>
