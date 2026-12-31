<script lang="ts">
  /**
   * MailAccountSettings — Settings → Mail accounts: name, servers,
   * signature, keys, folder icons and order of every account.
   */

  import * as api from './api'
  import CertFingerprints from './CertFingerprints.svelte'
  import { looksLikeCertError, mergeTrustedCerts, toTrustedCerts } from './certTrust'
  import { probeCertificates, type MailServers } from './probeCertificates'
  import { serverOrigin } from './serverUrl'
  import JmapServerFields from './JmapServerFields.svelte'
  import type { Account, FolderIconRule, ProbedCert } from './api'
  import { accountsStore, changeAccount } from './accountsStore.svelte'
  import Avatar from './Avatar.svelte'
  import EmojiPicker from './EmojiPicker.svelte'
  import Icon from './Icon.svelte'
  import RichTextEditor from './RichTextEditor.svelte'
  import EncryptionSettings from './EncryptionSettings.svelte'
  import SmimeSettings from './SmimeSettings.svelte'
  import SettingRow from './SettingRow.svelte'
  import { htmlToPreview } from './mailHtml'
  import {
    openSignatureEditorInStandaloneWindow,
    SIGNATURE_POPOUT_CLOSED_EVENT,
    SIGNATURE_UPDATED_EVENT,
  } from './standaloneSignatureEditorWindow'
  import PasswordInput from './PasswordInput.svelte'
  import { formatError } from './errors'
  import { m } from '../paraglide/messages'

  interface Props {
    onaddaccount: () => void
    /** An account was removed (#421). */
    onaccountschanged?: () => void
  }
  let { onaddaccount, onaccountschanged }: Props = $props()

  // The shared store, so that a change here shows at once in the
  // sidebar (#534).
  const accounts = $derived(accountsStore.list)
  const loading = $derived(accountsStore.loading)
  let mutationError = $state('')
  const error = $derived(mutationError || accountsStore.error)
  /** In the order of the sidebar (#115). */
  const sorted = $derived(
    [...accounts].sort((a, b) => (a.sort_order ?? 0) - (b.sort_order ?? 0) || a.id.localeCompare(b.id)),
  )

  async function loadAccounts() {
    mutationError = ''
    // A load failure surfaces through `accountsStore.error`.
    await accountsStore.load().catch(() => {})
  }
  $effect(() => {
    void loadAccounts()
  })

  let checkNowBusy = $state(false)
  async function runCheckMailNow() {
    checkNowBusy = true
    try {
      await api.mail.checkMailNow()
    } catch (e) {
      console.warn('check_mail_now failed', e)
    } finally {
      checkNowBusy = false
    }
  }

  /** The picker for the icon of a new rule is open. */
  let pickingRuleIcon = $state(false)
  /** What is open for an account. */
  let dialog = $state<{ kind: 'signature' | 'icons' | 'avatar'; accountId: string } | null>(null)
  const dialogAccount = $derived(accounts.find((a) => a.id === dialog?.accountId))

  function signaturePreview(account: Account): string {
    return htmlToPreview(account.signature ?? '') || m.account_settings_signature_none()
  }

  function iconRulesPreview(account: Account): string {
    const rules = account.folder_icons ?? []
    if (rules.length === 0) return m.account_settings_folder_icons_none()
    return rules.map((r) => `${r.icon} ${r.keyword}`).join(', ')
  }

  function servers(account: Account): MailServers {
    return {
      imap_host: account.imap_host,
      imap_port: account.imap_port,
      smtp_host: account.smtp_host,
      smtp_port: account.smtp_port,
      // Without an address the account uses IMAP.
      use_jmap: !!account.use_jmap && !!account.jmap_url,
      jmap_url: account.jmap_url ?? '',
    }
  }

  function serverNames(account: Account): string {
    if (account.use_jmap && account.jmap_url) return account.jmap_url.replace(/^https:\/\//, '')
    return account.imap_host === account.smtp_host ? account.imap_host : `${account.imap_host}, ${account.smtp_host}`
  }

  async function removeAccount(id: string, email: string) {
    // Simple confirmation — in a real app you might use a modal
    if (!confirm(m.account_settings_remove_confirm({ email }))) return

    try {
      await api.accounts.removeAccount({ id })
      // Refresh the list after removal
      await loadAccounts()
      onaccountschanged?.()
    } catch (e: any) {
      mutationError = formatError(e) || m.account_settings_remove_failed()
    }
  }

  // ── TLS re-trust flow ───────────────────────────────────────
  //
  // The AccountSetup wizard already trusts a self-signed leaf at
  // the moment the account is added, but the trust list is frozen
  // after that. When the user's mail server rotates its cert
  // (Let's-Encrypt-style renewals on a self-signed CA, manual
  // re-issuance, etc.) every IMAP/SMTP connect bombs with
  // "invalid peer certificate: UnknownIssuer" and there's no in-
  // app way to recover — the user's stuck reading nothing.
  //
  // So this asks the servers again and adds what they present, once the
  // user has compared the fingerprints.  The issuers are included, so a
  // renewal by the user's own CA doesn't need this prompt again.


  /** Probed certificates awaiting confirmation. `null` = no flow open. */
  let trustPrompt = $state<{
    account: Account
    servers: ProbedCert[]
  } | null>(null)
  let trustBusy = $state(false)
  let trustError = $state('')

  /** Asks the servers in the open dialog, which may not be saved yet. */
  async function startRetrust(account: Account, draft: MailServers) {
    trustError = ''
    trustBusy = true
    try {
      const servers = await probeCertificates(draft)
      trustPrompt = { account, servers }
    } catch (e: any) {
      trustError = formatError(e) || m.account_settings_cert_probe_failed()
    } finally {
      trustBusy = false
    }
  }

  async function commitRetrust() {
    if (!trustPrompt || trustBusy) return
    trustBusy = true
    trustError = ''
    try {
      const { id, trusted_certs } = trustPrompt.account
      await changeAccount(id, {
        trusted_certs: mergeTrustedCerts(trusted_certs, toTrustedCerts(trustPrompt.servers)),
      })
      trustPrompt = null
      await loadAccounts()
    } catch (e: any) {
      trustError = formatError(e) || m.account_settings_update_failed()
    } finally {
      trustBusy = false
    }
  }

  function cancelRetrust() {
    trustPrompt = null
    trustError = ''
  }

  // ── Signature editing ───────────────────────────────────────
  // The signature lives directly on the `Account` row. Edits are
  // debounced like the app preferences so dragging through a long
  // textarea doesn't write to disk on every keystroke.
  const sigSaveTimers = new Map<string, ReturnType<typeof setTimeout>>()
  const sigSaveStatus = $state<Record<string, '' | 'saving' | 'saved' | 'error'>>({})

  function onSignatureChange(account: Account, next: string) {
    account.signature = next
    sigSaveStatus[account.id] = 'saving'
    const existing = sigSaveTimers.get(account.id)
    if (existing) clearTimeout(existing)
    sigSaveTimers.set(
      account.id,
      setTimeout(async () => {
        try {
          // The Rust `update_account` takes the full Account record;
          // sending the in-place edited copy is fine because we never
          // mutate fields the user can't edit here (host/port/etc).
          await changeAccount(account.id, { signature: next.trim() || null })
          sigSaveStatus[account.id] = 'saved'
          setTimeout(() => {
            if (sigSaveStatus[account.id] === 'saved') sigSaveStatus[account.id] = ''
          }, 1500)
        } catch (e) {
          console.warn('failed to save signature', e)
          sigSaveStatus[account.id] = 'error'
        }
      }, 400),
    )
  }

  // #314 — popped-out signature editor.  Tracks which accounts
  // currently have a popout window open so we can lock the inline
  // editor (the user otherwise sees two live editors fighting over
  // the same `account.signature`).  Keyed by account id; the popout
  // emits `signature-popout-closed` on close, which clears the flag
  // and re-enables the inline editor.
  const sigPopoutOpen = $state<Record<string, boolean>>({})

  function openSignaturePopout(account: Account) {
    dialog = null
    if (sigPopoutOpen[account.id]) return
    sigPopoutOpen[account.id] = true
    void openSignatureEditorInStandaloneWindow({
      accountId: account.id,
      accountLabel:
        account.display_name?.trim() || account.email || account.id,
      initialHtml: account.signature ?? '',
    }).catch((e) => {
      console.warn('openSignatureEditorInStandaloneWindow failed', e)
      // Roll back the lock so the user can retry — keeping it set
      // would leave the inline editor permanently disabled for a
      // window that never actually opened.
      sigPopoutOpen[account.id] = false
    })
  }

  // Listen for save / close events emitted by the popped-out window.
  // Save events keep the inline `account.signature` in sync (so when
  // the user closes the popout the locked editor flashes the final
  // content rather than the stale launch-time snapshot); close events
  // re-enable the inline editor.
  $effect(() => {
    const unlisten: Array<Promise<() => void>> = []

    unlisten.push(
      api.onAppEvent(
        SIGNATURE_UPDATED_EVENT,
        (event) => {
          const acc = accounts.find((a) => a.id === event.payload.accountId)
          if (!acc) return
          acc.signature = event.payload.html.trim() || null
        },
      ),
    )
    unlisten.push(
      api.onAppEvent(SIGNATURE_POPOUT_CLOSED_EVENT, (event) => {
        sigPopoutOpen[event.payload.accountId] = false
      }),
    )

    return () => {
      for (const p of unlisten) {
        void p.then((fn) => fn()).catch(() => {})
      }
    }
  })

  // ── Custom folder icons (Issue #63) ─────────────────────────
  // Each account carries a list of `{keyword, icon}` rules. The
  // sidebar applies them before its built-in icon heuristics. Edits
  // save immediately (no debounce) — the dataset is tiny and each
  // change is the result of an explicit click, not keystroke spam.
  const iconSaveStatus = $state<Record<string, '' | 'saving' | 'saved' | 'error'>>({})
  // svelte-ignore state_referenced_locally
  const iconDrafts = $state<Record<string, { keyword: string; icon: string }>>({})

  /** Make sure every account has a stable draft slot before the
      template tries to `bind:` to it — `bind:` requires a plain
      MemberExpression, so the slot has to exist up-front. Runs as
      an `$effect` so it covers both initial load and any later
      account additions. */
  $effect(() => {
    for (const a of accounts) {
      if (!iconDrafts[a.id]) iconDrafts[a.id] = { keyword: '', icon: '' }
    }
  })

  /** Persist the emoji avatar (#115).  `null` clears it back to
   *  no emoji. */
  async function onEmojiChange(account: Account, next: string | null) {
    account.emoji = next
    try {
      await changeAccount(account.id, { emoji: next })
    } catch (e) {
      console.warn('failed to save account emoji', e)
    }
  }
  // ── Editable server settings ────────────────────────────────
  // Drafts are kept apart from the account, or typing would change the
  // row behind the dialog.
  // The modal renders against this account; null = closed.
  let serverEditAccount = $state<Account | null>(null)
  let serverDrafts = $state<Record<string, MailServers>>({})
  let serverSaveStatus = $state<Record<string, '' | 'saving' | 'saved' | 'error'>>({})
  let passwordDrafts = $state<Record<string, string>>({})
  let serverSaveError = $state('')

  function openServerEdit(account: Account) {
    serverDrafts[account.id] = servers(account)
    serverSaveError = ''
    passwordDrafts[account.id] = ''
    serverSaveStatus[account.id] = ''
    serverEditAccount = account
  }

  function closeServerEdit() {
    serverEditAccount = null
  }

  // One-shot save: persists hosts/ports through `update_account`
  // and, if the password field is non-empty, rotates the keychain
  // entry through `set_account_password`.  An empty password leaves
  // the existing keychain entry untouched, so the modal doubles as
  // "edit servers only" without forcing the user to retype.
  async function saveConnectionSettings(account: Account) {
    const draft = serverDrafts[account.id]
    if (!draft) return
    serverSaveError = ''
    const jmapServer = serverOrigin(draft.jmap_url)
    if (draft.use_jmap ? !jmapServer : !draft.imap_host.trim() || !draft.smtp_host.trim()) {
      if (draft.use_jmap) serverSaveError = m.account_settings_jmap_server_missing()
      serverSaveStatus[account.id] = 'error'
      return
    }
    serverSaveStatus[account.id] = 'saving'
    if (draft.use_jmap && !(await jmapLoginWorks(account, draft, jmapServer ?? ''))) {
      serverSaveStatus[account.id] = 'error'
      return
    }
    try {
      await changeAccount(account.id, {
        imap_host: draft.imap_host.trim(),
        imap_port: draft.imap_port,
        smtp_host: draft.smtp_host.trim(),
        smtp_port: draft.smtp_port,
        use_jmap: draft.use_jmap,
        jmap_url: jmapServer,
      })

      const newPassword = passwordDrafts[account.id] ?? ''
      if (newPassword) {
        await api.accounts.setAccountPassword({ id: account.id, password: newPassword })
        passwordDrafts[account.id] = ''
      }

      serverSaveStatus[account.id] = 'saved'
      setTimeout(() => {
        if (serverSaveStatus[account.id] === 'saved') serverSaveStatus[account.id] = ''
      }, 1500)
    } catch (e) {
      console.warn('failed to save connection settings', e)
      serverSaveStatus[account.id] = 'error'
    }
  }

  /** Try a JMAP login before saving it. Asks about the certificate if that
   *  is the problem. */
  async function jmapLoginWorks(account: Account, draft: MailServers, jmapUrl: string) {
    // The dialog keeps the account as it was when it opened.
    const { trusted_certs } = accounts.find((a) => a.id === account.id) ?? account
    try {
      await api.accounts.testJmapConnection({
        jmapUrl,
        username: account.email,
        password: passwordDrafts[account.id] || null,
        accountId: account.id,
        trustedCerts: trusted_certs ?? null,
      })
      return true
    } catch (e) {
      serverSaveError = formatError(e)
      if (looksLikeCertError(serverSaveError)) void startRetrust(account, draft)
      return false
    }
  }

  /** Persist the sender (person) name (#115). */
  async function onPersonNameChange(account: Account, raw: string) {
    const next = raw.trim() || null
    account.person_name = next
    try {
      await changeAccount(account.id, { person_name: next })
    } catch (e) {
      console.warn('failed to save sender name', e)
    }
  }

  /** Swap places with the next/previous account in the
   *  display-order ranking.  Re-numbers the affected pair so
   *  ties don't accumulate over time, and updates the local
   *  state immediately so the UI reorders without waiting on
   *  the round-trip. */
  async function moveAccount(account: Account, delta: -1 | 1) {
    const next = [...sorted]
    const idx = next.findIndex((a) => a.id === account.id)
    const target = idx + delta
    if (target < 0 || target >= next.length) return
    // Re-rank from 0 so ties accumulated from older saves get
    // cleaned up.  Cheap — typical user has 1-3 accounts.
    ;[next[idx], next[target]] = [next[target], next[idx]]
    for (let i = 0; i < next.length; i++) {
      const a = next[i]
      if ((a.sort_order ?? 0) !== i) {
        a.sort_order = i
        try {
          await changeAccount(a.id, { sort_order: i })
        } catch (e) {
          console.warn('failed to save account sort order', e)
        }
      }
    }
    accountsStore.list = next
  }

  async function persistIcons(account: Account, rules: FolderIconRule[]) {
    iconSaveStatus[account.id] = 'saving'
    account.folder_icons = rules
    try {
      await changeAccount(account.id, { folder_icons: rules })
      iconSaveStatus[account.id] = 'saved'
      setTimeout(() => {
        if (iconSaveStatus[account.id] === 'saved') iconSaveStatus[account.id] = ''
      }, 1500)
    } catch (e) {
      console.warn('failed to save folder icons', e)
      iconSaveStatus[account.id] = 'error'
    }
  }

  function addIconRule(account: Account) {
    const draft = iconDrafts[account.id]
    if (!draft) return
    const keyword = draft.keyword.trim()
    const icon = draft.icon.trim()
    if (!keyword || !icon) return
    const rules = [...(account.folder_icons ?? []), { keyword, icon }]
    iconDrafts[account.id] = { keyword: '', icon: '' }
    void persistIcons(account, rules)
  }

  function removeIconRule(account: Account, idx: number) {
    const rules = (account.folder_icons ?? []).filter((_, i) => i !== idx)
    void persistIcons(account, rules)
  }
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.key !== 'Escape') return
    if (trustPrompt) {
      if (!trustBusy) cancelRetrust()
    } else if (serverEditAccount) closeServerEdit()
    else dialog = null
  }}
