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
    loading: string
    active: string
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
  import Toggle from './Toggle.svelte'
  import PasswordInput from './PasswordInput.svelte'
  import Icon from './Icon.svelte'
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
    // outer AccountSettings remounts the encryption section per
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

<div
  class="mt-4 pt-4 border-t border-surface-200 dark:border-surface-700"
  data-test="{prefix}-settings"
>
  <!-- Title row doubles as the per-key action surface: Replace
       (compose / edit) and Remove (trash, red on hover) sit
       inline with the section header on the right when a key
       exists; the no-key state shows a single primary Import
       CTA (upload) in the same slot.  Both are hidden while the
       import form is open — that form carries its own
       Cancel / Import footer. -->
  <div class="flex items-center justify-between mb-2">
    <span class="text-sm font-medium">{texts.title}</span>
    {#if status?.present && !importing}
      <div class="flex gap-2">
        <button
          type="button"
          class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center"
          onclick={startImport}
          disabled={busy}
          title={texts.replace}
          aria-label={texts.replace}
        >
          <Icon name="compose" size={14} />
        </button>
        <button
          type="button"
          class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center hover:bg-error-500/15 hover:text-error-500 hover:border-error-500/40"
          onclick={removeKey}
          disabled={busy}
          title={texts.remove}
          aria-label={texts.remove}
        >
          <Icon name="trash" size={14} />
        </button>
      </div>
    {:else if status !== null && !importing}
      <button
        type="button"
        class="btn btn-sm preset-filled-primary-500 inline-flex items-center justify-center"
        onclick={startImport}
        title={texts.importNew}
        aria-label={texts.importNew}
      >
        <Icon name="upload" size={14} />
      </button>
    {/if}
  </div>

  {#if status === null}
    <div class="text-xs text-surface-400">{texts.loading}</div>
  {:else if status.present && !importing}
    <!-- Key present: fingerprint + remove. -->
    <div class="space-y-2">
      <div class="text-xs text-surface-500">
        {texts.active}
      </div>
      <div class="font-mono text-xs break-all p-2 rounded-lg bg-surface-100 dark:bg-surface-800">
        {status.fingerprint ?? '—'}
      </div>
      <!-- #341 — Per-account "Unlock automatically" opt-in.  Sits
           below the key fingerprint because it's only meaningful
           when a key is imported.  Off by default; flipping it on
           drops a passphrase into the OS keychain so Compose,
           MailView, Reply/Forward, and the receive path all
           auto-supply it without re-prompting.

           Layout matches SecuritySettings' toggle-row shape: the
           toggle sits left, then a flex-1 column holds the label,
           the saved badge / off-state hint, AND the enable form.
           Putting the form inside the same column keeps the
           input + Save/Cancel aligned with the label text rather
           than the toggle-button itself — the form reads as
           sub-settings of the toggle they belong to. -->
      <div class="mt-3 pt-3 border-t border-surface-200 dark:border-surface-700">
        <div class="flex items-start gap-3">
          <Toggle
            checked={unlockEnabled || unlockEnabling}
            disabled={unlockBusy}
            onchange={onUnlockToggle}
            label={texts.unlock}
            class="mt-0.5"
          />
          <div class="flex-1 min-w-0">
            <p class="text-sm font-medium leading-tight">
              {texts.unlock}
            </p>
            {#if unlockEnabled}
              <!-- Saved-state badge: explicit visual confirmation
                   that the passphrase is on file in the keychain,
                   so the user doesn't have to infer it from the
                   toggle position alone. -->
              <div
                class="inline-flex items-center gap-1 mt-1 text-xs text-success-500"
                aria-live="polite"
              >
                <Icon name="success" size={14} />
                <span>{texts.unlockSaved}</span>
              </div>
            {:else}
              <p class="text-xs text-surface-500 mt-1 leading-snug">
                {texts.unlockHint}
              </p>
            {/if}

            {#if unlockEnabling}
              <div class="mt-3 space-y-2">
                <!-- No standalone "Passphrase" label: the placeholder
                     ("Passphrase for your PGP key") doubles as the
                     prompt while keeping the form compact.  Visible
                     input border carries the "type here" signal. -->
                <PasswordInput
                  id="{prefix}-unlock-pw-{account.id}"
                  class="flex-1"
                  inputClass="text-sm px-2 py-1 rounded-lg"
                  placeholder={texts.unlockPlaceholder}
                  ariaLabel={texts.unlockPassphrase}
                  bind:value={unlockPassphrase}
                  disabled={unlockBusy}
                  onkeydown={(e) => {
                    if (e.key === 'Enter' && unlockPassphrase) {
                      e.preventDefault()
                      void submitEnableUnlock()
                    }
                  }}
                />
                {#if unlockError}
                  <div class="text-xs text-error-500">{unlockError}</div>
                {/if}
                <div class="flex gap-2">
                  <button
                    type="button"
                    class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center"
                    onclick={submitEnableUnlock}
                    disabled={unlockBusy || !unlockPassphrase}
                    title={texts.unlockSave}
                    aria-label={texts.unlockSave}
                  >
                    <Icon name="save-draft" size={14} />
                  </button>
                  <button
                    type="button"
                    class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center"
                    onclick={cancelEnablingUnlock}
                    disabled={unlockBusy}
                    title={texts.unlockCancel}
                    aria-label={texts.unlockCancel}
                  >
                    <Icon name="close" size={14} />
                  </button>
                </div>
                <p class="text-xs text-surface-400">
                  {texts.unlockStorage}
                </p>
              </div>
            {/if}
          </div>
        </div>
      </div>
    </div>
  {:else if importing}
    <div class="space-y-2">
      {@render source(busy)}
      <label class="block text-xs text-surface-500" for="{prefix}-pw-{account.id}">
        {texts.passphrase}
      </label>
      <PasswordInput
        id="{prefix}-pw-{account.id}"
        inputClass="text-xs border-2 border-surface-400 dark:border-surface-500 focus:border-primary-500 dark:focus:border-primary-500"
        placeholder={texts.passphrasePlaceholder}
        bind:value={passphraseInput}
        disabled={busy}
      />
      {#if errorMessage}
        <div class="text-xs text-error-500">{errorMessage}</div>
      {/if}
      <div class="flex justify-end gap-2">
        <button
          type="button"
          class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center gap-1.5"
          onclick={cancelImport}
          disabled={busy}
        >
          <Icon name="close" size={14} />
          {texts.cancel}
        </button>
        <button
          type="button"
          class="btn btn-sm preset-filled-primary-500 inline-flex items-center justify-center gap-1.5"
          onclick={submitImport}
          disabled={busy || !ready}
        >
          <Icon name={busy ? 'loading' : 'upload'} size={14} />
          {texts.submit}
        </button>
      </div>
      <div class="text-xs text-surface-400">
        {texts.passphraseHint}
      </div>
    </div>
  {:else}
    <!-- No key: explanation only — the Import CTA lives in the
         title row above. -->
    <div class="space-y-2">
      <div class="text-xs text-surface-500">
        {texts.none}
      </div>
    </div>
  {/if}
</div>
