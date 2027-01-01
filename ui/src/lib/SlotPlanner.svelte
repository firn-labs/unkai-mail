<script lang="ts">
  /**
   * SlotPlanner — finds another time for an event (#137), inside the dialog
   * of `EventEditor`: a week with the busy times of all attendees.  The event
   * is dragged, or put somewhere with a click or a sweep, or takes one of the
   * suggestions.  Nothing changes before "Use this time".
   */

  import { busyBlocks, clashOf, verdictFor, type Person } from './availability'
  import { useAvailability } from './availability.svelte'
  import { verdictText } from './availabilityText'
  import Avatar from './Avatar.svelte'
  import { clock, type ShownEvent } from './calendarEvents'
  import CalendarGrid from './CalendarGrid.svelte'
  import { addDays, dayRange } from './calendarRange'
  import { freeSlots, type Span } from './freeSlots'
  import { chosenSpan, lengthOf } from './gridDrag'
  import Icon from './Icon.svelte'
  import { mondayOf } from './monthGrid'
  import StepButtons from './StepButtons.svelte'
  import { m } from '../paraglide/messages'
  import { getLocale } from '../paraglide/runtime'

  interface Props {
    ncId: string
    people: (Person & { photo: string | null })[]
    title: string
    start: Date
    end: Date
    color: string | null
    /** The time the edited event has on the server. */
    self?: Span
    onback: () => void
    onpick: (start: Date, end: Date) => void
  }
  let { ncId, people, title, start, end, color, self, onback, onpick }: Props = $props()

  const PICKED = 'picked'
  /** Suggestions are within working hours. */
  const FIRST_HOUR = 8
  const LAST_HOUR = 18

  // svelte-ignore state_referenced_locally
  let slot = $state.raw<Span>({ start, end })
  const slotWeek = $derived(mondayOf(slot.start).getTime())
  /** The user can look at other weeks; picking a time leads to its week. */
  let week = $derived(slotWeek)
  const inView = $derived(week === slotWeek)

  const days = $derived(Array.from({ length: 7 }, (_, i) => addDays(new Date(week), i)))
  const isWeekend = (day: Date) => day.getDay() === 0 || day.getDay() === 6

  const shown = useAvailability(
    () => ({ ncId, people, range: { start: new Date(week), end: addDays(new Date(week), 7) } }),
    () => self,
  )
  // While another week is shown, the picked time still needs its answers.
  const elsewhere = useAvailability(
    () => (inView ? null : { ncId, people, range: { start: dayRange(slot.start).start, end: dayRange(slot.end).end } }),
    () => self,
  )
  const atSlot = $derived(inView ? shown : elsewhere)
  const verdict = $derived(verdictText(verdictFor(atSlot.times, slot)))

  const events = $derived<ShownEvent[]>([
    ...busyBlocks(shown.times),
    { id: PICKED, summary: title, start: slot.start.toISOString(), end: slot.end.toISOString() },
  ])

  let now = $state(new Date())
  $effect(() => {
    const timer = window.setInterval(() => (now = new Date()), 30_000)
    return () => window.clearInterval(timer)
  })

  /** The first time of each day that nobody is known to be busy at.  The
   *  weekend only counts if the event is on one. */
  const suggestions = $derived.by(() => {
    if (shown.loading || shown.error) return []
    const busy = shown.times.flatMap((p) => p.busy)
    return days.filter((day) => !isWeekend(day) || isWeekend(slot.start)).flatMap((day) => {
      const at = (hour: number) => new Date(day.getFullYear(), day.getMonth(), day.getDate(), hour)
      const earliest = new Date(Math.max(at(FIRST_HOUR).getTime(), now.getTime()))
      return freeSlots(busy, { start: earliest, end: at(LAST_HOUR) }, lengthOf(slot), 1)
    })
  })

  const photos = $derived(new Map(people.map((p) => [p.email.toLowerCase(), p.photo])))
  const range = $derived(
    new Intl.DateTimeFormat(getLocale(), { day: 'numeric', month: 'long', year: 'numeric' }).formatRange(days[0], days[days.length - 1]),
  )
  const timeOf = (s: Span) => `${clock(s.start)}–${clock(s.end)}`
  const pick = (from: Date, to: Date) => (slot = { start: from, end: to })
</script>

