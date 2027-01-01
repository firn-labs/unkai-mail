<script lang="ts">
  /**
   * DayNav — which day is shown, with buttons for the day before, today and
   * the day after.  Above the one day of `DayPanel` and `EventDay`.
   */

  import { addDays } from './calendarRange'
  import Icon from './Icon.svelte'
  import { m } from '../paraglide/messages'
  import { getLocale } from '../paraglide/runtime'

  interface Props {
    day: Date
    onshow: (day: Date) => void
  }
  let { day, onshow }: Props = $props()

  const long = $derived(
    day.toLocaleDateString(getLocale(), { weekday: 'long', day: 'numeric', month: 'long', year: 'numeric' }),
  )
</script>

<h2 class="uk-h2 uk-el uk-grow" title={long} aria-label={long} aria-live="polite">
  {day.toLocaleDateString(getLocale(), { weekday: 'short', day: 'numeric', month: 'short' })}
</h2>
<button type="button" class="uk-ib" title={m.day_panel_previous()} aria-label={m.day_panel_previous()} onclick={() => onshow(addDays(day, -1))}>
  <Icon name="nav-backward" size={16} />
</button>
<button type="button" class="uk-btn sml" title={m.calendar_view_today()} onclick={() => onshow(new Date())}>{m.date_field_today()}</button>
<button type="button" class="uk-ib" title={m.day_panel_next()} aria-label={m.day_panel_next()} onclick={() => onshow(addDays(day, 1))}>
  <Icon name="nav-forward" size={16} />
</button>
