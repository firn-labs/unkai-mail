<script lang="ts">
  /**
   * LockScreen — shown at app startup when the SQLCipher cache
   * is in FIDO-only mode (#164 Phase 1B).  Lists every registered
   * unlock method (hardware keys + the recovery passphrase),
   * runs WebAuthn or a passphrase prompt, and asks Rust to open
   * the cache pool.
   *
   * Once the unlock IPC succeeds the parent (`App.svelte`)
   * receives `onunlock()` and routes the user into the inbox.
   */

  import CloudScene from './CloudScene.svelte'
  import Icon from './Icon.svelte'
  import LogoMark from './LogoMark.svelte'
  import { m } from '../paraglide/messages'
  import { tick } from 'svelte'
  import * as api from './api'
  import { formatError } from './errors'
  import { evaluateFidoPrf } from './webauthnPrf'
  import PasswordInput from './PasswordInput.svelte'

  interface Method {
    kind: 'fido_prf' | 'passphrase'
    credentialId: string
    label: string
    salt: string
    createdAt: number
  }

  interface Props {
    methods: Method[]
    /** Remaining unlock attempts before wipe-on-failure fires.
     *  `null` when the policy is off or has no limit set — no
     *  counter is rendered in that case. */
    attemptsRemaining: number | null
    /** Fired after every failed unlock so the parent can refresh
     *  the "X tries remaining" counter without polling. */
    onattemptschange?: (next: number | null) => void
    onunlock: () => void
  }
  let { methods, attemptsRemaining, onattemptschange, onunlock }: Props = $props()

  async function refreshAttempts() {
    try {
      const s = await api.settings.databaseStatus()
      onattemptschange?.(s.attemptsRemaining)
    } catch {
      /* swallow — counter is best-effort */
    }
  }

  let busy = $state(false)
  let error = $state('')
  let passphraseValue = $state('')
  let passphraseInput = $state<HTMLInputElement | null>(null)

  const keys = $derived(methods.filter((method) => method.kind === 'fido_prf'))
  const hasPassphrase = $derived(methods.some((method) => method.kind === 'passphrase'))
  /** The key the user is asked to touch right now. */
  let waitingFor = $state<string | null>(null)

  // Not the `autofocus` attribute, which can fight with the focus of a
  // screen reader.  With a key at hand nothing has to be typed.
  $effect(() => {
    if (passphraseInput && keys.length === 0) passphraseInput.focus()
  })

  async function unlockWithPassphrase() {
    if (busy || !passphraseValue) return
    busy = true
    error = ''
    // Let Svelte flush AND give the WebView a real frame to
    // paint before we hand control off to Rust.  `tick()` +
    // `requestAnimationFrame` alone isn't enough — Tauri's IPC
    // and SQLCipher work on a worker thread, but the WebView
    // still skips repaints if the main thread doesn't yield
    // long enough.  A 32 ms setTimeout (~2 frames) reliably
    // gives the new label a chance to land before unlock
    // starts.
    await tick()
    await new Promise((r) => setTimeout(r, 32))
    try {
      await api.settings.unlockWithPassphrase({ passphrase: passphraseValue })
      passphraseValue = ''
      onunlock()
    } catch (e) {
      error = formatError(e) || m.lock_screen_unlock_failed()
      void refreshAttempts()
    } finally {
      busy = false
    }
  }

  async function unlockWithFido(method: Method) {
    if (busy) return
    busy = true
    waitingFor = method.credentialId
    error = ''
    await tick()
    await new Promise((r) => setTimeout(r, 32))
    try {
      // OS sheet pops here — Touch ID / Windows Hello / "tap
      // your security key", same UX surface the enrollment
      // already uses.
      const prfOutput = await evaluateFidoPrf(method.credentialId, method.salt)
      await api.settings.unlockWithPrf({
        credentialIdB64: method.credentialId,
        prfOutputB64: prfOutput,
      })
      onunlock()
    } catch (e) {
      error = formatError(e) || m.lock_screen_unlock_failed()
      void refreshAttempts()
    } finally {
      busy = false
      waitingFor = null
    }
  }

  function handleEnter(e: KeyboardEvent) {
    if (e.key === 'Enter') {
      e.preventDefault()
      void unlockWithPassphrase()
    }
  }
</script>

<section class="uk-full z-[1000] items-center px-[max(20px,9%)]" aria-label={m.lock_screen_title()}>
  <CloudScene />
  <div class="uk-pn flex max-h-[calc(100%-2*max(20px,var(--uk-win-h)))] w-[min(384px,100%)] flex-col gap-5 overflow-y-auto p-7">
    <LogoMark size={52} />
    <div class="uk-col gap-1">
      <h1 class="text-[23px] leading-[30px] font-semibold">{m.lock_screen_title()}</h1>
      <p class="uk-s2">{m.lock_screen_subtitle()}</p>
    </div>

    {#if methods.length === 0}
      <div class="uk-note err"><span class="uk-tx">{m.lock_screen_no_methods()}</span></div>
    {/if}
    {#if keys.length > 0}
      <div class="uk-col gap-2">
        {#each keys as method, i (method.credentialId)}
          <button
            class={['uk-btn h-[42px]! w-full', i === 0 && 'pri']}
            disabled={busy && waitingFor !== method.credentialId}
            aria-disabled={busy}
            onclick={() => void unlockWithFido(method)}
          >
            <Icon name={waitingFor === method.credentialId ? 'loading' : 'security-key'} size={18} />
            <span class="uk-el">
              {waitingFor === method.credentialId ? m.lock_screen_fido_waiting() : m.lock_screen_unlock_with({ label: method.label })}
            </span>
          </button>
        {/each}
      </div>
    {/if}
    {#if hasPassphrase}
      <div class="uk-col gap-2">
        <label class="uk-lab">
          <span>{keys.length > 0 ? m.lock_screen_or_passphrase() : m.lock_screen_recovery_passphrase()}</span>
          <PasswordInput
            placeholder={m.lock_screen_passphrase_placeholder()}
            bind:value={passphraseValue}
            bind:inputEl={passphraseInput}
            onkeydown={handleEnter}
            disabled={busy}
            autocomplete="current-password"
          />
        </label>
        <button
          class={['uk-btn w-full', keys.length === 0 && 'pri']}
          disabled={busy || !passphraseValue}
          onclick={() => void unlockWithPassphrase()}
        >
          {#if busy && !waitingFor}<Icon name="loading" size={18} />{/if}
          {busy && !waitingFor ? m.lock_screen_unlocking() : m.lock_screen_unlock()}
        </button>
      </div>
    {/if}

    {#if error}
      <div class="uk-note err" role="alert"><span class="uk-tx wrap-break-word">{error}</span></div>
    {/if}
    {#if attemptsRemaining != null}
      <p class={['uk-sm', attemptsRemaining <= 1 ? 'text-err' : attemptsRemaining <= 3 ? 'text-warn' : 'uk-m']}>
        {m.lock_screen_tries_remaining({ count: attemptsRemaining })}
      </p>
    {/if}
  </div>
</section>
