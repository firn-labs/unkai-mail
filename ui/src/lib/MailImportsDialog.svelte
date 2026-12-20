<script lang="ts">
  /**
   * MailImportsDialog — the mail imports of this profile, running and
   * ended (#658).  Opened from the icon rail.
   */

  import { onMount } from 'svelte'
  import Icon from './Icon.svelte'
  import { mailImportsStore } from './mailImportsStore.svelte'
  import MailImportsList from './MailImportsList.svelte'
  import { m } from '../paraglide/messages'

  interface Props {
    /** The user wants to see the imported mail. */
    onopen: (target: { archiveId?: string; accountId?: string }) => void
    onclose: () => void
  }
  let { onopen, onclose }: Props = $props()

  let dialog = $state<HTMLDivElement>()
  onMount(() => dialog?.focus())
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.key === 'Escape') onclose()
  }}
/>

<!-- svelte-ignore a11y_click_events_have_key_events -->
<div
  bind:this={dialog}
  class="fixed inset-0 z-50 flex items-center justify-center bg-black/50 outline-none"
  role="dialog"
  aria-modal="true"
  aria-labelledby="mail-imports-title"
  tabindex="-1"
  onclick={(e) => {
    if (e.target === e.currentTarget) onclose()
  }}
>
  <div class="card p-5 max-w-lg w-[90%] max-h-[80vh] overflow-y-auto glass-float rounded-2xl">
    <div class="flex items-center justify-between gap-4 mb-4">
      <h2 id="mail-imports-title" class="text-base font-semibold">{m.mail_imports_title()}</h2>
      <button
        type="button"
        class="p-1.5 rounded-lg hover:bg-primary-500/10 transition-colors duration-150 ease-out"
        onclick={onclose}
        title={m.account_setup_close_label()}
        aria-label={m.account_setup_close_label()}
      >
        <Icon name="close" size={18} />
      </button>
    </div>
    {#if mailImportsStore.list.length > 0}
      <MailImportsList {onopen} onempty={onclose} />
    {:else}
      <p class="text-sm text-on-glass-muted">{m.mail_imports_empty()}</p>
    {/if}
  </div>
</div>
