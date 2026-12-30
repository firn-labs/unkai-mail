<script lang="ts">
  /**
   * Security settings — FIDO unlock enrollment (#164, Phase 1A).
   *
   * Lists registered FIDO credentials for the SQLCipher database
   * and lets the user add or remove them.  Enrollment uses
   * WebAuthn's PRF extension via the OS — Touch ID, Windows
   * Hello, USB hardware key, whichever the user picks at the
   * authenticator sheet.  The PRF output gets shipped to Rust,
   * which uses it as an AES-256-GCM key to wrap the DB master
   * key inside the keychain envelope.
   *
   * Phase 1A: enrollment scaffolding.  The plain master key
   * stays in the keychain alongside the wraps so cold launch
   * still works without a hardware-key tap.  Phase 1B will
   * delete the plain key, gate startup on unlock, and surface
   * a real lock screen.
   */

  import * as api from './api'
  import { formatError } from './errors'
  import Icon from './Icon.svelte'
  import SettingRow from './SettingRow.svelte'
  import SettingToggle from './SettingToggle.svelte'
  import {
    enrollFidoCredential,
    evaluateFidoPrf,
    isWebAuthnAvailable,
  } from './webauthnPrf'
  import PasswordInput from './PasswordInput.svelte'
  import { m } from '../paraglide/messages'
  import { getLocale } from '../paraglide/runtime'

  interface FidoCredential {
    kind: 'fido_prf' | 'passphrase'
    credentialId: string
    label: string
    salt: string
    createdAt: number
  }
  interface FidoStatus {
    hasPlainKey: boolean
    credentials: FidoCredential[]
  }

  /** Whether the registered methods meet the safety bar for
   *  enabling FIDO-only mode: at least one passphrase OR ≥ 2
   *  hardware keys.  Without one of those, losing a single key
   *  would lock the cache permanently. */
  function safeForFidoOnlyMode(s: FidoStatus | null): boolean {
    if (!s) return false
    const passphraseCount = s.credentials.filter((c) => c.kind === 'passphrase').length
    const fidoCount = s.credentials.filter((c) => c.kind === 'fido_prf').length
    return passphraseCount >= 1 || fidoCount >= 2
  }

  let status = $state<FidoStatus | null>(null)
  let loading = $state(true)
  // Per-action in-flight flags.  A single shared `busy` flag would
  // make every button's loading icon flip on at the same time,
  // even when only one action is actually running — so each
  // mutating handler owns its own flag, and `anyBusy` is the
  // derived "block other actions while something is in flight"
  // gate.  Buttons read their own flag for the loading icon, and
  // `anyBusy` for `disabled` so the user can't kick off two
  // mutations concurrently.
  let addingKey = $state(false)
  let savingPassphrase = $state(false)
  let removingKey = $state(false)
  let disablingEncryption = $state(false)
  const anyBusy = $derived(addingKey || savingPassphrase || removingKey || disablingEncryption)
  let error = $state('')
  // Just a coarse "WebAuthn API exists" check.  Don't gate on
  // PRF capability up front — older engines mis-report it; let
  // the actual `credentials.create` reveal the truth.
  const webauthnAvailable = $state(isWebAuthnAvailable())

  let newLabel = $state('')
  /** The name of a new hardware key is being asked for. */
  let namingKey = $state(false)
  /** Fixed label for the passphrase entry — there's only ever
   *  one passphrase wrap (it's the recovery slot, not a per-
   *  device thing), so the user doesn't need to name it. */
  // i18n-ignore: stored with the entry, never shown
  const PASSPHRASE_LABEL = 'Recovery passphrase'
  let passphraseValue = $state('')
  let passphraseConfirm = $state('')
  /** Editing a passphrase that's already registered.  When false
   *  and a passphrase exists, the form collapses to a "Change
   *  passphrase" affordance on the registered-methods row. */
  let passphraseEditing = $state(false)
  /** Has a passphrase already been enrolled? */
  const hasPassphrase = $derived(
    !!status?.credentials.some((c) => c.kind === 'passphrase'),
  )
  /** Master "Key Encryption" toggle.  Drives both the
   *  registration UI gate AND the backend FIDO-only-mode
   *  switch:
   *
   *  - User flips ON: registration UI becomes interactive.
   *    As soon as the registered methods cover a recovery
   *    path (≥ 1 passphrase or ≥ 2 hardware keys), the
   *    backend automatically drops the plain master key from
   *    the keychain envelope — every subsequent cold launch
   *    will require authentication.
   *  - User flips OFF: registration UI greys out.  If the
   *    backend is already in FIDO-only mode, we can't
   *    transparently restore the plain key (we'd need to
   *    re-derive the master via the unlock flow), so we
   *    surface that as a clear error and leave the toggle
   *    on until the user does the disable dance manually.
   *
   *  Persisted in localStorage so the user's intent survives
   *  launches even when no methods are registered yet
   *  (toggle stays "on" but the backend stays plain-mode
   *  until they enroll a method). */
  let keyEncryptionEnabled = $state(false)
  $effect(() => {
    try {
      keyEncryptionEnabled = localStorage.getItem('unkai.keyEncryption') === '1'
    } catch {
      /* localStorage may be unavailable in some webview modes */
    }
  })
  function persistToggle(v: boolean) {
    try {
      localStorage.setItem('unkai.keyEncryption', v ? '1' : '0')
    } catch {
      /* swallow — webview may not expose localStorage */
    }
  }
  async function setKeyEncryption(v: boolean) {
    if (anyBusy) return
    if (v) {
      keyEncryptionEnabled = true
      persistToggle(true)
      // The backend flip happens in the $effect below once the
      // user has actually registered a recovery method.
    } else {
      // Turning off: if FIDO-only mode is active, ask the
      // backend to write the in-memory master key back into the
      // keychain envelope so cold launches stop showing the
      // lock screen.  Cache must be unlocked (it is — the user
      // is in Settings, which lives behind the unlock screen)
      // for the master key to be in memory.
      if (status && !status.hasPlainKey) {
        disablingEncryption = true
        try {
          await api.settings.disableFidoOnlyMode()
          keyEncryptionEnabled = false
          persistToggle(false)
          await loadStatus()
        } catch (e) {
          error = formatError(e) || m.security_encryption_disable_failed()
        } finally {
          disablingEncryption = false
        }
        return
      }
      keyEncryptionEnabled = false
      persistToggle(false)
    }
  }
  /** Auto-activate FIDO-only mode when the toggle is on AND
   *  the registered methods cover a recovery path AND the
   *  backend still has the plain master key.  Saves the user
   *  from having to find a separate "activate" button. */
  $effect(() => {
    if (anyBusy) return
    if (!keyEncryptionEnabled) return
    if (!status) return
    if (!status.hasPlainKey) return // already FIDO-only
    if (!safeForFidoOnlyMode(status)) return
    void (async () => {
      try {
        await api.settings.enableFidoOnlyMode()
        await loadStatus()
      } catch (e) {
        error = formatError(e) || m.security_encryption_activate_failed()
      }
    })()
  })

  async function loadStatus() {
    loading = true
    try {
      status = await api.settings.fidoStatus()
    } catch (e) {
      error = formatError(e) || m.security_status_load_failed()
    } finally {
      loading = false
    }
  }

  $effect(() => {
    void loadStatus()
  })

  // ── Wipe-on-failed-authentication policy ────────────────────
  // Stored in the keychain envelope (so it survives across
  // FIDO-only / plain transitions).  `wipeMaxAttemptsRaw` is a
  // string so we can render an empty input as "unlimited".
  interface WipePolicy {
    enabled: boolean
    maxAttempts: number | null
  }
  let wipePolicy = $state<WipePolicy>({ enabled: false, maxAttempts: null })
  let wipeMaxAttemptsRaw = $state('')
  let wipeSaving = $state(false)

  async function loadWipePolicy() {
    try {
      const p = await api.settings.getWipePolicy()
      wipePolicy = p
      wipeMaxAttemptsRaw = p.maxAttempts != null ? String(p.maxAttempts) : ''
    } catch (e) {
      console.warn('get_wipe_policy failed', e)
    }
  }
  $effect(() => {
    void loadWipePolicy()
  })

  async function saveWipePolicy(next: WipePolicy) {
    wipeSaving = true
    try {
      await api.settings.setWipePolicy({
        policy: { enabled: next.enabled, maxAttempts: next.maxAttempts },
      })
      wipePolicy = next
    } catch (e) {
      error = formatError(e) || m.security_wipe_save_failed()
    } finally {
      wipeSaving = false
    }
  }

  function onWipeToggle(checked: boolean) {
    const parsed = parseInt(wipeMaxAttemptsRaw, 10)
    void saveWipePolicy({
      enabled: checked,
      maxAttempts: checked && Number.isFinite(parsed) && parsed > 0 ? parsed : null,
    })
  }

  function onWipeMaxAttemptsChange() {
    if (!wipePolicy.enabled) return
    const parsed = parseInt(wipeMaxAttemptsRaw, 10)
    void saveWipePolicy({
      enabled: true,
      maxAttempts: Number.isFinite(parsed) && parsed > 0 ? parsed : null,
    })
  }

  async function addKey() {
    if (anyBusy) return
    const label = newLabel.trim() || m.security_key_untitled()
    addingKey = true
    error = ''
    try {
      // Generate a fresh PRF salt server-side so it shares the
      // app's RNG and can't be influenced from the renderer.
      const saltB64 = await api.settings.fidoGenerateSalt()
      // The OS shows its own auth sheet here; we receive the
      // PRF output once the user authenticates.
      const enrolled = await enrollFidoCredential(saltB64, 'unkai-user', label)
      await api.settings.fidoEnroll({
        credentialIdB64: enrolled.credentialIdB64,
        saltB64: enrolled.saltB64,
        prfOutputB64: enrolled.prfOutputB64,
        label,
      })
      newLabel = ''
      namingKey = false
      await loadStatus()
    } catch (e) {
      error = formatError(e) || m.security_add_key_failed()
    } finally {
      addingKey = false
    }
  }

  async function addPassphrase() {
    if (anyBusy) return
    if (passphraseValue.length < 8) {
      error = m.security_passphrase_too_short()
      return
    }
    if (passphraseValue !== passphraseConfirm) {
      error = m.security_passphrase_mismatch()
      return
    }
    savingPassphrase = true
    error = ''
    try {
      await api.settings.fidoEnrollPassphrase({
        passphrase: passphraseValue,
        label: PASSPHRASE_LABEL,
      })
      passphraseValue = ''
      passphraseConfirm = ''
      passphraseEditing = false
      await loadStatus()
    } catch (e) {
      error = formatError(e) || m.security_passphrase_save_failed()
    } finally {
      savingPassphrase = false
    }
  }

  async function removeKey(c: FidoCredential) {
    if (anyBusy) return
    // Pre-flight: removing the last unlock method while
    // FIDO-only mode is active would orphan the encrypted DB
    // forever.  The backend rejects this too, but catching it
    // here gives the user a message that names the actual
    // problem instead of the generic "cannot remove last
    // hardware key" text.
    if (status && !status.hasPlainKey && status.credentials.length <= 1) {
      error =
        c.kind === 'passphrase'
          ? m.security_remove_last_passphrase()
          : m.security_remove_last_key()
      return
    }
    const name = c.kind === 'passphrase' ? m.security_method_passphrase() : c.label
    if (!confirm(m.security_remove_confirm({ name }))) return
    removingKey = true
    error = ''
    try {
      // Require the user to actually still possess the key
      // before we let them drop the wrap.  Only meaningful for
      // FIDO PRF wraps — passphrase entries have no
      // authenticator to evaluate, and forcing one through
      // `evaluateFidoPrf` would surface a confusing
      // "WebAuthn unavailable" error on Linux.  Plain-key mode
      // skips the check entirely so a user with a lost key
      // can still drop the wrap.
      if (status && !status.hasPlainKey && c.kind === 'fido_prf') {
        await evaluateFidoPrf(c.credentialId, c.salt)
      }
      await api.settings.fidoRemove({ credentialIdB64: c.credentialId })
      await loadStatus()
    } catch (e) {
      error = formatError(e) || m.security_remove_failed()
    } finally {
      removingKey = false
    }
  }

  const encryptionHint = $derived.by(() => {
    if (!keyEncryptionEnabled) return m.security_encryption_off()
    if (status && !status.hasPlainKey) return m.security_encryption_active()
    if (safeForFidoOnlyMode(status)) return m.security_encryption_activating()
    return m.security_encryption_needs_method()
  })

  function cancelPassphrase() {
    passphraseEditing = false
    passphraseValue = ''
    passphraseConfirm = ''
  }

  function fmtDate(epoch: number): string {
    if (!epoch) return ''
    return new Date(epoch * 1000).toLocaleDateString(getLocale(), {
      year: 'numeric',
      month: 'short',
      day: 'numeric',
    })
  }
