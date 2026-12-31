<script lang="ts">
  /**
   * FreeBusy — who has time when (#137).
   *
   * One line per person with their busy times on the day of the event, and
   * the event as a band across all of them.  A click moves it there; below
   * are the times that suit everyone.
   *
   * People with an account on the same Nextcloud are asked there.  For all
   * others the backend can only look at the user's own calendars.
   */

  import * as api from './api'
  import { pointerOffsetIn } from './coords'
  import { formatError } from './errors'
  import { freeSlots } from './freeSlots'
  import Icon from './Icon.svelte'
  import { isSameDay } from './monthGrid'
  import { m } from '../paraglide/messages'
  import { getLocale } from '../paraglide/runtime'

  interface BusyPeriod {
    start: string
    end: string
    kind: 'busy' | 'tentative' | 'unavailable' | 'free'
    /** Only for the user's own events, never from the server. */
    summary?: string | null
  }
  interface Availability {
    email: string
    displayName: string | null
    source: 'nc-freebusy' | 'local-cache' | 'unknown'
    busyPeriods: BusyPeriod[]
  }
  interface Props {
    ncId: string
    people: { email: string; name: string }[]
    start: Date
    end: Date
    onpick: (start: Date, end: Date) => void
  }
  let { ncId, people, start, end, onpick }: Props = $props()

  let availability = $state<Availability[]>([])
  let loading = $state(false)
  let error = $state('')

  const dayStart = $derived(new Date(start.getFullYear(), start.getMonth(), start.getDate()))
  // Strings, so that moving the event within the day asks nobody again.
  const day = $derived(dayStart.toISOString())
  const emails = $derived(people.map((p) => p.email).join('\n'))

  let asked = 0
  $effect(() => {
    const mine = ++asked
    const attendeeEmails = emails.split('\n').filter(Boolean)
    const rangeStart = day
    const next = new Date(day)
    next.setDate(next.getDate() + 1)
    loading = true
    error = ''
    // Several people are often added one after the other.
    const timer = setTimeout(() => {
      api.calendar
        .getAttendeeAvailability({ ncId, attendeeEmails, rangeStart, rangeEnd: next.toISOString() })
        .then((result: Availability[]) => {
          if (mine === asked) availability = result
        })
        .catch((e) => {
          if (mine === asked) error = formatError(e)
        })
        .finally(() => {
          if (mine === asked) loading = false
        })
    }, 250)
    return () => clearTimeout(timer)
  })

  const hourOf = (d: Date) => (d.getTime() - dayStart.getTime()) / 3_600_000
  /** Working hours, wider if the event is outside of them. */
  const from = $derived(Math.max(0, Math.min(8, Math.floor(hourOf(start)))))
  const to = $derived(Math.min(24, Math.max(18, Math.ceil(hourOf(end)))))
  const percent = (hour: number) => ((Math.max(from, Math.min(to, hour)) - from) / (to - from)) * 100

  const rows = $derived(
    // One line per person: the organiser can be an attendee too.
    [...new Map(people.map((p) => [p.email.toLowerCase(), p])).values()].map((p) => {
      const found = availability.find((a) => a.email.toLowerCase() === p.email.toLowerCase())
      return { ...p, found, busy: (found?.busyPeriods ?? []).filter((b) => b.kind !== 'free') }
    }),
  )
  const length = $derived(end.getTime() - start.getTime())
  const suggestions = $derived.by(() => {
    if (loading || error) return []
    const at = (hour: number) => new Date(dayStart.getTime() + hour * 3_600_000)
    const earliest = new Date(Math.max(at(from).getTime(), Date.now()))
    const busy = rows.flatMap((r) => r.busy.map((b) => ({ start: new Date(b.start), end: new Date(b.end) })))
    return freeSlots(busy, { start: earliest, end: at(to) }, length)
  })
  /** People whose times are only known from the own calendars. */
  const guessed = $derived(rows.filter((r) => r.found && r.found.source !== 'nc-freebusy'))

  const time = (d: Date) => d.toLocaleTimeString(getLocale(), { hour: '2-digit', minute: '2-digit' })

  function moveTo(ms: number) {
    const step = 15 * 60_000
    const last = dayStart.getTime() + 24 * 3_600_000 - length
    const begin = Math.max(dayStart.getTime(), Math.min(last, Math.round(ms / step) * step))
    onpick(new Date(begin), new Date(begin + length))
  }
  function onGridClick(e: MouseEvent) {
    const grid = e.currentTarget as HTMLElement
    const hour = from + (pointerOffsetIn(e, grid).x / grid.offsetWidth) * (to - from)
    moveTo(dayStart.getTime() + hour * 3_600_000 - length / 2)
  }
  function onGridKey(e: KeyboardEvent) {
    const sign = e.key === 'ArrowLeft' ? -1 : e.key === 'ArrowRight' ? 1 : 0
    if (!sign) return
    e.preventDefault()
    moveTo(start.getTime() + sign * (e.shiftKey ? 60 : 15) * 60_000)
  }
  function changeDay(days: number) {
    const move = (d: Date) => {
      const moved = new Date(d)
      moved.setDate(d.getDate() + days)
      return moved
    }
    onpick(move(start), move(end))
  }
