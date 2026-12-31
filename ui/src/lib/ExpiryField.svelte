<script lang="ts">
  /** When a share link ends, for a new link and for one that exists. */
  import DateField from './DateField.svelte'
  import { localDate } from './dateInput'
  import Toggle from './Toggle.svelte'
  import { m } from '../paraglide/messages'

  interface Props {
    enabled: boolean
    /** `YYYY-MM-DD` */
    date: string
    disabled?: boolean
  }
  let { enabled = $bindable(), date = $bindable(), disabled = false }: Props = $props()

  function inAWeek(): string {
    const d = new Date()
    d.setDate(d.getDate() + 7)
    return localDate(d)
  }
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
        if (on && !date) date = inAWeek()
      }}
    />
  </div>
  {#if enabled}
    <DateField required bind:value={date} ariaLabel={m.shares_edit_expiration_aria()} />
    <p class="uk-sm uk-m">{m.shares_edit_expiration_hint()}</p>
  {/if}
</div>
