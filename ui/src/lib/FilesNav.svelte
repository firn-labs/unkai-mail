<script lang="ts" module>
  export type FilesArea = 'files' | 'shares' | 'forms'

  /** What the three views need to know about each other. */
  export interface FilesAreaProps {
    /** Which of them the server has. */
    areas: { files: boolean; forms: boolean }
    ongo: (area: FilesArea, newFolder?: boolean) => void
  }
</script>

<script lang="ts">
  /** The sidebar that files, share links and forms have in common. */
  import type { ComponentProps } from 'svelte'
  import Icon, { type IconName } from './Icon.svelte'
  import NcAccountNav from './NcAccountNav.svelte'
  import { m } from '../paraglide/messages'

  interface Props extends FilesAreaProps, ComponentProps<typeof NcAccountNav> {
    area: FilesArea
    /** The button on top. */
    create: { label: string; disabled?: boolean; onclick: () => void }
  }
  const { area, areas, ongo, create, accounts, accountId, onselect }: Props = $props()

  const rows = $derived(
    [
      { area: 'files' as const, icon: 'files' as IconName, label: m.files_nav_all(), shown: areas.files },
      { area: 'shares' as const, icon: 'share-links' as IconName, label: m.rail_shares(), shown: areas.files },
      { area: 'forms' as const, icon: 'forms' as IconName, label: m.rail_forms(), shown: areas.forms },
    ].filter((row) => row.shown),
  )
</script>

<aside class="uk-side" aria-label={m.rail_files()}>
  <button class="uk-btn pri mb-1 flex-none" disabled={create.disabled} onclick={create.onclick}>
    <Icon name="plus" size={18} />
    {create.label}
  </button>
  {#each rows as row (row.area)}
    <button
      class={['uk-nr', row.area === area && 'on']}
      aria-current={row.area === area ? 'page' : undefined}
      onclick={() => ongo(row.area)}
    >
      <Icon name={row.icon} size={18} />
      <span class="uk-el">{row.label}</span>
    </button>
  {/each}
  <NcAccountNav {accounts} {accountId} {onselect} />
</aside>
