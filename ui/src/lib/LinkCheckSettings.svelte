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
  import Icon from './Icon.svelte'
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

<!-- Wrapping <div>s instead of <p>s so the muted text colour doesn't
     cascade into the buttons' icons via `currentColor`. -->
{#if status}
  <div class="flex flex-wrap items-center gap-2 mt-2">
    <span class="text-xs text-surface-500">
      {m.link_check_status({
        age: refreshAge(status.lastRefreshedAt),
        count: status.totalUrls.toLocaleString(getLocale()),
      })}
    </span>
    <button
      type="button"
      class="btn btn-sm preset-tonal-surface inline-flex items-center justify-center"
      disabled={busy !== ''}
      onclick={() => void run('refresh', () => api.mail.refreshUrlhausNow())}
      title={m.account_settings_link_check_refresh_button()}
      aria-label={m.account_settings_link_check_refresh_button()}
    >
      <Icon name={busy === 'refresh' ? 'loading' : 'sync'} size={14} />
    </button>
  </div>
  {#if !status.usable}
    <p class="text-xs text-warning-600 dark:text-warning-400 mt-1">
      {m.link_check_not_usable()}
    </p>
  {/if}
{/if}

<div class="mt-3 space-y-2">
  <p class="text-xs text-surface-400">
    {m.link_check_key_explanation()}
    <a
      href={KEY_URL}
      target="_blank"
      rel="noopener noreferrer"
      class="text-primary-500 underline"
      onclick={openKeyPage}
    >{m.link_check_key_get_link()}</a>
  </p>

  {#if status?.hasKey && !replacing}
    <div class="flex flex-wrap items-center gap-2">
      <div class="inline-flex items-center gap-1 text-xs text-success-500" aria-live="polite">
        <Icon name="success" size={14} />
        <span>{m.link_check_key_saved()}</span>
      </div>
      <button
        type="button"
        class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center"
        disabled={busy !== ''}
        onclick={() => (replacing = true)}
        title={m.link_check_key_replace()}
        aria-label={m.link_check_key_replace()}
      >
        <Icon name="compose" size={14} />
      </button>
      <button
        type="button"
        class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center hover:bg-error-500/15 hover:text-error-500 hover:border-error-500/40"
        disabled={busy !== ''}
        onclick={() => void run('remove', () => api.mail.deleteUrlhausAuthKey())}
        title={m.link_check_key_remove()}
        aria-label={m.link_check_key_remove()}
      >
        <Icon name={busy === 'remove' ? 'loading' : 'trash'} size={14} />
      </button>
    </div>
  {:else if status}
    <div class="flex items-center gap-2">
      <PasswordInput
        class="flex-1 max-w-md"
        inputClass="text-sm px-2 py-1 rounded-lg"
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
      <button
        type="button"
        class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center"
        disabled={busy !== '' || !keyInput.trim()}
        onclick={saveKey}
        title={m.link_check_key_save()}
        aria-label={m.link_check_key_save()}
      >
        <Icon name={busy === 'save' ? 'loading' : 'save-draft'} size={14} />
      </button>
      {#if replacing}
        <button
          type="button"
          class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center"
          disabled={busy !== ''}
          onclick={cancelReplace}
          title={m.link_check_key_cancel()}
          aria-label={m.link_check_key_cancel()}
        >
          <Icon name="close" size={14} />
        </button>
      {/if}
    </div>
  {/if}

  {#if errorCode && !busy}
    <div class="text-xs text-error-500" role="alert">{errorText(errorCode)}</div>
  {/if}
</div>
