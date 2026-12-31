<script lang="ts">
  /** When a share link ends, for a new link and for one that exists. */
  import DateField from './DateField.svelte'
  import { addDays, localDate } from './dateInput'
  import { UPCOMING_DAYS } from './dateSuggestions'
  import Toggle from './Toggle.svelte'
  import { m } from '../paraglide/messages'

  interface Props {
    enabled: boolean
    /** `YYYY-MM-DD` */
    date: string
    disabled?: boolean
  }
  let { enabled = $bindable(), date = $bindable(), disabled = false }: Props = $props()

  const inDays = (days: number) => localDate(addDays(new Date(), days))
</script>

<div class="uk-col gap-2">
  <div class="uk-r">
    <span class="uk-grow">{m.shares_edit_expiration_label()}</span>
    <Toggle
      label={m.shares_edit_expiration_label()}
      {disabled}
      checked={enabled}
      onchange={(on) => {
        enabled = on
        // An empty date field is no help.
        if (on && !date) date = inDays(7)
      }}
    />
  </div>
  {#if enabled}
    <!-- Nextcloud refuses a link that ends today. -->
    <DateField required bind:value={date} suggestions={UPCOMING_DAYS} min={inDays(1)} ariaLabel={m.shares_edit_expiration_aria()} />
    <p class="uk-sm uk-m">{m.shares_edit_expiration_hint()}</p>
  {/if}
</div>
