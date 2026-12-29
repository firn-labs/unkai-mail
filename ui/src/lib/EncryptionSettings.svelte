<!--
  The OpenPGP key of an account (#57).  The user pastes an armored
  private key, see `PrivateKeySettings` for the rest.
-->
<script lang="ts">
  import { m } from '../paraglide/messages'
  import * as api from './api'
  import PrivateKeySettings, { type KeyAccount, type KeyCommands } from './PrivateKeySettings.svelte'

  let { account, oncrypto_changed }: {
    account: KeyAccount
    /** Fires after an import or removal, so the parent can reload the
     *  accounts with their `pgp_key_fingerprint`. */
    oncrypto_changed?: () => void
  } = $props()

  let armoredKey = $state('')

  const keys: KeyCommands = {
    status: async (accountId) => {
      const s = await api.crypto.pgpGetAccountKeyStatus({ accountId })
      // Groups of four, like GnuPG shows them.
      const fingerprint = s.fingerprint?.match(/.{1,4}/g)?.join(' ') ?? null
      return { present: s.has_key, fingerprint }
    },
    import: (accountId, passphrase) =>
      api.crypto.pgpImportPrivateKey({ accountId, armoredKey, passphrase }),
    remove: (accountId) => api.crypto.pgpRemovePrivateKey({ accountId }),
    hasUnlock: (accountId) => api.crypto.pgpHasUnlockAutomatically({ accountId }),
    enableUnlock: (accountId, passphrase) =>
      api.crypto.pgpEnableUnlockAutomatically({ accountId, passphrase }),
    disableUnlock: (accountId) => api.crypto.pgpDisableUnlockAutomatically({ accountId }),
    reset: () => (armoredKey = ''),
  }

  const texts = {
    title: m.encryption_section_title(),
    replace: m.encryption_replace_button(),
    remove: m.encryption_remove_button(),
    importNew: m.encryption_import_button(),
    loading: m.encryption_status_loading(),
    active: m.encryption_active_key_label(),
    unlock: m.encryption_unlock_auto_label(),
    unlockSaved: m.encryption_unlock_auto_saved(),
    unlockHint: m.encryption_unlock_auto_hint_off(),
    unlockPlaceholder: m.encryption_unlock_auto_passphrase_placeholder(),
    unlockPassphrase: m.encryption_unlock_auto_passphrase_label(),
    unlockSave: m.encryption_unlock_auto_save(),
    unlockCancel: m.encryption_unlock_auto_cancel(),
    unlockStorage: m.encryption_unlock_auto_storage_hint(),
    passphrase: m.encryption_passphrase_label(),
    passphrasePlaceholder: m.encryption_passphrase_placeholder(),
    passphraseHint: m.encryption_passphrase_hint(),
    cancel: m.encryption_import_cancel(),
    submit: m.encryption_import_submit(),
    none: m.encryption_no_key_explanation(),
  }
</script>

<PrivateKeySettings
  {account}
  prefix="pgp"
  {keys}
  {texts}
  ready={armoredKey.trim() !== ''}
  onchanged={oncrypto_changed}
>
  {#snippet source(busy)}
    <label class="block text-xs text-surface-500" for="pgp-paste-{account.id}">
      {m.encryption_paste_label()}
    </label>
    <textarea
      id="pgp-paste-{account.id}"
      class="textarea font-mono text-xs"
      rows="6"
      placeholder="-----BEGIN PGP PRIVATE KEY BLOCK-----"
      bind:value={armoredKey}
      disabled={busy}
    ></textarea>
  {/snippet}
</PrivateKeySettings>
