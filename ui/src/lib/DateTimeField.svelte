<script lang="ts">
  /**
   * DateTimeField — a day with a time in one field.  Use it instead of
   * `<input type="datetime-local">`, where there is no room for a
   * `DateField` next to a `TimeField`.
   *
   * The value is `YYYY-MM-DDTHH:MM` in the user's zone, or empty.
   */

  import CalendarSheet from './CalendarSheet.svelte'
  import PickerField, { type FieldProps } from './PickerField.svelte'
  import TimeColumns from './TimeColumns.svelte'
  import { endsWithTime, localDate, showDateTime, splitDateTime, timeFor, typedDateTime } from './dateInput'
  import { m } from '../paraglide/messages'
  import { getLocale } from '../paraglide/runtime'

  let { value = $bindable(''), ...rest }: FieldProps = $props()
  const parts = $derived(splitDateTime(value))

  const today = () => localDate(new Date())
  const withTime = (day: string) => `${day}T${parts.time || timeFor(day)}`
</script>

<PickerField
  bind:value
  {...rest}
  icon="calendar"
  label={m.date_time_field_pick()}
  placeholder={m.date_time_field_pick()}
  format={(at) => showDateTime(at, getLocale())}
  parse={(text) => typedDateTime(text, getLocale())}
  today={() => withTime(today())}
  isComplete={endsWithTime}
>
  {#snippet panel(pick, close)}
    <div class="flex gap-3">
      <CalendarSheet value={parts.date} onpick={(day) => pick(withTime(day))} />
      <TimeColumns value={parts.time} onpick={(time) => pick(`${parts.date || today()}T${time}`)} onclose={close} />
    </div>
  {/snippet}
</PickerField>
