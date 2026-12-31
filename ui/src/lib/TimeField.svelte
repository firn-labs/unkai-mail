<script lang="ts">
  /**
   * TimeField — a time, typed or picked from two columns (#126).  Use it
   * instead of `<input type="time">`.
   *
   * The value is `HH:MM`, or empty.
   */

  import PickerField, { type FieldProps } from './PickerField.svelte'
  import TimeColumns from './TimeColumns.svelte'
  import { hasMinutes, typedTime } from './dateInput'
  import { m } from '../paraglide/messages'

  let { value = $bindable(''), ...rest }: FieldProps = $props()
</script>

<PickerField
  bind:value
  {...rest}
  icon="time"
  label={m.time_field_pick()}
  placeholder={m.time_field_placeholder()}
  format={(time) => time}
  parse={typedTime}
  isComplete={hasMinutes}
>
  {#snippet panel(pick, close)}
    <TimeColumns {value} start onpick={pick} onclose={close} />
  {/snippet}
</PickerField>