/>

{#snippet saveStatus(status: '' | 'saving' | 'saved' | 'error' | undefined)}
  {#if status}
    <span class={['uk-sm', status === 'error' ? 'text-err' : status === 'saved' ? 'text-ok' : 'uk-m']} aria-live="polite">
      {status === 'saving' ? m.signature_status_saving() : status === 'saved' ? m.signature_status_saved() : m.signature_status_error()}
    </span>
  {/if}
{/snippet}

{#if error}
  <div class="uk-note err" role="alert"><span class="uk-tx">{error}</span></div>
{/if}

{#if loading && accounts.length === 0}
  <p class="uk-m">{m.account_settings_loading()}</p>
{:else if accounts.length === 0}
  <p class="uk-m">{m.account_settings_accounts_empty()}</p>
{/if}

{#each sorted as account, i (account.id)}
  <section class="uk-card px-5 pt-1 pb-4">
    <div class="uk-sr">
      {#if account.emoji}
        <span class="uk-av text-lg" style="width: 34px; height: 34px">{account.emoji}</span>
      {:else}
        <Avatar displayName={account.person_name || account.display_name} size={34} />
      {/if}
      <div class="uk-tx">
        <h2 class="mb-0! text-sm!">{account.display_name}</h2>
        <!-- i18n-ignore: names of protocols -->
        <span>{account.email}, {account.use_jmap && account.jmap_url ? 'JMAP' : 'IMAP'}</span>
      </div>
      {#if sorted.length > 1}
        <span class="uk-r gap-0.5!">
          <button
            class="uk-ib t"
            disabled={i === 0}
            title={m.account_settings_move_up()}
            aria-label={m.account_settings_move_up_label()}
            onclick={() => void moveAccount(account, -1)}
          >
            <Icon name="caret-down" size={16} class="rotate-180" />
          </button>
          <button
            class="uk-ib t"
            disabled={i === sorted.length - 1}
            title={m.account_settings_move_down()}
            aria-label={m.account_settings_move_down_label()}
            onclick={() => void moveAccount(account, 1)}
          >
            <Icon name="caret-down" size={16} />
          </button>
        </span>
      {/if}
    </div>
    <SettingRow label={m.account_settings_sender_name()} for="person-{account.id}" hint={m.account_settings_sender_name_hint()}>
      <input
        id="person-{account.id}"
        type="text"
        class="uk-fld w-[220px]!"
        placeholder={account.display_name}
        value={account.person_name ?? ''}
        onchange={(e) => void onPersonNameChange(account, e.currentTarget.value)}
      />
    </SettingRow>
    <SettingRow label={m.account_settings_connection_short()} hint={serverNames(account)}>
      <button class="uk-btn sml" title={m.account_settings_connection_title()} onclick={() => openServerEdit(account)}>
        {m.account_settings_connection_change()}
      </button>
      <button
        class="uk-btn sml"
        disabled={trustBusy}
        title={m.account_settings_cert_fetch_title()}
        onclick={() => void startRetrust(account, servers(account))}
      >
        {m.account_settings_certificate()}
      </button>
    </SettingRow>
    <SettingRow label={m.account_settings_signature()} hint={signaturePreview(account)}>
      <button class="uk-btn sml" onclick={() => (dialog = { kind: 'signature', accountId: account.id })}>
        {m.account_settings_edit()}
      </button>
    </SettingRow>
    <EncryptionSettings account={{ id: account.id }} oncrypto_changed={() => void loadAccounts()} />
    <SmimeSettings account={{ id: account.id }} oncrypto_changed={() => void loadAccounts()} />
    <SettingRow label={m.account_settings_folder_icons()} hint={iconRulesPreview(account)}>
      <button class="uk-btn sml" onclick={() => (dialog = { kind: 'icons', accountId: account.id })}>
        {m.account_settings_folder_icons_rules()}
      </button>
    </SettingRow>
    <SettingRow label={m.account_settings_avatar()} hint={m.account_settings_avatar_hint()}>
      <button class="uk-btn sml" onclick={() => (dialog = { kind: 'avatar', accountId: account.id })}>
        {m.account_settings_change()}
      </button>
    </SettingRow>
    <div class="uk-r pt-2">
      <button class="uk-btn sml dng" title={m.account_settings_remove_label({ email: account.email })} onclick={() => removeAccount(account.id, account.email)}>
        {m.account_settings_remove()}
      </button>
    </div>
  </section>
{/each}

<div class="uk-r flex-wrap">
  <button class="uk-btn sml pri" onclick={onaddaccount}>
    {accounts.length > 0 ? m.account_settings_add_another_account_button() : m.account_settings_add_account_button()}
  </button>
  {#if accounts.length > 0}
    <button class="uk-btn sml" disabled={checkNowBusy} onclick={runCheckMailNow}>
      {#if checkNowBusy}<Icon name="loading" size={16} />{/if}
      {m.account_settings_check_mail_now_button()}
    </button>
  {/if}
</div>

{#if dialog && dialogAccount}
  {const account = $derived(dialogAccount)}
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <div
    class="uk-veil dim"
    role="dialog"
    aria-modal="true"
    aria-labelledby="account-dialog-title"
    tabindex="-1"
    onclick={(e) => {
      if (e.target === e.currentTarget) dialog = null
    }}
  >
    <div class={['uk-dlg', dialog.kind === 'signature' && 'w-[min(720px,100%)]!']}>
      <header class="uk-r">
        <div class="uk-grow uk-col">
          <h2 class="uk-h2 mb-0!" id="account-dialog-title">
            {dialog.kind === 'signature'
              ? m.account_settings_signature()
              : dialog.kind === 'icons'
                ? m.account_settings_folder_icons()
                : m.account_settings_avatar()}
          </h2>
          <p class="uk-sm uk-m">{account.display_name}</p>
        </div>
        {#if dialog.kind === 'signature'}
          {@render saveStatus(sigSaveStatus[account.id])}
          <button
            class="uk-ib"
            disabled={sigPopoutOpen[account.id]}
            title={m.signature_popout_button_title()}
            aria-label={m.signature_popout_button_aria()}
            onclick={() => openSignaturePopout(account)}
          >
            <Icon name="full-screen" size={18} />
          </button>
        {:else if dialog.kind === 'icons'}
          {@render saveStatus(iconSaveStatus[account.id])}
        {/if}
      </header>

      {#if dialog.kind === 'signature'}
        <!-- #314: two editors must not write the same signature. -->
        {#if sigPopoutOpen[account.id]}
          <p class="uk-empty">{m.signature_popout_locked_banner()}</p>
        {:else}
          <!-- The editor scrolls inside, so it needs a height. -->
          <div class="uk-card flex h-80 flex-col">
            <RichTextEditor
              content={account.signature ?? ''}
              placeholder={m.signature_popout_placeholder()}
              onchange={(html) => onSignatureChange(account, html)}
            />
          </div>
        {/if}
      {:else if dialog.kind === 'icons'}
        <p class="uk-s2">{m.account_settings_folder_icons_hint()}</p>
        {#if (account.folder_icons ?? []).length > 0}
          <ul class="uk-col">
            {#each account.folder_icons ?? [] as rule, i (`${rule.keyword}:${i}`)}
              <li class="uk-r min-h-10">
                <span class="w-6 text-center text-lg">{rule.icon}</span>
                <span class="uk-m">{m.account_settings_folder_icons_contains()}</span>
                <span class="uk-grow uk-el">{rule.keyword}</span>
                <button
                  class="uk-ib t d"
                  title={m.account_settings_folder_icons_remove()}
                  aria-label={m.account_settings_folder_icons_remove()}
                  onclick={() => removeIconRule(account, i)}
                >
                  <Icon name="trash" size={16} />
                </button>
              </li>
            {/each}
          </ul>
        {/if}
        {#if iconDrafts[account.id]}
          <div class="uk-r">
            <button
              type="button"
              class="uk-fld w-12! justify-center! p-0! text-center text-lg"
              aria-label={m.account_settings_folder_icons_icon()}
              aria-expanded={pickingRuleIcon}
              onclick={() => (pickingRuleIcon = !pickingRuleIcon)}
            >
              {iconDrafts[account.id].icon || '+'}
            </button>
            <input
              type="text"
              class="uk-fld"
              placeholder={m.account_settings_folder_icons_placeholder()}
              aria-label={m.account_settings_folder_icons_keyword()}
              bind:value={iconDrafts[account.id].keyword}
              onkeydown={(e) => e.key === 'Enter' && addIconRule(account)}
            />
            <button
              class="uk-btn flex-none"
              disabled={!iconDrafts[account.id].icon.trim() || !iconDrafts[account.id].keyword.trim()}
              onclick={() => addIconRule(account)}
            >
              {m.account_settings_folder_icon_rule_add_button()}
            </button>
          </div>
          {#if pickingRuleIcon}
            <EmojiPicker
              value={iconDrafts[account.id].icon || null}
              widthClass="w-full"
              allowClear={false}
              onclose={() => (pickingRuleIcon = false)}
              onpick={(emoji) => {
                iconDrafts[account.id].icon = emoji ?? ''
                pickingRuleIcon = false
              }}
            />
          {/if}
        {/if}
      {:else}
        <EmojiPicker
          value={account.emoji ?? null}
          widthClass="w-full"
          onpick={(emoji) => {
            dialog = null
            void onEmojiChange(account, emoji)
          }}
        />
      {/if}
      <div class="uk-r justify-end">
        <button class="uk-btn" onclick={() => (dialog = null)}>{m.signature_popout_done()}</button>
      </div>
    </div>
  </div>
{/if}

{#if serverEditAccount}
  {const acc = $derived(serverEditAccount)}
  {const draft = $derived(serverDrafts[acc.id])}
  {const status = $derived(serverSaveStatus[acc.id])}
  <div
    class="uk-veil dim"
    role="dialog"
    aria-modal="true"
    aria-labelledby="connection-title"
    tabindex="-1"
    onmousedown={(e) => {
      if (e.target === e.currentTarget) closeServerEdit()
    }}
  >
    <div class="uk-dlg w-[min(520px,100%)]!">
      <header class="uk-r">
        <div class="uk-grow uk-col">
          <h2 class="uk-h2 mb-0!" id="connection-title">{m.account_settings_connection()}</h2>
          <p class="uk-sm uk-m">{acc.email}</p>
        </div>
        {@render saveStatus(status)}
      </header>
      <JmapServerFields bind:useJmap={draft.use_jmap} bind:url={draft.jmap_url} email={acc.email} mailHost={draft.imap_host} />
      {#if !draft.use_jmap}
        <div class="grid grid-cols-[minmax(0,1fr)_96px] gap-3">
          <label class="uk-col gap-1.5">
            <span class="uk-lab">{m.account_setup_imap_server_label()}</span>
            <input type="text" class="uk-fld" bind:value={draft.imap_host} />
          </label>
          <label class="uk-col gap-1.5">
            <span class="uk-lab">{m.account_setup_port_label()}</span>
            <input type="number" class="uk-fld" bind:value={draft.imap_port} />
          </label>
          <label class="uk-col gap-1.5">
            <span class="uk-lab">{m.account_setup_smtp_server_label()}</span>
            <input type="text" class="uk-fld" bind:value={draft.smtp_host} />
          </label>
          <label class="uk-col gap-1.5">
            <span class="uk-lab">{m.account_setup_port_label()}</span>
            <input type="number" class="uk-fld" bind:value={draft.smtp_port} />
          </label>
        </div>
      {/if}
      <label class="uk-col gap-1.5">
        <span class="uk-lab">{m.account_setup_password_label()}</span>
        <PasswordInput
          autocomplete="new-password"
          placeholder={m.account_settings_password_placeholder()}
          bind:value={passwordDrafts[acc.id]}
        />
        <span class="uk-sm uk-m">
          {m.account_settings_password_hint()}
          {#if draft.use_jmap}{m.account_setup_jmap_token_hint()}{/if}
        </span>
      </label>
      {#if serverSaveError}
        <div class="uk-note err" role="alert"><span class="uk-tx">{serverSaveError}</span></div>
      {/if}
      <div class="uk-r">
        <button
          class="uk-btn q"
          disabled={trustBusy}
          title={m.account_settings_cert_fetch_title()}
          onclick={() => void startRetrust(acc, draft)}
        >
          <Icon name={trustBusy ? 'loading' : 'lock'} size={18} />
          {m.account_settings_cert_fetch()}
        </button>
        <span class="uk-grow"></span>
        <button class="uk-btn q" onclick={closeServerEdit}>{m.account_settings_close()}</button>
        <button class="uk-btn pri" disabled={status === 'saving'} onclick={() => void saveConnectionSettings(acc)}>
          {m.account_settings_save()}
        </button>
      </div>
    </div>
  </div>
{/if}

<!-- Also when the servers could not be asked, which has no certificates
     to show. -->
{#if trustPrompt || trustError}
  <div
    class="uk-veil dim"
    role="dialog"
    aria-modal="true"
    aria-labelledby="trust-title"
    tabindex="-1"
    onmousedown={(e) => {
      if (e.target === e.currentTarget && !trustBusy) cancelRetrust()
    }}
  >
    <div class="uk-dlg w-[min(560px,100%)]!">
      <div class="uk-col gap-0.5">
        <h2 class="uk-h2 mb-0!" id="trust-title">{m.account_settings_cert_title()}</h2>
        {#if trustPrompt}<p class="uk-sm uk-m">{trustPrompt.account.email}</p>{/if}
      </div>
      {#if trustPrompt}
        <p class="uk-s2">{m.account_settings_cert_explainer()}</p>
        <CertFingerprints servers={trustPrompt.servers} />
      {/if}
      {#if trustError}
        <div class="uk-note err" role="alert"><span class="uk-tx">{trustError}</span></div>
      {/if}
      <div class="uk-r justify-end">
        <button class="uk-btn q" disabled={trustBusy} onclick={cancelRetrust}>{m.account_setup_cert_button_cancel()}</button>
        {#if trustPrompt}
          <button class="uk-btn pri" disabled={trustBusy} onclick={() => void commitRetrust()}>
            {trustBusy ? m.account_settings_cert_trusting() : m.account_settings_cert_trust()}
          </button>
        {/if}
      </div>
    </div>
  </div>
{/if}
