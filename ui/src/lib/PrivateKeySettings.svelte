<!--
  The private key of an account for one kind of encryption: import,
  replace, remove, and "Unlock automatically".  `EncryptionSettings`
  (OpenPGP, #57) and `SmimeSettings` (S/MIME, #338) say where the key
  comes from and which commands to call.

  The passphrase only proves on import that the key opens.  It is kept
  only if the user turns on "Unlock automatically", and then in the
  keychain of the operating system.
-->
<script lang="ts" module>
  export interface KeyAccount {
    id: string
  }

  export interface KeyStatus {
    present: boolean
    /** As it is shown. */
    fingerprint: string | null
  }

  /** What the panel does with the keys of an account. */
  export interface KeyCommands {
    status: (accountId: string) => Promise<KeyStatus>
    /** Import what the user chose in `source`. */
    import: (accountId: string, passphrase: string) => Promise<unknown>
    remove: (accountId: string) => Promise<unknown>
    hasUnlock: (accountId: string) => Promise<boolean>
    enableUnlock: (accountId: string, passphrase: string) => Promise<unknown>
    disableUnlock: (accountId: string) => Promise<unknown>
    /** Forget what the user chose in `source`. */
    reset: () => void
  }

  export interface KeyTexts {
    title: string
    replace: string
    remove: string
    importNew: string
    unlock: string
    unlockSaved: string
    unlockHint: string
    unlockPlaceholder: string
    unlockPassphrase: string
    unlockSave: string
    unlockCancel: string
    unlockStorage: string
    passphrase: string
    passphrasePlaceholder: string
    passphraseHint: string
    cancel: string
    submit: string
    none: string
  }
</script>

<script lang="ts">
  import type { Snippet } from 'svelte'
  import { m } from '../paraglide/messages'
  import SettingRow from './SettingRow.svelte'
  import SettingToggle from './SettingToggle.svelte'
  import PasswordInput from './PasswordInput.svelte'
  import { formatError } from './errors'

  let { account, prefix, keys, texts, ready, source, onchanged }: {
    account: KeyAccount
    /** Keeps the element IDs of the panels apart. */
    prefix: string
    keys: KeyCommands
    texts: KeyTexts
    /** Whether there is something to import. */
    ready: boolean
    /** Where the user chooses the key.  Gets whether an import runs. */
    source: Snippet<[boolean]>
    /** After an import or a removal. */
    onchanged?: () => void
  } = $props()

  /** `null` until it is loaded. */
  let status = $state<KeyStatus | null>(null)
  let importing = $state(false)
  /** Cleared after the import and on cancel, so that it doesn't stay in
   *  the page. */
  let passphraseInput = $state('')
  let errorMessage = $state<string | null>(null)
  let busy = $state(false)

  // ── #341 — "Unlock automatically" (per-account passphrase opt-in)
  /** Mirrors the keychain entry with the passphrase:
   *  `true` once the user has opted in, `false` otherwise.  Loaded
   *  on mount and re-fetched
   *  after every enable / disable so the toggle visual reflects
   *  the actual keychain state (not just the user's intent). */
  let unlockEnabled = $state(false)
  /** UI state for the "user flipped the toggle ON, now type a
   *  passphrase to save" inline form.  Distinct from
   *  `unlockEnabled` because we don't flip that to true until the
   *  IPC succeeds — wrong-passphrase saves shouldn't visually
   *  enable a feature that isn't really on. */
  let unlockEnabling = $state(false)
  let unlockPassphrase = $state('')
  let unlockError = $state<string | null>(null)
  let unlockBusy = $state(false)

  async function refreshUnlockStatus(accountId: string) {
    try {
      unlockEnabled = await keys.hasUnlock(accountId)
    } catch (e) {
      // Treat a keychain query error as "off" so a momentary OS
      // hiccup doesn't surface as a misleadingly-on toggle.  The
      // user's next enable attempt will surface the real error.
      console.warn(`${prefix}: reading the saved passphrase failed`, e)
      unlockEnabled = false
    }
  }

  function startEnablingUnlock() {
    unlockPassphrase = ''
    unlockError = null
    unlockEnabling = true
  }

  function cancelEnablingUnlock() {
    unlockPassphrase = ''
    unlockError = null
    unlockEnabling = false
  }

  async function submitEnableUnlock() {
    if (!unlockPassphrase || unlockBusy) return
    unlockBusy = true
    unlockError = null
    try {
      await keys.enableUnlock(account.id, unlockPassphrase)
      unlockPassphrase = ''
      unlockEnabling = false
      await refreshUnlockStatus(account.id)
    } catch (e) {
      const raw = formatError(e) || m.unlock_auto_enable_failed()
      // Strip the typed-enum prefix so wrong-passphrase reads as a
      // clean sentence — same idiom MailView uses for `runDecrypt`.
      unlockError = raw.replace(/^Crypto:\s*/i, '')
    } finally {
      unlockBusy = false
    }
  }

  async function disableUnlock() {
    if (unlockBusy) return
    unlockBusy = true
    unlockError = null
    try {
      await keys.disableUnlock(account.id)
      await refreshUnlockStatus(account.id)
    } catch (e) {
      unlockError = formatError(e) || m.unlock_auto_disable_failed()
    } finally {
      unlockBusy = false
    }
  }

  /** Toggle handler — flips ON opens the inline passphrase entry;
   *  flips OFF immediately drops the keychain entry.  No confirm
   *  dialog on disable because re-enabling is cheap (one typed
   *  passphrase) and a confirm here would add friction to a setting
   *  whose default is OFF anyway. */
  function onUnlockToggle(next: boolean) {
    if (next) {
      startEnablingUnlock()
    } else {
      // Cancel any half-finished enable flow if the user toggles
      // off mid-typing — the inline entry should disappear
      // immediately rather than wait for an unrelated IPC.
      unlockEnabling = false
      unlockPassphrase = ''
      unlockError = null
      void disableUnlock()
    }
  }

  // ── Lifecycle ─────────────────────────────────────────────────
  $effect(() => {
    // Re-fetch status whenever the active account changes.  The
    // outer settings remount the encryption section per
    // expanded row, but this is defensive in case it ever moves
    // to a stable mount.
    void refreshStatus(account.id)
    void refreshUnlockStatus(account.id)
  })

  async function refreshStatus(accountId: string) {
    try {
      status = await keys.status(accountId)
    } catch (e) {
      console.warn(`${prefix}: reading the key status failed`, e)
      status = { present: false, fingerprint: null }
    }
  }

  function startImport() {
    keys.reset()
    passphraseInput = ''
    errorMessage = null
    importing = true
  }

  function cancelImport() {
    keys.reset()
    passphraseInput = ''
    errorMessage = null
    importing = false
  }

  async function submitImport() {
    if (!ready || busy) return
    busy = true
    errorMessage = null
    try {
      await keys.import(account.id, passphraseInput)
      keys.reset()
      passphraseInput = ''
      importing = false
      await refreshStatus(account.id)
      onchanged?.()
    } catch (e) {
      errorMessage = formatError(e)
    } finally {
      busy = false
    }
  }

  async function removeKey() {
    if (busy) return
    // No confirm modal here on purpose — re-importing is cheap
    // (one paste + passphrase) and a confirm dialog every time
    // adds friction to the rare "remove" case.  If users ever
    // delete by mistake, a quick re-paste restores the same
    // fingerprint.
    busy = true
    errorMessage = null
    try {
      await keys.remove(account.id)
      // Removing the key also drops the passphrase in the keychain, so
      // the switch has to be read again.
      await refreshStatus(account.id)
      await refreshUnlockStatus(account.id)
      onchanged?.()
    } catch (e) {
      errorMessage = formatError(e)
    } finally {
      busy = false
    }
  }
</script>

<div data-test="{prefix}-settings">
  <SettingRow label={texts.title} hint={status === null ? '…' : (status.fingerprint ?? texts.none)}>
    {#if status && !importing}
      {#if status.present}
        <button type="button" class="uk-btn sml" disabled={busy} title={texts.replace} onclick={startImport}>{m.settings_replace()}</button>
        <button type="button" class="uk-btn sml dng" disabled={busy} title={texts.remove} onclick={removeKey}>{m.settings_remove()}</button>
      {:else}
        <button type="button" class="uk-btn sml" title={texts.importNew} onclick={startImport}>{m.settings_import()}</button>
      {/if}
    {/if}
  </SettingRow>

  {#if errorMessage && !importing}
    <div class="uk-note err my-2" role="alert"><span class="uk-tx">{errorMessage}</span></div>
  {/if}

  {#if importing}
    <div class="uk-col my-3 gap-3 rounded-xl bg-(--uk-raised) p-4">
      {@render source(busy)}
      <div class="uk-col gap-1.5">
        <label class="uk-lab" for="{prefix}-pw-{account.id}">{texts.passphrase}</label>
        <PasswordInput
          id="{prefix}-pw-{account.id}"
          placeholder={texts.passphrasePlaceholder}
          bind:value={passphraseInput}
          disabled={busy}
        />
        <p class="uk-sm uk-m">{texts.passphraseHint}</p>
      </div>
      {#if errorMessage}
        <div class="uk-note err" role="alert"><span class="uk-tx">{errorMessage}</span></div>
      {/if}
      <div class="uk-r justify-end">
        <button type="button" class="uk-btn sml q" disabled={busy} onclick={cancelImport}>{texts.cancel}</button>
        <button type="button" class="uk-btn sml pri" disabled={busy || !ready} onclick={submitImport}>{texts.submit}</button>
      </div>
    </div>
  {:else if status?.present}
    <!-- #341: off by default.  The passphrase goes into the keychain, so
         that nothing asks for it again. -->
    <SettingToggle
      label={texts.unlock}
      hint={unlockEnabled ? texts.unlockSaved : unlockEnabling ? texts.unlockStorage : texts.unlockHint}
      checked={unlockEnabled || unlockEnabling}
      disabled={unlockBusy}
      onchange={onUnlockToggle}
    />
    {#if unlockEnabling}
      <div class="uk-col my-3 gap-2 rounded-xl bg-(--uk-raised) p-4">
        <div class="uk-r">
          <PasswordInput
            id="{prefix}-unlock-pw-{account.id}"
            class="uk-grow"
            placeholder={texts.unlockPlaceholder}
            ariaLabel={texts.unlockPassphrase}
            bind:value={unlockPassphrase}
            disabled={unlockBusy}
            autofocus
            onkeydown={(e) => {
              if (e.key === 'Enter' && unlockPassphrase) {
                e.preventDefault()
                void submitEnableUnlock()
              }
            }}
          />
          <button type="button" class="uk-btn sml q" disabled={unlockBusy} onclick={cancelEnablingUnlock}>{texts.unlockCancel}</button>
          <button type="button" class="uk-btn sml pri" disabled={unlockBusy || !unlockPassphrase} onclick={submitEnableUnlock}>
            {texts.unlockSave}
          </button>
        </div>
      </div>
    {/if}
    {#if unlockError}
      <div class="uk-note err my-2" role="alert"><span class="uk-tx">{unlockError}</span></div>
    {/if}
  {/if}
</div>
