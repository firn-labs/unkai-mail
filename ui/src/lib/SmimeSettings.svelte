<!--
  The S/MIME certificate of an account (#338).  The user chooses a `.p12`
  or `.pfx` file, see `PrivateKeySettings` for the rest.
-->
<script lang="ts">
  import { m } from '../paraglide/messages'
  import * as api from './api'
  import { toBase64 } from './bytes'
  import PrivateKeySettings, { type KeyAccount, type KeyCommands } from './PrivateKeySettings.svelte'

  let { account, oncrypto_changed }: {
    account: KeyAccount
    /** Fires after an import or removal, so the parent can reload the
     *  accounts with their `smime_cert_fingerprint`. */
    oncrypto_changed?: () => void
  } = $props()

  /** Only read when it is imported, so the key isn't kept longer than
   *  necessary. */
  let file = $state<File | null>(null)
  let fileInput = $state<HTMLInputElement | null>(null)

  const keys: KeyCommands = {
    status: async (accountId) => {
      const s = await api.crypto.smimeGetAccountCertStatus({ accountId })
      return { present: s.has_cert, fingerprint: s.fingerprint }
    },
    import: async (accountId, passphrase) => {
      if (!file) return
      const pkcs12Base64 = toBase64(new Uint8Array(await file.arrayBuffer()))
      await api.crypto.smimeImportPkcs12({ accountId, pkcs12Base64, passphrase })
    },
    remove: (accountId) => api.crypto.smimeRemovePrivateCert({ accountId }),
    hasUnlock: (accountId) => api.crypto.smimeHasUnlockAutomatically({ accountId }),
    enableUnlock: (accountId, passphrase) =>
      api.crypto.smimeEnableUnlockAutomatically({ accountId, passphrase }),
    disableUnlock: (accountId) => api.crypto.smimeDisableUnlockAutomatically({ accountId }),
    reset: () => (file = null),
  }

  const texts = {
    title: m.smime_section_title(),
    replace: m.smime_replace_button(),
    remove: m.smime_remove_button(),
    importNew: m.smime_import_button(),
    loading: m.smime_status_loading(),
    active: m.smime_active_cert_label(),
    unlock: m.smime_unlock_auto_label(),
    unlockSaved: m.smime_unlock_auto_saved(),
    unlockHint: m.smime_unlock_auto_hint_off(),
    unlockPlaceholder: m.smime_unlock_auto_passphrase_placeholder(),
    unlockPassphrase: m.smime_unlock_auto_passphrase_label(),
    unlockSave: m.smime_unlock_auto_save(),
    unlockCancel: m.smime_unlock_auto_cancel(),
    unlockStorage: m.smime_unlock_auto_storage_hint(),
    passphrase: m.smime_passphrase_label(),
    passphrasePlaceholder: m.smime_passphrase_placeholder(),
    passphraseHint: m.smime_passphrase_hint(),
    cancel: m.smime_import_cancel(),
    submit: m.smime_import_submit(),
    none: m.smime_no_cert_explanation(),
  }
</script>

<PrivateKeySettings
  {account}
  prefix="smime"
  {keys}
  {texts}
  ready={file !== null}
  onchanged={oncrypto_changed}
>
  {#snippet source(busy)}
    <!-- Hidden native picker; the visible button triggers it so the
         control matches the panel's button vocabulary rather than a
         raw browser file input. -->
    <input
      bind:this={fileInput}
      type="file"
      accept=".p12,.pfx,application/x-pkcs12"
      class="hidden"
      onchange={(e) => (file = e.currentTarget.files?.[0] ?? null)}
    />
    <div class="flex items-center gap-2">
      <button
        type="button"
        class="btn btn-sm preset-tonal-surface"
        onclick={() => fileInput?.click()}
        disabled={busy}
      >
        {m.smime_file_choose_button()}
      </button>
      <span class="text-xs text-surface-500 break-all min-w-0 truncate">
        {file?.name ?? m.smime_file_none_selected()}
      </span>
    </div>
  {/snippet}
</PrivateKeySettings>