<header class="uk-r h-14 flex-none gap-1! px-3 shadow-[inset_0_-1px_0_var(--uk-line)]">
  <button type="button" class="uk-ib" title={m.free_busy_back()} aria-label={m.free_busy_back()} onclick={onback}>
    <Icon name="nav-backward" size={18} />
  </button>
  <h2 class="uk-h2 uk-grow uk-el">{m.free_busy_title()}</h2>
  {#if shown.loading}<span class="uk-m"><Icon name="loading" size={16} /></span>{/if}
  <span class="uk-s2 uk-el" aria-live="polite">{range}</span>
  <StepButtons
    previous={m.calendar_view_previous_week()}
    next={m.calendar_view_next_week()}
    onstep={(by) => (week = addDays(new Date(week), 7 * by).getTime())}
    ontoday={() => (week = mondayOf(new Date()).getTime())}
  />
  <span class="uk-sep"></span>
  <button type="button" class="uk-ib" title={m.event_editor_close()} aria-label={m.event_editor_close()} onclick={onback}>
    <Icon name="close" size={18} />
  </button>
</header>

<div class="flex min-h-0 flex-1 max-md:flex-col">
  <aside class="flex w-[248px] flex-none flex-col gap-1 overflow-y-auto bg-(--uk-raised) px-3 pb-3 max-md:max-h-44 max-md:w-full">
    <div class="uk-nh">{m.invite_attendees_label()}</div>
    {#each atSlot.times.length ? atSlot.times : people as person (person.email)}
      {const times = $derived(atSlot.times.find((t) => t.email === person.email))}
      {const clash = $derived(times && clashOf(times, slot))}
      <div class="uk-r min-h-11 flex-none px-2.5" title={person.email}>
        <Avatar photo={photos.get(person.email.toLowerCase()) ?? null} displayName={person.name} size={28} />
        <span class="uk-grow min-w-0">
          <span class="uk-el block">{person.name}</span>
          {#if clash}
            <span class="uk-sm uk-el block text-warn">{m.free_busy_person_busy({ start: clock(clash.start), end: clock(clash.end) })}</span>
          {:else if times?.complete}
            <span class="uk-sm uk-el block text-ok">{m.free_busy_person_free()}</span>
          {:else}
            <span class="uk-sm uk-m uk-el block">{atSlot.loading ? m.free_busy_checking() : m.free_busy_person_unknown()}</span>
          {/if}
        </span>
      </div>
    {/each}
    {#if !shown.loading && !shown.error}
      <div class="uk-nh">{m.free_busy_suggestions()}</div>
      {#each suggestions as s (s.start.getTime())}
        {const chosen = $derived(timeOf(s) === timeOf(slot) && s.start.getTime() === slot.start.getTime())}
        <button type="button" class={['uk-nr flex-none', chosen && 'on']} aria-pressed={chosen} onclick={() => pick(s.start, s.end)}>
          <span class="uk-grow uk-el">{s.start.toLocaleDateString(getLocale(), { weekday: 'short' })}</span>
          <span class="uk-sm flex-none tabular-nums">{timeOf(s)}</span>
        </button>
      {:else}
        <p class="uk-sm uk-s2 px-2.5 text-pretty">{m.free_busy_nobody()}</p>
      {/each}
    {/if}
  </aside>

  <div class="flex min-h-0 min-w-0 flex-1 flex-col">
    {#if shown.error}
      <div class="uk-note err m-3 flex-none" role="alert"><span class="uk-tx wrap-anywhere">{shown.error}</span></div>
    {/if}
    <CalendarGrid
      {days}
      {events}
      {now}
      own={new Set()}
      colorOf={(e) => (e.id === PICKED ? (color ?? 'var(--uk-acc)') : 'var(--uk-muted)')}
      picked={PICKED}
      canMove={(e) => e.id === PICKED}
      onmove={(_, from, to) => pick(from, to)}
      oncreate={(from, to, swept) => (slot = chosenSpan(from, to, swept, slot))}
    />
  </div>
</div>

<footer class="uk-r min-h-[60px] flex-none flex-wrap px-6 py-2.5 shadow-[inset_0_1px_0_var(--uk-line)]">
  <span class="uk-grow min-w-0" role="status">
    <b class="block font-semibold">
      {slot.start.toLocaleDateString(getLocale(), { weekday: 'long', day: 'numeric', month: 'long' })}, {timeOf(slot)}
    </b>
    {#if !atSlot.error}
      <span class="uk-sm uk-s2 block">{atSlot.loading ? m.free_busy_checking() : [verdict.main, verdict.more].filter(Boolean).join('. ')}</span>
    {/if}
  </span>
  <button type="button" class="uk-btn q" onclick={onback}>{m.free_busy_back()}</button>
  <button type="button" class="uk-btn pri" onclick={() => onpick(slot.start, slot.end)}>{m.free_busy_apply()}</button>
</footer>
