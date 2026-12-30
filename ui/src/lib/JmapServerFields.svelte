<script lang="ts">
  /**
   * The choice between IMAP and JMAP and the address of the JMAP server,
   * for the setup wizard and the account settings. Without an address the
   * account would use IMAP, so switching JMAP on looks for one.
   */
  import * as api from './api'
  import type { JmapServer } from './api'
  import ConfirmServers from './ConfirmServers.svelte'
  import Icon from './Icon.svelte'
  import Toggle from './Toggle.svelte'
  import { m } from '../paraglide/messages'

  interface Props {
    useJmap: boolean
    /** As typed; use `serverOrigin` before saving. */
    url: string
    email: string
    /** The IMAP server, which may speak JMAP too. */
    mailHost: string
    /** Smaller fields, as in the settings. */
    compact?: boolean
  }
  let {
    useJmap = $bindable(),
    url = $bindable(),
    email,
    mailHost,
    compact = false,
  }: Props = $props()

  let looking = $state(false)
  let notFound = $state(false)
  /** A server outside of the mail domain, named by DNS records that anyone
   *  on the way could have forged. It would get the password. */
  let unconfirmed = $state<JmapServer | null>(null)
  const domain = $derived(email.split('@')[1]?.trim() ?? '')

  let lookups = 0
  $effect(() => () => void lookups++)

  async function lookUp() {
    const mine = ++lookups
    notFound = false
    unconfirmed = null
    looking = false
    if (!useJmap || url.trim()) return
    looking = true
    let found: JmapServer | null = null
    try {
      found = await api.accounts.discoverJmapServer({
        email: email.trim(),
        mailHost: mailHost.trim() || null,
      })
    } catch (e) {
      console.warn('discover_jmap_server failed:', e)
    }
    // Switched off or typed meanwhile.
    if (mine !== lookups) return
    looking = false
    if (!found) notFound = true
    else if (found.confirm) unconfirmed = found
    else url = found.url
  }

  function onTyped() {
    lookups++
    looking = false
    notFound = false
    unconfirmed = null
  }

  function answer(use: boolean) {
    if (use && unconfirmed) url = unconfirmed.url
    unconfirmed = null
  }
</script>

<div class="flex items-center justify-between gap-3 p-3 rounded-lg bg-surface-200/50 dark:bg-surface-700/40">
  <div class="flex items-start gap-2 min-w-0">
    <span class="text-primary-500 mt-0.5"><Icon name="sync" size={16} /></span>
    <div class="min-w-0">
      <span class="block text-sm font-medium text-surface-700 dark:text-surface-200">{m.account_setup_jmap_label()}</span>
      <span class="block text-xs text-surface-500">{m.account_setup_jmap_hint()}</span>
    </div>
  </div>
  <Toggle bind:checked={useJmap} label={m.account_setup_jmap_label()} onchange={() => void lookUp()} />
</div>

{#if useJmap}
  <label class="block mt-3">
    <span class={compact ? 'text-xs text-surface-500' : 'text-sm font-medium text-surface-700 dark:text-surface-300'}>
      {m.account_setup_jmap_server_label()}
    </span>
    <input
      type="text"
      bind:value={url}
      oninput={onTyped}
      placeholder={m.account_setup_jmap_server_placeholder()}
      class="input w-full mt-1 px-3 py-2 rounded-lg {compact ? 'text-sm' : ''}"
    />
    {#if looking}
      <span class="text-xs text-surface-500 mt-1 flex items-center gap-1">
        <Icon name="loading" size={12} />
        {m.account_setup_jmap_looking()}
      </span>
    {:else if notFound}
      <span class="text-xs text-surface-500 mt-1 flex items-center gap-1">
        <Icon name="info" size={12} />
        {m.account_setup_jmap_not_found({ domain })}
      </span>
    {/if}
  </label>

  {#if unconfirmed}
    <ConfirmServers class="mt-3" {domain} servers={[unconfirmed.url]} onanswer={answer} />
  {/if}
{/if}
