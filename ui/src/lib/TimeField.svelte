<script lang="ts">
  /**
   * TimeField — a time, typed or picked from two columns (#126).  Use it
   * instead of `<input type="time">`.
   *
   * The value is `HH:MM`, or empty.
   */
  import PickerField, { type FieldProps } from './PickerField.svelte'

  let { value = $bindable(''), ...rest }: FieldProps = $props()
</script>

<PickerField kind="time" bind:value {...rest} />
