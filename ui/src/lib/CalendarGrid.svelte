<script lang="ts" generics="E extends ShownEvent">
  /**
   * CalendarGrid — days next to each other with their hours, as `CalendarView`
   * shows a week and `DayPanel` a day.  In the event editor it also places
   * the event (`EventDay`, `SlotPlanner`).
   *
   * All-day events are in a strip that stays at the top, the others at their
   * time, next to each other where they overlap.  The grid only shows what it
   * gets: loading, and what a click does, is up to the parent.
   */

  import { getLocale } from '../paraglide/runtime'
  import { m } from '../paraglide/messages'
  import * as api from './api'
  import { answeredWith, clock, type ShownEvent } from './calendarEvents'
  import { untrack } from 'svelte'
  import { pointerOffsetIn, type ClientPoint } from './coords'
  import type { Span } from './freeSlots'
  import { lengthOf, shifted, spanAt } from './gridDrag'
  import { meetingUrl } from './meetingUrl'
  import { isSameDay } from './monthGrid'
  import { isAllDay, layoutWeek } from './weekLayout'

  interface Props {
    /** One column each. */
    days: Date[]
    events: E[]
    /** For the line at the current time and for what is past. */
    now: Date
    /** The user's own addresses in lower case, to know what they answered. */
    own: ReadonlySet<string>
    colorOf: (event: E) => string
    /** Weekday and date above the columns. */
    heads?: boolean
    /** `el` is the block of the event, to put something next to it. */
    onopen?: (event: E, el: HTMLElement) => void
    /** The user swept over a time or clicked an empty one, which gives an
     *  hour.  Without it the grid only shows events. */
    oncreate?: (start: Date, end: Date, swept: boolean) => void
    /** The user dragged an event that `canMove` allows to another time or
     *  day, or moved it with the arrow keys. */
    onmove?: (event: E, start: Date, end: Date) => void
    canMove?: (event: E) => boolean
    /** ID of the event this is about: it has a frame and is kept in view. */
    picked?: string
  }
  let {
    days,
    events,
    now,
    own,
    colorOf,
    heads = true,
    onopen,
    oncreate,
    onmove,
    canMove = () => true,
    picked,
  }: Props = $props()

  // Pixel-per-minute math derives from this single number, so tweaking
  // density is a one-line change.
  const HOUR_HEIGHT_PX = 60
  const PX_PER_MINUTE = HOUR_HEIGHT_PX / 60
  // If more all-day events fall on the same day, the surplus collapses
  // into "+N more" rather than pushing the time grid off-screen.
  const ALL_DAY_ROW_HEIGHT_PX = 26
  const ALL_DAY_VISIBLE_ROWS = 3

  /** An event on its way to another time is shown there already. */
  const shown = $derived.by(() => {
    if (!move?.at) return events
    const { event, at } = move
    return events.map((e) => (e.id === event.id ? { ...e, start: at.start.toISOString(), end: at.end.toISOString() } : e))
  })

  const columns = $derived(`grid-template-columns: 64px repeat(${days.length}, minmax(0, 1fr))`)
  const buckets = $derived(layoutWeek(days, shown, PX_PER_MINUTE))
  type Bucket = (typeof buckets)[number]
  const hasAllDay = $derived(buckets.some((b) => b.allDay.length > 0))
  const nowMinutes = $derived(now.getHours() * 60 + now.getMinutes())

  /** From five minutes before the start until five after.  Follows `now`. */
  const JOIN_WINDOW_MS = 5 * 60 * 1000
  function inJoinWindow(ev: E): boolean {
    return Math.abs(now.getTime() - new Date(ev.start).getTime()) <= JOIN_WINDOW_MS
  }

  /** The line below the time.  A link is only called "Online": a column has
   *  no room for it. */
  function placeOf(ev: E): string | null {
    const place = (ev.location ?? '').trim()
    if (place && !/^https?:\/\//i.test(place)) return place
    return place || meetingUrl(ev) ? m.calendar_view_online() : null
  }

  const timeOf = (ev: E) => `${clock(new Date(ev.start))}–${clock(new Date(ev.end))}`

  let scroller: HTMLElement
  const pickedStart = $derived(events.find((e) => e.id === picked)?.start)

  /** Open with the picked event, or else the time it is now, in view, a third
   *  from the top.  Reads the clock itself: reading `now` would scroll back
   *  every minute. */
  function startAtNow(grid: HTMLElement) {
    const scroll = () => {
      if (!grid.clientHeight) return false
      const at = new Date(untrack(() => pickedStart) ?? Date.now())
      grid.scrollTop = (at.getHours() * 60 + at.getMinutes()) * PX_PER_MINUTE - grid.clientHeight / 3
      return true
    }
    if (scroll()) return
    // In a closed drawer it has no height yet, and can't scroll.
    const opened = new ResizeObserver(() => scroll() && opened.disconnect())
    opened.observe(grid)
    return () => opened.disconnect()
  }

  // Follow the picked event when its time changes somewhere else.
  $effect(() => {
    if (!pickedStart || !scroller.clientHeight) return
    const at = new Date(pickedStart)
    if (!days.some((d) => isSameDay(d, at))) return
    const top = (at.getHours() * 60 + at.getMinutes()) * PX_PER_MINUTE
    const seen = top >= scroller.scrollTop && top < scroller.scrollTop + scroller.clientHeight - HOUR_HEIGHT_PX
    if (!seen) scroller.scrollTop = top - scroller.clientHeight / 3
  })

  // ── Move an event ───────────────────────────────────────────
  // Followed on the window, so that the pointer may leave the grid.
  interface Move {
    event: E
    el: HTMLElement
    /** Where the press was: minutes into the event, and on the screen. */
    grabbed: number
    from: ClientPoint
    /** Where the pointer is now. */
    pointer: ClientPoint
    /** Where the event would land.  Null until the pointer really moved. */
    at: Span | null
  }
  let move = $state.raw<Move | null>(null)
  const columnEls: HTMLElement[] = $state([])

  const spanOf = (ev: E): Span => ({ start: new Date(ev.start), end: new Date(ev.end) })
  const movable = (ev: E) => !!onmove && canMove(ev) && !isAllDay(new Date(ev.start), new Date(ev.end))

  function startMove(ev: MouseEvent, event: E, el: HTMLElement, date: Date) {
    const midnight = new Date(date.getFullYear(), date.getMonth(), date.getDate())
    const startMinute = (new Date(event.start).getTime() - midnight.getTime()) / 60_000
    const column = ev.currentTarget as HTMLElement
    const point = { clientX: ev.clientX, clientY: ev.clientY }
    move = {
      event,
      el,
      grabbed: pointerOffsetIn(ev, column).y / PX_PER_MINUTE - startMinute,
      from: point,
      pointer: point,
      at: null,
    }
  }

  function moveTo(pointer: ClientPoint) {
    if (!move) return
    const { from, grabbed, event } = move
    const far = Math.max(Math.abs(pointer.clientX - from.clientX), Math.abs(pointer.clientY - from.clientY))
    if (!move.at && far <= CLICK_PIXEL_SLOP) return
    // The day under the pointer, or the nearest one.
    const column = days.findIndex((_, i) => pointer.clientX < columnEls[i].getBoundingClientRect().right)
    const i = column === -1 ? days.length - 1 : column
    const minute = pointerOffsetIn(pointer, columnEls[i]).y / PX_PER_MINUTE - grabbed
    move = { ...move, pointer, at: spanAt(days[i], minute, lengthOf(spanOf(event))) }
  }

  function endMove() {
    if (!move) return
    const { event, el, at } = move
    move = null
    if (!at) onopen?.(event, el)
    else if (at.start.getTime() !== new Date(event.start).getTime()) onmove?.(event, at.start, at.end)
  }

  /** So close to the edge, a dragged event scrolls the grid. */
  const EDGE_PX = 28
  const dragging = $derived(!!move?.at)
  $effect(() => {
    if (!dragging) return
    const timer = window.setInterval(() => {
      if (!move) return
      const { top, bottom } = scroller.getBoundingClientRect()
      const y = move.pointer.clientY
      const step = y < top + EDGE_PX ? -6 : y > bottom - EDGE_PX ? 6 : 0
      if (!step) return
      const before = scroller.scrollTop
      scroller.scrollTop += step
      if (scroller.scrollTop !== before) moveTo(move.pointer)
    }, 16)
    return () => window.clearInterval(timer)
  })

  /** On another day the event gets a new block, which takes the focus. */
  let refocus: string | null = null
  function takeFocus(id: string) {
    return (el: HTMLElement) => {
      if (refocus !== id) return
      refocus = null
      el.focus({ preventScroll: true })
    }
  }

  function moveWithKey(ev: KeyboardEvent, event: E): boolean {
    const sign = ev.key === 'ArrowUp' || ev.key === 'ArrowLeft' ? -1 : 1
    const upOrDown = ev.key === 'ArrowUp' || ev.key === 'ArrowDown'
    if (!movable(event) || !(upOrDown || ev.key === 'ArrowLeft' || ev.key === 'ArrowRight')) return false
    const at = shifted(spanOf(event), upOrDown ? 0 : sign, upOrDown ? sign * (ev.shiftKey ? 60 : 15) : 0)
    if (!upOrDown) refocus = event.id
    onmove?.(event, at.start, at.end)
    return true
  }

  // ── Click, or sweep to create ───────────────────────────────
  // A press inside a day column.  While it moves, an overlay follows the
  // pointer.  Confined to a single day.
  interface DragState {
    dayKey: string
    startMinute: number
    currentMinute: number
    /** The block the press started on, if any.  Without a movement it is
     *  opened; a real sweep from there creates an event. */
    startEl: HTMLElement | null
    /** Where the press was on the screen.  The snapped minutes alone would
     *  take a tiny movement across a 15-minute step for a sweep (#236). */
    startClientY: number
    /** The pointer went further than `CLICK_PIXEL_SLOP`.  Before that no
     *  overlay is shown, or it would flash on every click (#236). */
    hasMoved: boolean
  }
  let drag = $state.raw<DragState | null>(null)
  /** What most platforms allow a click to move. */
  const CLICK_PIXEL_SLOP = 4

  /** Snapped to 15 minutes, so that new events line up with the grid. */
  function pxToMinuteSnapped(yPx: number): number {
    const raw = Math.max(0, Math.min(24 * 60, yPx / PX_PER_MINUTE))
    return Math.round(raw / 15) * 15
  }

  function onDayMouseDown(ev: MouseEvent & { currentTarget: HTMLElement }, bucket: Bucket) {
    if (ev.button !== 0) return
    // `pointerOffsetIn` gives the column's own layout pixels, so sweeps stay
    // under the cursor at every interface size (#480).
    const startEl = (ev.target as HTMLElement).closest<HTMLElement>('[data-event-id]')
    const event = startEl && events.find((e) => e.id === startEl.dataset.eventId)
    if (event && movable(event)) {
      startMove(ev, event, startEl, bucket.date)
      return
    }
    const minute = pxToMinuteSnapped(pointerOffsetIn(ev, ev.currentTarget).y)
    drag = {
      dayKey: bucket.dayKey,
      startMinute: minute,
      currentMinute: minute,
      startEl,
      startClientY: ev.clientY,
      hasMoved: false,
    }
  }

  function onDayMouseMove(ev: MouseEvent & { currentTarget: HTMLElement }, bucket: Bucket) {
    if (!drag || drag.dayKey !== bucket.dayKey) return
    drag = {
      ...drag,
      currentMinute: pxToMinuteSnapped(pointerOffsetIn(ev, ev.currentTarget).y),
      hasMoved: drag.hasMoved || Math.abs(ev.clientY - drag.startClientY) > CLICK_PIXEL_SLOP,
    }
  }

  function onDayMouseUp(ev: MouseEvent, bucket: Bucket) {
    if (!drag || drag.dayKey !== bucket.dayKey) return
    const { startMinute, currentMinute, startEl, startClientY } = drag
    drag = null
    const from = Math.min(startMinute, currentMinute)
    const to = Math.max(startMinute, currentMinute)
    const swept = to - from >= 15 && Math.abs(ev.clientY - startClientY) > CLICK_PIXEL_SLOP
    if (!swept && startEl) {
      const event = events.find((e) => e.id === startEl.dataset.eventId)
      if (event) onopen?.(event, startEl)
      return
    }
    // A click on empty space makes an event of an hour.
    const at = (minute: number) => {
      const date = new Date(bucket.date)
      date.setHours(0, minute, 0, 0)
      return date
    }
    oncreate?.(at(from), at(swept ? to : from + 60), swept)
  }

  /** Leaving the column ends the sweep.  Otherwise letting go over the
   *  sidebar would create an event in the last column. */
  function onDayMouseLeave() {
    drag = null
  }

  function overlayOf(bucket: Bucket): { topPx: number; heightPx: number } | null {
    if (!oncreate || !drag || drag.dayKey !== bucket.dayKey || !drag.hasMoved) return null
    const from = Math.min(drag.startMinute, drag.currentMinute)
    const to = Math.max(drag.startMinute, drag.currentMinute)
    return { topPx: from * PX_PER_MINUTE, heightPx: Math.max(2, (to - from) * PX_PER_MINUTE) }
  }
</script>

<svelte:window onmousemove={(ev) => move && (ev.buttons & 1 ? moveTo(ev) : endMove())} onmouseup={endMove} />

<!-- Days and hours scroll together, with the days pinned, so that both
     have the same columns whatever the scrollbar does. -->
<div bind:this={scroller} class="uk-scr" style="scrollbar-gutter: stable" {@attach startAtNow}>
  {#if heads || hasAllDay}
    <div class="uk-cal sticky top-0 z-30 bg-(--uk-sheet) shadow-[0_-1px_0_var(--uk-line),0_1px_0_var(--uk-line2)]" style={columns}>
      {#if heads}
        <span></span>
        {#each buckets as b (b.dayKey)}
          <div class={['uk-cd', isSameDay(b.date, now) && 'td']}>
            <span>{b.date.toLocaleDateString(getLocale(), { weekday: 'short' })}</span>
            <b>{b.date.getDate()}</b>
          </div>
        {/each}
      {/if}
      {#if hasAllDay}
        <span class="uk-m self-center pr-2 text-end text-[11px] leading-[14px] tracking-tight">{m.calendar_view_all_day()}</span>
        {#each buckets as b (b.dayKey)}
          {const more = $derived(b.allDay.length - ALL_DAY_VISIBLE_ROWS)}
          <div class={['flex min-w-0 flex-col gap-0.5 px-1 pb-1 shadow-[inset_1px_0_0_var(--uk-line)]', !heads && 'pt-1']}>
            {#each b.allDay.slice(0, ALL_DAY_VISIBLE_ROWS) as ev (ev.id)}
              <button
                type="button"
                class={['uk-ce block! truncate py-0! disabled:opacity-100', answeredWith(ev, own, 'TENTATIVE') && 'ten', answeredWith(ev, own, 'DECLINED') && 'no']}
                style="--k: {colorOf(ev)}; height: {ALL_DAY_ROW_HEIGHT_PX}px; line-height: {ALL_DAY_ROW_HEIGHT_PX}px"
                title={`${ev.summary || m.event_untitled()}, ${m.calendar_view_all_day()}${ev.location ? `, ${ev.location}` : ''}`}
                disabled={!onopen}
                onclick={(e) => onopen?.(ev, e.currentTarget)}
              >
                {ev.summary || m.event_untitled()}
              </button>
            {/each}
            {#if more > 0}
              <span class="uk-m px-2 text-xs">{m.calendar_view_more({ count: more })}</span>
            {/if}
          </div>
        {/each}
      {/if}
    </div>
  {/if}

  <div class="uk-cal" style="{columns}; height: {HOUR_HEIGHT_PX * 24}px">
    <div class="relative">
      {#each { length: 23 } as _, h (h)}
        <span class="uk-m absolute right-2 text-xs leading-4" style="top: {(h + 1) * HOUR_HEIGHT_PX - 8}px">{h + 1}</span>
      {/each}
    </div>

    {#each buckets as b, i (b.dayKey)}
      {const overlay = $derived(overlayOf(b))}
      <div
        bind:this={columnEls[i]}
        class={['uk-cc select-none', (b.date.getDay() === 0 || b.date.getDay() === 6) && 'we']}
        style="background-size: 100% {HOUR_HEIGHT_PX}px"
        role="presentation"
        onmousedown={(ev) => onDayMouseDown(ev, b)}
        onmousemove={(ev) => onDayMouseMove(ev, b)}
        onmouseup={(ev) => onDayMouseUp(ev, b)}
        onmouseleave={onDayMouseLeave}
      >
        {#if isSameDay(b.date, now)}
          <div class="pointer-events-none absolute inset-x-0 z-20 h-0.5 bg-(--uk-new)" style="top: {nowMinutes * PX_PER_MINUTE - 1}px">
            <span class="absolute -left-[5px] -top-1 size-2.5 rounded-full bg-(--uk-new)"></span>
          </div>
        {/if}
        {#if overlay}
          <div
            class="pointer-events-none absolute inset-x-1 z-10 rounded-lg bg-(--uk-soft2) shadow-[inset_0_0_0_1.5px_var(--uk-acc)]"
            style="top: {overlay.topPx}px; height: {overlay.heightPx}px"
          ></div>
        {/if}

        <!-- What doesn't fit is left out, and the tooltip has all of it:
             first the place goes, then the time (#236). -->
        {#each b.timed as p (p.event.id)}
          {const title = $derived(p.event.summary || m.event_untitled())}
          {const place = $derived(placeOf(p.event))}
          {const joinUrl = $derived(meetingUrl(p.event))}
          {const height = $derived(p.heightPx - 2)}
          {const canDrag = $derived(movable(p.event))}
          {const active = $derived(canDrag || !!onopen)}
          {const lines = $derived(Math.max(1, Math.floor((height - 8) / 17)))}
          <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
          <div
            data-event-id={p.event.id}
            class={[
              'uk-ce absolute',
              canDrag ? (dragging ? 'cursor-grabbing' : 'cursor-grab') : onopen && 'cursor-pointer',
              p.event.id === picked && 'z-10 shadow-[inset_0_0_0_1.5px_var(--uk-acc)]!',
              height < 25 && 'justify-center py-0!',
              new Date(p.event.end) < now && 'past',
              answeredWith(p.event, own, 'TENTATIVE') && 'ten',
              answeredWith(p.event, own, 'DECLINED') && 'no',
            ]}
            style="--k: {colorOf(p.event)}; top: {p.topPx + 1}px; height: {height}px; left: calc({(p.lane / p.laneCount) * 100}% + 4px); width: calc({(1 / p.laneCount) * 100}% - {p.laneCount > 1 ? 6 : 8}px)"
            title={`${title}, ${timeOf(p.event)}${p.event.location ? `, ${p.event.location}` : ''}`}
            role={active ? 'button' : undefined}
            tabindex={active ? 0 : undefined}
            onkeydown={(ev) => {
              // Not for the button inside
              if (ev.target !== ev.currentTarget) return
              if (moveWithKey(ev, p.event)) ev.preventDefault()
              else if (onopen && (ev.key === 'Enter' || ev.key === ' ')) {
                ev.preventDefault()
                onopen(p.event, ev.currentTarget)
              }
            }}
            {@attach takeFocus(p.event.id)}
          >
            <b class={lines > 3 ? 'line-clamp-2 whitespace-normal!' : ''}>{title}</b>
            {#if lines >= 2}<span class="uk-el flex-none">{timeOf(p.event)}</span>{/if}
            {#if place && lines >= 3}<span class="uk-el flex-none">{place}</span>{/if}
            {#if joinUrl && inJoinWindow(p.event)}
              <button
                type="button"
                class="uk-btn pri sml absolute! bottom-1 right-1 h-6! gap-1! px-2! text-xs!"
                title={m.event_join_title({ url: joinUrl })}
                onmousedown={(ev) => ev.stopPropagation()}
                onmouseup={(ev) => ev.stopPropagation()}
                onclick={(ev) => {
                  ev.stopPropagation()
                  void api.system.openUrl({ url: joinUrl }).catch((err) => console.warn('open_url failed', err))
                }}
              >
                {m.event_join()}
              </button>
            {/if}
          </div>
        {/each}
      </div>
    {/each}
  </div>
</div>
