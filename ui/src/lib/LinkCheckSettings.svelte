<script lang="ts">
  /**
   * LinkCheckSettings — the URLhaus list status and the abuse.ch
   * Auth-Key form, shown under the link-check toggle in Settings →
   * E-Mail (#165).
   *
   * The key lives in the OS keychain and applies to every profile on
   * this computer, like the downloaded list itself.  It only ever
   * travels frontend → backend; the status just says whether one is
   * stored.
   */

  import * as api from './api'
  import type { UrlhausStatus } from './api'
  import SettingRow from './SettingRow.svelte'
  import PasswordInput from './PasswordInput.svelte'
  import { urlhausErrorCode } from './linkSafety'
  import { m } from '../paraglide/messages'
  import { getLocale } from '../paraglide/runtime'

  const KEY_URL = 'https://auth.abuse.ch/'

  let status = $state<UrlhausStatus | null>(null)
  let keyInput = $state('')
  /** Form open although a key is stored (Replace). */
  let replacing = $state(false)
  let busy = $state<'' | 'save' | 'remove' | 'refresh'>('')
  /** Failure of the last action here; wins over the stored
   *  `status.lastError` from a background refresh. */
  let actionError = $state<string | null>(null)

  const errorCode = $derived(
    actionError ?? (status && !status.hasKey ? 'no_key' : (status?.lastError ?? null)),
  )

  $effect(() => {
    void loadStatus()
  })

  async function loadStatus() {
    try {
      status = await api.mail.getLinkCheckStatus()
    } catch (e) {
      console.warn('get_link_check_status failed', e)
      actionError = 'unexpected'
    }
  }

  async function run(action: 'save' | 'remove' | 'refresh', body: () => Promise<unknown>) {
    if (busy) return
    busy = action
    actionError = null
    try {
      await body()
    } catch (e) {
      actionError = urlhausErrorCode(e)
    }
    await loadStatus()
    busy = ''
  }

  function saveKey() {
    if (!keyInput.trim()) return
    void run('save', async () => {
      await api.mail.setUrlhausAuthKey({ key: keyInput })
      keyInput = ''
      replacing = false
      // Downloading right away is also how we learn whether
      // abuse.ch accepts the key.
      await api.mail.refreshUrlhausNow()
    })
  }

  function cancelReplace() {
    keyInput = ''
    replacing = false
    actionError = null
  }

  function openKeyPage(e: MouseEvent) {
    e.preventDefault()
    void api.system
      .openUrl({ url: KEY_URL })
      .catch((err) => console.warn('open_url failed', err))
  }

  function errorText(code: string): string {
    switch (code) {
      case 'no_key':
        return m.link_check_error_no_key()
      case 'invalid_key':
        return m.link_check_error_invalid_key()
      case 'key_rejected':
        return m.link_check_error_key_rejected()
      case 'offline':
        return m.link_check_error_offline()
      case 'server_error':
        return m.link_check_error_server()
      case 'bad_data':
        return m.link_check_error_bad_data()
      case 'keychain':
        return m.link_check_error_keychain()
      default:
        return m.link_check_error_unexpected()
    }
  }

  function refreshAge(ts: string | null): string {
    const then = ts ? new Date(ts).getTime() : NaN
    if (!Number.isFinite(then)) return m.link_check_refreshed_never()
    const minutes = Math.max(0, Math.floor((Date.now() - then) / 60_000))
    const fmt = new Intl.RelativeTimeFormat(getLocale(), { numeric: 'auto' })
    if (minutes < 60) return fmt.format(-minutes, 'minute')
    if (minutes < 60 * 24) return fmt.format(-Math.floor(minutes / 60), 'hour')
    return fmt.format(-Math.floor(minutes / (60 * 24)), 'day')
  }
</script>

{#if status}
  <SettingRow
    label={m.link_check_list_label()}
    hint={status.usable
      ? m.link_check_status({ age: refreshAge(status.lastRefreshedAt), count: status.totalUrls.toLocaleString(getLocale()) })
      : m.link_check_not_usable()}
    tone={status.usable ? undefined : 'warn'}
  >
    <button class="uk-btn sml" disabled={busy !== ''} onclick={() => void run('refresh', () => api.mail.refreshUrlhausNow())}>
      {m.account_settings_link_check_refresh_button()}
    </button>
  </SettingRow>
  <SettingRow
    label={m.link_check_key_label()}
    hint={errorCode && !busy ? errorText(errorCode) : m.link_check_key_explanation()}
    tone={errorCode && !busy ? 'err' : undefined}
  >
    {#snippet more()}
      <a class="uk-lnk uk-sm self-start" href={KEY_URL} target="_blank" rel="noopener noreferrer" onclick={openKeyPage}>
        {m.link_check_key_get_link()}
      </a>
    {/snippet}
    {#if status?.hasKey && !replacing}
      <button class="uk-btn sml" disabled={busy !== ''} title={m.link_check_key_replace()} onclick={() => (replacing = true)}>
        {m.account_settings_change()}
      </button>
      <button
        class="uk-btn sml dng"
        disabled={busy !== ''}
        title={m.link_check_key_remove()}
        onclick={() => void run('remove', () => api.mail.deleteUrlhausAuthKey())}
      >
        {m.settings_remove()}
      </button>
    {:else}
      <PasswordInput
        class="w-[200px]"
        placeholder={m.link_check_key_placeholder()}
        ariaLabel={m.link_check_key_placeholder()}
        bind:value={keyInput}
        disabled={busy !== ''}
        onkeydown={(e) => {
          if (e.key === 'Enter') {
            e.preventDefault()
            saveKey()
          }
        }}
      />
      <button class="uk-btn sml" disabled={busy !== '' || !keyInput.trim()} title={m.link_check_key_save()} onclick={saveKey}>
        {m.account_settings_save()}
      </button>
      {#if replacing}
        <button class="uk-btn sml q" disabled={busy !== ''} onclick={cancelReplace}>{m.link_check_key_cancel()}</button>
      {/if}
    {/if}
  </SettingRow>
{/if}
