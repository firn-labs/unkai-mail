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

<div class="uk-note warn {cls}" role="alert">
  <Icon name="warning" size={18} />
  <div class="uk-tx uk-col gap-2">
    <p>{m.account_setup_discovery_confirm_body({ domain })}</p>
    <ul class="uk-mono wrap-anywhere">
      {#each servers as server (server)}
        <li>{server}</li>
      {/each}
    </ul>
    <div class="uk-r">
      <button type="button" class="uk-btn sml" onclick={() => onanswer(true)}>{m.account_setup_discovery_confirm_use()}</button>
      <button type="button" class="uk-btn sml q" onclick={() => onanswer(false)}>{m.account_setup_discovery_confirm_skip()}</button>
    </div>
  </div>
</div>
