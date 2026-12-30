<script lang="ts">
  /**
   * Toggle — a switch for a setting that applies at once.
   *
   *   <Toggle bind:checked={value} label="Enable feature" />
   */

  interface Props {
    checked: boolean
    /** Optional aria label.  When omitted callers should
     *  associate the toggle with surrounding text via context. */
    label?: string
    disabled?: boolean
    onchange?: (checked: boolean) => void
    class?: string
  }
  let {
    checked = $bindable(),
    label = '',
    disabled = false,
    onchange,
    class: cls = '',
  }: Props = $props()

  function flip() {
    if (disabled) return
    checked = !checked
    onchange?.(checked)
  }
</script>

<button
  type="button"
  role="switch"
  aria-checked={checked}
  aria-label={label || undefined}
  disabled={disabled || undefined}
  onclick={flip}
  class="uk-sw disabled:cursor-default disabled:opacity-50 {cls}"
></button>
