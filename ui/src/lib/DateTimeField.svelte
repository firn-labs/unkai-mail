<script lang="ts">
  /**
   * DateTimeField — a day with a time in one field.  Use it instead of
   * `<input type="datetime-local">`, where there is no room for a
   * `DateField` next to a `TimeField`.
   *
   * The value is `YYYY-MM-DDTHH:MM` in the user's zone, or empty.
   */
  import PickerField, { type FieldProps } from './PickerField.svelte'

  let { value = $bindable(''), ...rest }: FieldProps = $props()
</script>

<PickerField kind="datetime" bind:value {...rest} />
