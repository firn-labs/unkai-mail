<script lang="ts">
  /**
   * DayNav — which day is shown, with buttons for the day before, today and
   * the day after.  Above the one day of `DayPanel` and `EventDay`.
   */

  import { addDays } from './calendarRange'
  import StepButtons from './StepButtons.svelte'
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
<StepButtons
  previous={m.day_panel_previous()}
  next={m.day_panel_next()}
  onstep={(by) => onshow(addDays(day, by))}
  ontoday={() => onshow(new Date())}
/>
