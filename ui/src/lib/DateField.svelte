<script lang="ts">
  /**
   * DateField — a day, typed or picked from a calendar sheet (#126).  Use it
   * instead of `<input type="date">`, which the system draws its own way.
   * `dateInput.ts` says what can be typed.
   *
   * The value is `YYYY-MM-DD`, or empty.
   */

  import CalendarSheet from './CalendarSheet.svelte'
  import PickerField, { type FieldProps } from './PickerField.svelte'
  import { showDay, hasFullYear, localDate, typedDay } from './dateInput'
  import { m } from '../paraglide/messages'
  import { getLocale } from '../paraglide/runtime'

  let { value = $bindable(''), ...rest }: FieldProps = $props()
</script>

<PickerField
  bind:value
  {...rest}
  icon="calendar"
  label={m.date_field_pick()}
  placeholder={m.date_field_pick()}
  format={(day) => showDay(day, getLocale())}
  parse={(text) => typedDay(text, getLocale())}
  isComplete={hasFullYear}
  today={() => localDate(new Date())}
>
  {#snippet panel(pick)}
    <CalendarSheet {value} onpick={(day) => pick(day, true)} />
  {/snippet}
</PickerField>
