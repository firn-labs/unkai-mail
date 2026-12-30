<script lang="ts">
  /** The Nextcloud accounts in the sidebar of Talk and Files. */
  import Icon from './Icon.svelte'
  import { hostname } from './names'
  import { m } from '../paraglide/messages'

  interface Props {
    accounts: { id: string; server_url: string; username: string; display_name?: string | null }[]
    accountId: string
    onselect: (id: string) => void
  }
  const { accounts, accountId, onselect }: Props = $props()

  /** The server says enough, unless there are two accounts on it. */
  function label(a: Props['accounts'][number]): string {
    const host = hostname(a.server_url)
    const alone = accounts.filter((b) => hostname(b.server_url) === host).length === 1
    return alone ? host : `${a.display_name || a.username}, ${host}`
  }
</script>

{#if accounts.length > 0}
  <div class="uk-nh"><span>{m.talk_view_account_label()}</span></div>
  {#each accounts as a (a.id)}
    <button
      class={['uk-nr', accounts.length > 1 && a.id === accountId && 'on']}
      aria-current={a.id === accountId}
      title={`${a.username}, ${hostname(a.server_url)}`}
      onclick={() => onselect(a.id)}
    >
      <Icon name="cloud" size={18} />
      <span class="uk-el">{label(a)}</span>
    </button>
  {/each}
{/if}
