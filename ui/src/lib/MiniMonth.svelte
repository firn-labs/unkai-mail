<script lang="ts">
  /**
   * MiniMonth — a month as a small sheet.  The week that is open in the
   * calendar is marked, a click on a day opens its week.
   */

  import Icon from './Icon.svelte'
  import { isSameDay, monthGrid } from './monthGrid'
  import { m } from '../paraglide/messages'
  import { getLocale } from '../paraglide/runtime'

  interface Props {
    /** Monday of the open week. */
    week: Date
    today: Date
    onpick: (day: Date) => void
  }
  let { week, today, onpick }: Props = $props()

  /** The user can leaf through without moving the calendar; opening another
   *  week brings its month back. */
  let leafed = $state(0)
  $effect(() => {
    void week
    leafed = 0
  })
  // The Thursday decides, as for the number of the week.
  const month = $derived(new Date(week.getFullYear(), week.getMonth(), week.getDate() + 3))
  const shown = $derived(new Date(month.getFullYear(), month.getMonth() + leafed, 1))
  const weeks = $derived(monthGrid(shown))
</script>

<div class="px-1.5 pt-2.5">
  <div class="uk-r gap-0! pb-1.5 pl-1.5">
    <b class="uk-grow font-semibold">{shown.toLocaleDateString(getLocale(), { month: 'long', year: 'numeric' })}</b>
    <button class="uk-ib t" title={m.mini_month_previous()} aria-label={m.mini_month_previous()} onclick={() => leafed--}>
      <Icon name="nav-backward" size={14} />
    </button>
    <button class="uk-ib t" title={m.mini_month_next()} aria-label={m.mini_month_next()} onclick={() => leafed++}>
      <Icon name="nav-forward" size={14} />
    </button>
  </div>
  <div class="uk-mm">
    {#each weeks[0] as day (day.getDay())}
      <span class="uk-m">{day.toLocaleDateString(getLocale(), { weekday: 'short' }).slice(0, 2)}</span>
    {/each}
    {#each weeks as row (row[0].getTime())}
      {const open = $derived(isSameDay(row[0], week))}
      {#each row as day, i (day.getTime())}
        <button
          class={[open && 'wk', open && i === 0 && 'a', open && i === 6 && 'z', isSameDay(day, today) ? 'td' : day.getMonth() !== shown.getMonth() && 'o']}
          aria-label={day.toLocaleDateString(getLocale(), { dateStyle: 'full' })}
          aria-current={isSameDay(day, today) ? 'date' : undefined}
          onclick={() => onpick(day)}
        >
          {day.getDate()}
        </button>
      {/each}
    {/each}
  </div>
</div>
