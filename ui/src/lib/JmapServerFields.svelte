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
  import SettingToggle from './SettingToggle.svelte'
  import { m } from '../paraglide/messages'

  interface Props {
    useJmap: boolean
    /** As typed; use `serverOrigin` before saving. */
    url: string
    email: string
    /** The IMAP server, which may speak JMAP too. */
    mailHost: string
  }
  let {
    useJmap = $bindable(),
    url = $bindable(),
    email,
    mailHost,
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

<div>
  <SettingToggle
    label={m.account_setup_jmap_label()}
    hint={m.account_setup_jmap_hint()}
    bind:checked={useJmap}
    onchange={() => void lookUp()}
  />
</div>

{#if useJmap}
  <label class="uk-col gap-1.5">
    <span class="uk-lab">{m.account_setup_jmap_server_label()}</span>
    <input
      type="text"
      class="uk-fld"
      bind:value={url}
      oninput={onTyped}
      placeholder={m.account_setup_jmap_server_placeholder()}
    />
    {#if looking || notFound}
      <span class="uk-sm uk-m uk-r">
        <Icon name={looking ? 'loading' : 'info'} size={16} />
        {looking ? m.account_setup_jmap_looking() : m.account_setup_jmap_not_found({ domain })}
      </span>
    {/if}
  </label>
  {#if unconfirmed}
    <ConfirmServers {domain} servers={[unconfirmed.url]} onanswer={answer} />
  {/if}
{/if}
