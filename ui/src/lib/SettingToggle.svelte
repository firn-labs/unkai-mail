<script lang="ts">
  /** A line of the settings that is on or off. */
  import type { ComponentProps } from 'svelte'
  import SettingRow from './SettingRow.svelte'
  import Toggle from './Toggle.svelte'

  interface Props extends Omit<ComponentProps<typeof SettingRow>, 'children' | 'for'> {
    checked: boolean
    disabled?: boolean
    onchange?: (checked: boolean) => void
  }
  let { checked = $bindable(), disabled = false, onchange, ...row }: Props = $props()
</script>

<SettingRow {...row}>
  <Toggle bind:checked label={row.label} {disabled} {onchange} />
</SettingRow>
