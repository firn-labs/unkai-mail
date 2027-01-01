<script lang="ts">
  /**
   * AvailabilityNote — whether the attendees have time at the time of the
   * event (#137), with the way to `SlotPlanner`.
   */

  import { verdictFor, type Person } from './availability'
  import { useAvailability } from './availability.svelte'
  import { verdictText } from './availabilityText'
  import { dayRange } from './calendarRange'
  import type { Span } from './freeSlots'
  import Icon from './Icon.svelte'
  import { m } from '../paraglide/messages'

  interface Props {
    ncId: string
    people: Person[]
    start: Date
    end: Date
    /** The time the edited event has on the server. */
    self?: Span
    onfind: () => void
  }
  let { ncId, people, start, end, self, onfind }: Props = $props()

  // Whole days, so that moving the event within the day asks nobody again.
  const asked = useAvailability(
    () => ({ ncId, people, range: { start: dayRange(start).start, end: dayRange(end).end } }),
    () => self,
  )
  const verdict = $derived(verdictFor(asked.times, { start, end }))
  const text = $derived(asked.loading ? { main: m.free_busy_checking() } : verdictText(verdict))
  const kind = $derived(
    asked.error ? 'err' : asked.loading ? '' : verdict.busy.length ? 'warn' : verdict.unknown.length ? '' : 'ok',
  )
</script>

<div class={['uk-note', kind]} role="status">
  {#if asked.error}
    <span class="uk-tx wrap-anywhere">{asked.error}</span>
  {:else}
    <span class={kind === 'warn' ? 'text-warn' : kind === 'ok' ? 'text-ok' : 'uk-m'}>
      <Icon name={asked.loading ? 'loading' : kind === 'warn' ? 'warning' : kind === 'ok' ? 'success' : 'help'} size={18} />
    </span>
    <span class="uk-tx wrap-anywhere">
      {text.main}
      {#if text.more}<span class="uk-sm uk-s2 block">{text.more}</span>{/if}
    </span>
  {/if}
  <button type="button" class="uk-btn sml" onclick={onfind}>{m.free_busy_title()}</button>
</div>