</script>

<section class="uk-col gap-3" aria-label={m.free_busy_title()}>
  <div class="uk-r gap-1!">
    <b class="uk-grow font-semibold">{m.free_busy_title()}</b>
    {#if loading}<span class="uk-m"><Icon name="loading" size={14} /></span>{/if}
    <span class="uk-sm uk-s2">{start.toLocaleDateString(getLocale(), { weekday: 'long', day: 'numeric', month: 'long' })}</span>
    <button type="button" class="uk-ib t" title={m.invite_previous_day()} aria-label={m.invite_previous_day()} onclick={() => changeDay(-1)}>
      <Icon name="nav-backward" size={14} />
    </button>
    <button type="button" class="uk-ib t" title={m.invite_next_day()} aria-label={m.invite_next_day()} onclick={() => changeDay(1)}>
      <Icon name="nav-forward" size={14} />
    </button>
  </div>

  {#if error}
    <p class="uk-sm text-err" role="alert">{error}</p>
  {:else}
    <div class="grid grid-cols-[104px_minmax(0,1fr)] gap-x-2.5">
      <span></span>
      <div class="uk-sm uk-s2 flex justify-between pb-1.5">
        {#each { length: Math.floor((to - from) / 2) + 1 } as _, i (i)}<span>{from + i * 2}</span>{/each}
      </div>
      <div class="uk-col">
        {#each rows as row (row.email)}
          <span class="uk-el uk-sm h-[38px] leading-[38px]!" title={row.email}>{row.name}</span>
        {/each}
      </div>
      <div
        class="relative cursor-pointer"
        role="slider"
        tabindex="0"
        aria-label={m.free_busy_slot()}
        aria-valuemin={from}
        aria-valuemax={to}
        aria-valuenow={hourOf(start)}
        aria-valuetext={`${time(start)}–${time(end)}`}
        onclick={onGridClick}
        onkeydown={onGridKey}
      >
        {#each rows as row (row.email)}
          <div class="relative h-[38px] shadow-[inset_0_1px_0_var(--uk-line2)]">
            {#each row.busy as b, i (i)}
              {const a = $derived(percent(hourOf(new Date(b.start))))}
              {const z = $derived(percent(hourOf(new Date(b.end))))}
              {#if z > a}
                <span
                  class={['absolute top-2 h-[22px] min-w-1 rounded-lg bg-(--uk-muted)', b.kind === 'tentative' ? 'opacity-35' : 'opacity-60']}
                  style="left: {a}%; width: {z - a}%"
                  title={`${b.summary ? `${b.summary}, ` : ''}${time(new Date(b.start))}–${time(new Date(b.end))}`}
                ></span>
              {/if}
            {/each}
          </div>
        {/each}
        <span
          class="pointer-events-none absolute inset-y-0 bg-(--uk-soft2) shadow-[inset_1px_0_0_var(--uk-acc),inset_-1px_0_0_var(--uk-acc)]"
          style="left: {percent(hourOf(start))}%; width: {percent(hourOf(end)) - percent(hourOf(start))}%"
        ></span>
      </div>
    </div>

    {#if !loading}
      <div class="uk-col gap-1.5">
        <span class="uk-sm uk-s2">{suggestions.length > 0 ? m.free_busy_everyone() : m.free_busy_nobody()}</span>
        <div class="uk-r flex-wrap">
          {#each suggestions as s (s.start.getTime())}
            {const chosen = $derived(s.start.getTime() === start.getTime() && isSameDay(s.start, start))}
            <button type="button" class={['uk-btn sml', chosen && 'sel']} aria-pressed={chosen} onclick={() => onpick(s.start, s.end)}>
              {time(s.start)}–{time(s.end)}
            </button>
          {/each}
        </div>
      </div>
      {#if guessed.length > 0}
        <p class="uk-sm uk-m text-pretty">{m.free_busy_guessed({ names: guessed.map((g) => g.name).join(', ') })}</p>
      {/if}
    {/if}
  {/if}
</section>
