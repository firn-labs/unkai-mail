<script lang="ts">
  /**
   * Asks before servers outside of the mail domain are used. Only DNS named
   * them, which anyone on the way could have forged, and they would get the
   * password.
   */
  import Icon from './Icon.svelte'
  import { m } from '../paraglide/messages'

  interface Props {
    /** The mail domain. */
    domain: string
    /** One line each, as the user should compare them. */
    servers: string[]
    onanswer: (use: boolean) => void
    class?: string
  }
  let { domain, servers, onanswer, class: cls = '' }: Props = $props()
</script>

<div class="p-3 rounded-lg border border-warning-500/40 bg-warning-500/10 text-sm {cls}" role="alert">
  <p class="flex items-start gap-2">
    <span class="shrink-0 mt-0.5"><Icon name="warning" size={16} /></span>
    <span class="min-w-0">{m.account_setup_discovery_confirm_body({ domain })}</span>
  </p>
  <ul class="my-2 font-mono text-xs wrap-break-word">
    {#each servers as server (server)}
      <li>{server}</li>
    {/each}
  </ul>
  <div class="flex gap-2">
    <button type="button" class="btn btn-sm preset-outlined-surface-500" onclick={() => onanswer(true)}>
      {m.account_setup_discovery_confirm_use()}
    </button>
    <button type="button" class="btn btn-sm preset-outlined-surface-500" onclick={() => onanswer(false)}>
      {m.account_setup_discovery_confirm_skip()}
    </button>
  </div>
</div>
