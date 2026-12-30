<script lang="ts">
  /**
   * DateField — calendar-popover date picker (#126).
   *
   * A reusable date input that replaces the native
   * `<input type="date">`.  The native control varies wildly
   * across browsers and platforms (Chromium on Linux ships a
   * particularly minimal one), so we render a custom popover
   * matching the standard calendar-grid date-picker style.
   * Locale-formatted
   * display, prev/next month arrows, current-day highlight,
   * outside-click + Escape to close, arrow-key navigation
   * inside the grid.
   *
   * Value is `YYYY-MM-DD` so it round-trips through the
   * existing date helpers in EventEditor unchanged.
   */

  import Icon from './Icon.svelte'
  import { onMount } from 'svelte'
  import { m } from '../paraglide/messages'
  import { getLocale } from '../paraglide/runtime'

  let {
    value = $bindable(''),
    id,
    ariaLabel,
  }: {
    value?: string
    id?: string
    ariaLabel?: string
  } = $props()

  // Popover open / close.  Closing snaps the focused-month
  // view back to the selected date so reopening doesn't keep
  // the user on a month they were just browsing.
  let open = $state(false)
  let anchor: HTMLDivElement | undefined = $state()

  /** Parse `YYYY-MM-DD` to a `Date` (local-zone calendar
   *  date).  Returns today on bad / empty input. */
  function parseDate(s: string): Date {
    if (!s) return new Date()
    const [year, month, day] = s.split('-').map((p) => parseInt(p, 10))
    if (!year || !month || !day) return new Date()
    return new Date(year, month - 1, day)
  }
  /** Format `Date` → `YYYY-MM-DD` (local-zone). */
  function formatISO(d: Date): string {
    const pad = (n: number) => String(n).padStart(2, '0')
    return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`
  }
  /** Localised display: "Apr 28, 2026". */
  function formatDisplay(s: string): string {
    if (!s) return ''
    const d = parseDate(s)
    return d.toLocaleDateString(getLocale(), {
      year: 'numeric',
      month: 'short',
      day: 'numeric',
    })
  }
  function sameDay(a: Date, b: Date): boolean {
    return (
      a.getFullYear() === b.getFullYear() &&
      a.getMonth() === b.getMonth() &&
      a.getDate() === b.getDate()
    )
  }

  /** Currently-displayed month — driven by the prev/next
   *  arrows.  Initialised to the value's month so the popover
   *  opens centred on the current selection. */
  // svelte-ignore state_referenced_locally
  let view = $state(monthStart(parseDate(value)))
  function monthStart(d: Date): Date {
    return new Date(d.getFullYear(), d.getMonth(), 1)
  }
  // Keep the view in sync when the bound value changes
  // externally (e.g. reset by the parent on form open).
  $effect(() => {
    if (!open) view = monthStart(parseDate(value))
  })

  /** 6-week grid of `Date`s for the current view month.
   *  First row may include trailing days of the previous
   *  month; last row may spill into the next.  Always 42
   *  cells so the popover height never jumps as the user
   *  navigates between 28-, 30-, and 31-day months. */
  let grid = $derived.by(() => {
    const first = new Date(view.getFullYear(), view.getMonth(), 1)
    // RFC: week starts on Monday for our locale; getDay() 0=Sun → shift.
    const offset = (first.getDay() + 6) % 7
    const start = new Date(first)
    start.setDate(1 - offset)
    const cells: Date[] = []
    for (let i = 0; i < 42; i++) {
      const d = new Date(start)
      d.setDate(start.getDate() + i)
      cells.push(d)
    }
    return cells
  })

  let today = new Date()
  let selected = $derived(parseDate(value))

  function pick(d: Date) {
    value = formatISO(d)
    open = false
  }
  function goToday() {
    pick(new Date())
  }

  // Outside-click + Escape close.  Bound at mount so we don't
  // leak listeners on hot-reload.
  onMount(() => {
    function onKey(e: KeyboardEvent) {
      if (!open) return
      if (e.key === 'Escape') {
        open = false
        return
      }
      // Day-by-day arrow nav only makes sense in days mode — in
      // months / years grids the user picks with the mouse.
      if (mode !== 'days') return
      if (e.key === 'ArrowLeft') {
        e.preventDefault()
        const d = new Date(selected)
        d.setDate(d.getDate() - 1)
        value = formatISO(d)
      } else if (e.key === 'ArrowRight') {
        e.preventDefault()
        const d = new Date(selected)
        d.setDate(d.getDate() + 1)
        value = formatISO(d)
      } else if (e.key === 'ArrowUp') {
        e.preventDefault()
        const d = new Date(selected)
        d.setDate(d.getDate() - 7)
        value = formatISO(d)
      } else if (e.key === 'ArrowDown') {
        e.preventDefault()
        const d = new Date(selected)
        d.setDate(d.getDate() + 7)
        value = formatISO(d)
      } else if (e.key === 'Enter') {
        open = false
      }
    }
    function onClick(e: MouseEvent) {
      if (!open || !anchor) return
      if (!anchor.contains(e.target as Node)) open = false
    }
    document.addEventListener('keydown', onKey)
    document.addEventListener('mousedown', onClick)
    return () => {
      document.removeEventListener('keydown', onKey)
      document.removeEventListener('mousedown', onClick)
    }
  })

  // Picker mode — clicking the month or year label in the header
  // drills up into a coarser grid (12-month picker / 12-year
  // picker), matching the standard calendar-popover UX.  Resets
  // to 'days' whenever the popover closes so reopening always
  // shows the day grid.
  type Mode = 'days' | 'months' | 'years'
  let mode = $state<Mode>('days')
  $effect(() => {
    if (!open) mode = 'days'
  })

  // Locale-aware labels.  Split into month-only and year-only so
  // the header can render them as two independently-clickable
  // buttons (drill into months grid / years grid respectively).
  let monthLabelOnly = $derived(
    view.toLocaleDateString(getLocale(), { month: 'long' }),
  )
  let yearLabelOnly = $derived(view.getFullYear())

  // 12-cell month grid.  Labels are in the app's language via
  // toLocaleDateString — same approach we use for weekdays.
  let monthCells = $derived.by(() => {
    const out: { idx: number; label: string }[] = []
    for (let idx = 0; idx < 12; idx++) {
      const ref = new Date(view.getFullYear(), idx, 1)
      out.push({
        idx,
        label: ref.toLocaleDateString(getLocale(), { month: 'short' }),
      })
    }
    return out
  })

  // 12-year block — anchored on a multiple of 12 so the same
  // year always lives in the same cell when navigating between
  // adjacent decades.
  let yearBlockStart = $derived(Math.floor(view.getFullYear() / 12) * 12)
  let yearCells = $derived.by(() => {
    const out: number[] = []
    for (let i = 0; i < 12; i++) out.push(yearBlockStart + i)
    return out
  })

  function pickMonth(monthIdx: number) {
    view = new Date(view.getFullYear(), monthIdx, 1)
    mode = 'days'
  }
  function pickYear(year: number) {
    view = new Date(year, view.getMonth(), 1)
    mode = 'months'
  }
  /** Step the header back / forward.  In days mode that's one
   *  month, in months mode one year, in years mode one 12-year
   *  block — matching what the user is currently looking at. */
  function stepHeader(direction: -1 | 1) {
    if (mode === 'days') {
      view = new Date(view.getFullYear(), view.getMonth() + direction, 1)
    } else if (mode === 'months') {
      view = new Date(view.getFullYear() + direction, view.getMonth(), 1)
    } else {
      view = new Date(view.getFullYear() + direction * 12, view.getMonth(), 1)
    }
  }

  // Mon … Sun — generated from a fixed reference week so the
  // labels match the language of the app.
  let weekdayLabels = $derived.by(() => {
    // 2024-01-01 was a Monday.
    const ref = new Date(2024, 0, 1)
    const out: string[] = []
    for (let i = 0; i < 7; i++) {
      const d = new Date(ref)
      d.setDate(ref.getDate() + i)
      out.push(d.toLocaleDateString(getLocale(), { weekday: 'short' }))
    }
    return out
  })
</script>

{#snippet cell(label: string | number, state: { on: boolean; today: boolean; dim?: boolean }, onclick: () => void, tall = false)}
  <button
    type="button"
    class={[
      'grid place-items-center rounded-lg text-sm',
      tall ? 'h-10' : 'h-8',
      state.on
        ? 'bg-(--uk-acc) font-semibold text-(--uk-acc-ink)'
        : [
            'hover:bg-(--uk-hover)',
            state.today ? 'font-semibold text-accent-text shadow-[inset_0_0_0_1.5px_var(--uk-acc)]' : state.dim && 'uk-m',
          ],
    ]}
    aria-pressed={state.on}
    {onclick}
  >
    {label}
  </button>
{/snippet}

<div class="relative" bind:this={anchor}>
  <button
    type="button"
    {id}
    aria-label={ariaLabel}
    aria-haspopup="dialog"
    aria-expanded={open}
    class="uk-fld flex! items-center gap-2 text-start"
    onclick={() => (open = !open)}
  >
    <span class={['uk-grow uk-el', !value && 'uk-m']}>{value ? formatDisplay(value) : m.date_field_pick()}</span>
    <span class="uk-m"><Icon name="calendar" size={16} /></span>
  </button>

  {#if open}
    <div class="uk-menu z-50! mt-1 w-[280px] p-3!" role="dialog" data-picker aria-label={m.date_field_pick()}>
      <!-- A click on the month or the year goes up to choose another. -->
      <div class="mb-2 flex items-center justify-between">
        <button type="button" class="uk-ib t" aria-label={m.date_field_previous()} onclick={() => stepHeader(-1)}>
          <Icon name="arrow-left" size={16} />
        </button>
        <div class="flex items-center">
          {#if mode === 'days'}
            <button type="button" class="uk-btn q sml px-2!" onclick={() => (mode = 'months')} aria-label={m.date_field_pick_month()}>
              {monthLabelOnly}
            </button>
          {/if}
          {#if mode === 'years'}
            <span class="px-2 text-[13px] font-semibold">{yearBlockStart} – {yearBlockStart + 11}</span>
          {:else}
            <button type="button" class="uk-btn q sml px-2!" onclick={() => (mode = 'years')} aria-label={m.date_field_pick_year()}>
              {yearLabelOnly}
            </button>
          {/if}
        </div>
        <button type="button" class="uk-ib t" aria-label={m.date_field_next()} onclick={() => stepHeader(1)}>
          <Icon name="arrow-right" size={16} />
        </button>
      </div>

      {#if mode === 'days'}
        <div class="grid grid-cols-7 gap-0.5">
          {#each weekdayLabels as wd (wd)}
            <div class="uk-m py-1 text-center text-xs">{wd}</div>
          {/each}
          {#each grid as d (d.getTime())}
            {@render cell(
              d.getDate(),
              { on: sameDay(d, selected), today: sameDay(d, today), dim: d.getMonth() !== view.getMonth() },
              () => pick(d),
            )}
          {/each}
        </div>
      {:else if mode === 'months'}
        <div class="grid grid-cols-3 gap-1">
          {#each monthCells as month (month.idx)}
            {@render cell(
              month.label,
              {
                on: month.idx === selected.getMonth() && view.getFullYear() === selected.getFullYear(),
                today: month.idx === today.getMonth() && view.getFullYear() === today.getFullYear(),
              },
              () => pickMonth(month.idx),
              true,
            )}
          {/each}
        </div>
      {:else}
        <div class="grid grid-cols-3 gap-1">
          {#each yearCells as y (y)}
            {@render cell(y, { on: y === selected.getFullYear(), today: y === today.getFullYear() }, () => pickYear(y), true)}
          {/each}
        </div>
      {/if}

      <div class="mt-2 flex justify-end">
        <button type="button" class="uk-btn q sml" onclick={goToday}>{m.date_field_today()}</button>
      </div>
    </div>
  {/if}
</div>
