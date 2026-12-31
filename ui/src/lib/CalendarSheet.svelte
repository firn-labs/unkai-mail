<script lang="ts">
  /**
   * CalendarSheet — a month to pick a day from.  A click on the name of the
   * month or on the year shows all months, or twelve years.
   *
   * Keyboard: arrows by day and week, Home and End in the week, Page Up and
   * Page Down by month, with Shift by year.
   */

  import { tick } from 'svelte'
  import Icon from './Icon.svelte'
  import { addMonths, localDate, moveOnSheet, parseDay, type SheetMode } from './dateInput'
  import { isSameDay, monthGrid } from './monthGrid'
  import { m } from '../paraglide/messages'
  import { getLocale } from '../paraglide/runtime'

  interface Props {
    /** `YYYY-MM-DD`, empty if there is none. */
    value: string
    onpick: (day: string) => void
  }
  let { value, onpick }: Props = $props()

  const today = new Date()
  const picked = $derived(parseDay(value))
  let mode = $state<SheetMode>('days')
  /** The day the keyboard is on.  Its month is shown; another value brings
   *  its own month back. */
  let cursor = $derived(picked ?? today)
  let sheet: HTMLDivElement | undefined = $state()

  const weeks = $derived(monthGrid(cursor))
  // Always in the same place of the same block.
  const firstYear = $derived(Math.floor(cursor.getFullYear() / 12) * 12)
  const months = $derived(Array.from({ length: 12 }, (_, i) => new Date(cursor.getFullYear(), i, 1)))

  async function focusCursor() {
    await tick()
    sheet?.querySelector<HTMLElement>('[data-start]')?.focus()
  }

  function show(next: SheetMode, at = cursor) {
    mode = next
    cursor = at
    void focusCursor()
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.ctrlKey || e.altKey || e.metaKey) return
    const next = moveOnSheet(cursor, e.key, mode, e.shiftKey)
    if (!next) return
    e.preventDefault()
    cursor = next
    void focusCursor()
  }

  /** One sheet back or on. */
  function leaf(direction: -1 | 1) {
    cursor = addMonths(cursor, direction * { days: 1, months: 12, years: 144 }[mode])
  }
</script>

{#snippet cell(text: string | number, at: { cursor: boolean; on: boolean; now: boolean; outside?: boolean }, onclick: () => void, label?: string)}
  <button
    type="button"
    class={[at.on ? 'on' : at.now ? 'td' : at.outside && 'o']}
    tabindex={at.cursor ? 0 : -1}
    data-start={at.cursor || undefined}
    aria-label={label}
    aria-pressed={at.on}
    aria-current={at.now ? 'date' : undefined}
    {onclick}
  >
    {text}
  </button>
{/snippet}

<div class="w-[260px]">
  <div class="uk-r h-[38px] gap-0! pb-1.5">
    {#if mode === 'days'}
      <button type="button" class="uk-btn q sml px-2! font-semibold!" title={m.date_field_pick_month()} onclick={() => show('months')}>
        {cursor.toLocaleDateString(getLocale(), { month: 'long' })}
      </button>
    {/if}
    {#if mode === 'years'}
      <b class="px-2 text-[13px] font-semibold">{firstYear} – {firstYear + 11}</b>
    {:else}
      <button type="button" class="uk-btn q sml px-2! font-semibold!" title={m.date_field_pick_year()} onclick={() => show('years')}>
        {cursor.getFullYear()}
      </button>
    {/if}
    <span class="uk-grow"></span>
    <button type="button" class="uk-ib t" title={m.date_field_previous()} aria-label={m.date_field_previous()} onclick={() => leaf(-1)}>
      <Icon name="nav-backward" size={14} />
    </button>
    <button type="button" class="uk-ib t" title={m.date_field_next()} aria-label={m.date_field_next()} onclick={() => leaf(1)}>
      <Icon name="nav-forward" size={14} />
    </button>
  </div>

  <!-- As high as six weeks, so that nothing jumps while leafing. -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div bind:this={sheet} class={['uk-mm l h-[230px] content-start', mode !== 'days' && 'grid-cols-3']} {onkeydown}>
    {#if mode === 'days'}
      {#each weeks[0] as day (day.getDay())}
        <span class="uk-m">{day.toLocaleDateString(getLocale(), { weekday: 'short' }).slice(0, 2)}</span>
      {/each}
      {#each weeks.flat() as day (day.getTime())}
        {@render cell(
          day.getDate(),
          {
            cursor: isSameDay(day, cursor),
            on: picked !== null && isSameDay(day, picked),
            now: isSameDay(day, today),
            outside: day.getMonth() !== cursor.getMonth(),
          },
          () => onpick(localDate(day)),
          day.toLocaleDateString(getLocale(), { dateStyle: 'full' }),
        )}
      {/each}
    {:else if mode === 'months'}
      {#each months as month, i (i)}
        {const inYear = $derived((d: Date | null) => d?.getFullYear() === cursor.getFullYear() && d.getMonth() === i)}
        {@render cell(
          month.toLocaleDateString(getLocale(), { month: 'short' }),
          { cursor: inYear(cursor), on: inYear(picked), now: inYear(today) },
          () => show('days', addMonths(cursor, i - cursor.getMonth())),
          month.toLocaleDateString(getLocale(), { month: 'long', year: 'numeric' }),
        )}
      {/each}
    {:else}
      {#each { length: 12 }, i}
        {const year = $derived(firstYear + i)}
        {@render cell(
          year,
          { cursor: year === cursor.getFullYear(), on: year === picked?.getFullYear(), now: year === today.getFullYear() },
          () => show('months', addMonths(cursor, (year - cursor.getFullYear()) * 12)),
        )}
      {/each}
    {/if}
  </div>
</div>