</script>

{#if error}
  <div class="uk-note err" role="alert"><span class="uk-tx wrap-break-word">{error}</span></div>
{/if}

{#if loading && !status}
  <p class="uk-m">{m.shell_loading()}</p>
{:else}
  <section>
    <h2>{m.security_storage_title()}</h2>
    <SettingToggle
      label={m.security_encryption_title()}
      hint={encryptionHint}
      checked={keyEncryptionEnabled}
      disabled={disablingEncryption}
      onchange={(v) => void setKeyEncryption(v)}
    />
    {#if keyEncryptionEnabled}
      <SettingToggle
        label={m.security_wipe_title()}
        hint={m.security_wipe_hint()}
        checked={wipePolicy.enabled}
        disabled={wipeSaving}
        onchange={onWipeToggle}
      />
      {#if wipePolicy.enabled}
        <SettingRow label={m.security_wipe_max_label()} for="wipe-max" hint={m.security_wipe_max_hint()}>
          <input
            id="wipe-max"
            type="number"
            min="1"
            placeholder={m.security_wipe_unlimited()}
            class="uk-fld w-[110px]!"
            bind:value={wipeMaxAttemptsRaw}
            onchange={onWipeMaxAttemptsChange}
            disabled={wipeSaving}
          />
        </SettingRow>
      {/if}
    {/if}
  </section>

  {#if keyEncryptionEnabled}
    <section>
      <h2>{m.security_methods_title()}</h2>
      {#each status?.credentials ?? [] as c (c.credentialId)}
        {const isPassphrase = $derived(c.kind === 'passphrase')}
        <SettingRow
          label={isPassphrase ? m.security_method_passphrase() : c.label}
          hint={isPassphrase
            ? m.security_method_passphrase_added({ date: fmtDate(c.createdAt) })
            : m.security_method_key_added({ date: fmtDate(c.createdAt) })}
        >
          {#if isPassphrase}
            <button
              class="uk-btn sml"
              disabled={anyBusy}
              title={m.security_passphrase_change_button()}
              onclick={() => {
                cancelPassphrase()
                passphraseEditing = true
              }}
            >
              {m.account_settings_change()}
            </button>
          {/if}
          <button class="uk-btn sml dng" disabled={anyBusy} onclick={() => void removeKey(c)}>{m.settings_remove()}</button>
        </SettingRow>
      {/each}

      {#if !hasPassphrase || passphraseEditing}
        <div class="uk-sr items-start!">
          <div class="uk-tx">
            <div>{hasPassphrase ? m.security_passphrase_change_title() : m.security_passphrase_add_title()}</div>
            <span>{m.security_passphrase_hint()}</span>
          </div>
          <div class="uk-col w-[260px] flex-none gap-2">
            <PasswordInput
              placeholder={m.security_passphrase_placeholder()}
              ariaLabel={m.security_passphrase_placeholder()}
              bind:value={passphraseValue}
              disabled={anyBusy}
              autocomplete="new-password"
            />
            <PasswordInput
              placeholder={m.security_passphrase_confirm_placeholder()}
              ariaLabel={m.security_passphrase_confirm_placeholder()}
              bind:value={passphraseConfirm}
              disabled={anyBusy}
              autocomplete="new-password"
            />
            <div class="uk-r justify-end">
              {#if passphraseEditing}
                <button class="uk-btn sml q" disabled={anyBusy} onclick={cancelPassphrase}>{m.security_passphrase_cancel_button()}</button>
              {/if}
              <button class="uk-btn sml pri" disabled={anyBusy || passphraseValue.length < 8} onclick={() => void addPassphrase()}>
                {#if savingPassphrase}<Icon name="loading" size={16} />{/if}
                {m.account_settings_save()}
              </button>
            </div>
          </div>
        </div>
      {/if}

      <!-- Some Linux builds have no WebAuthn.  The passphrase works
           everywhere. -->
      {#if !webauthnAvailable}
        <div class="uk-note warn mt-3">
          <Icon name="warning" size={18} />
          <div class="uk-tx">
            <p class="font-semibold">{m.security_webauthn_missing_title()}</p>
            <p>{@html m.security_webauthn_missing_hint_html()}</p>
          </div>
        </div>
      {:else if namingKey}
        <SettingRow label={m.security_add_key_title()} for="new-key-label" hint={m.security_add_key_hint()}>
          <!-- svelte-ignore a11y_autofocus -->
          <input
            id="new-key-label"
            type="text"
            class="uk-fld w-[180px]!"
            placeholder={m.security_key_label_placeholder()}
            bind:value={newLabel}
            disabled={anyBusy}
            autofocus
            onkeydown={(e) => {
              if (e.key === 'Enter') void addKey()
              else if (e.key === 'Escape') namingKey = false
            }}
          />
          <button class="uk-btn sml pri" disabled={anyBusy} onclick={() => void addKey()}>
            {#if addingKey}<Icon name="loading" size={16} />{/if}
            {m.security_add_key_button()}
          </button>
        </SettingRow>
      {:else}
        <div class="pt-3">
          <button class="uk-btn sml" disabled={anyBusy} onclick={() => (namingKey = true)}>{m.security_add_key_title()}</button>
        </div>
      {/if}
    </section>
  {/if}
{/if}
