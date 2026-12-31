<script lang="ts">
  /**
   * DateField — a day, typed or picked from a calendar sheet (#126).  Use it
   * instead of `<input type="date">`, which the system draws its own way.
   *
   * The value is `YYYY-MM-DD`, or empty.
   */
  import PickerField, { type FieldProps } from './PickerField.svelte'
  import { ONLY_TODAY } from './dateSuggestions'

  let { value = $bindable(''), suggestions = ONLY_TODAY, ...rest }: FieldProps = $props()
</script>

<PickerField kind="date" bind:value {suggestions} {...rest} />
