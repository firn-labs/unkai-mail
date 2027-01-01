<script lang="ts">
  /**
   * StepButtons — back, today and forward, for whatever shows one day or one
   * week at a time: the calendar, `DayNav` and `SlotPlanner`.
   */

  import Icon from './Icon.svelte'
  import { m } from '../paraglide/messages'

  interface Props {
    /** What the arrows do, such as "Previous week". */
    previous: string
    next: string
    onstep: (by: 1 | -1) => void
    ontoday: () => void
  }
  let { previous, next, onstep, ontoday }: Props = $props()
</script>

<button type="button" class="uk-ib" title={previous} aria-label={previous} onclick={() => onstep(-1)}>
  <Icon name="nav-backward" size={16} />
</button>
<button type="button" class="uk-btn sml" title={m.calendar_view_today()} onclick={ontoday}>{m.date_field_today()}</button>
<button type="button" class="uk-ib" title={next} aria-label={next} onclick={() => onstep(1)}>
  <Icon name="nav-forward" size={16} />
</button>
