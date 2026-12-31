<script lang="ts">
  /**
   * MailImportsDialog — the mail imports of this profile, running and
   * ended (#658).  Opened from the top bar.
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
  class="uk-veil dim outline-none"
  role="dialog"
  aria-modal="true"
  aria-labelledby="mail-imports-title"
  tabindex="-1"
  onclick={(e) => {
    if (e.target === e.currentTarget) onclose()
  }}
>
  <div class="uk-dlg max-h-[min(80vh,var(--uk-dlg-h))] w-[min(560px,100%)]! gap-2! overflow-y-auto">
    <header class="uk-r">
      <h2 class="uk-h2 uk-grow" id="mail-imports-title">{m.mail_imports_title()}</h2>
      <button type="button" class="uk-ib" onclick={onclose} title={m.account_setup_close_label()} aria-label={m.account_setup_close_label()}>
        <Icon name="close" size={18} />
      </button>
    </header>
    {#if mailImportsStore.list.length > 0}
      <div><MailImportsList {onopen} onempty={onclose} /></div>
    {:else}
      <p class="uk-m">{m.mail_imports_empty()}</p>
    {/if}
  </div>
</div>
