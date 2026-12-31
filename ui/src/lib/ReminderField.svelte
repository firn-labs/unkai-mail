<script lang="ts">
  /** "Remind me" of a mail (#415) in a menu: when, set and remove. */
  import DateTimeField from './DateTimeField.svelte'
  import Icon from './Icon.svelte'
  import { REMINDER_TIMES } from './dateSuggestions'
  import { formatReminderTime, reminderFromInput, reminderMoment } from './mailReminders'
  import { m } from '../paraglide/messages'

  interface Props {
    /** Unix seconds of the reminder that is set. */
    current: number | null
    /** `null` removes it. */
    onset: (when: number | null) => void
  }
  let { current, onset }: Props = $props()

  let value = $state('')

  function setTyped() {
    const when = reminderFromInput(value)
    if (when !== null) onset(when)
  }
</script>

<p class="uk-sm uk-m px-2.5 py-1.5">
  {current ? m.mail_reminder_set_for({ time: formatReminderTime(current) }) : m.mail_reminder_label()}
</p>
<div class="uk-r px-2.5 pb-2">
  <DateTimeField
    size="sm"
    class="uk-grow"
    ariaLabel={m.mail_reminder_label()}
    suggestions={REMINDER_TIMES}
    onchoose={(at) => onset(reminderMoment(at))}
    bind:value
  />
  <button
    type="button"
    class="uk-ib t"
    title={m.mail_reminder_set_custom()}
    aria-label={m.mail_reminder_set_custom()}
    disabled={!value}
    onclick={setTyped}
  >
    <Icon name="check" size={16} />
  </button>
</div>
{#if current}
  <button type="button" class="uk-mi d" onclick={() => onset(null)}>{m.mail_reminder_remove()}</button>
{/if}
