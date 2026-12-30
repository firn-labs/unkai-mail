<script lang="ts">
  /**
   * OutboxCard — one mail that waits to be sent (#276): what it is, why it
   * is still here, and what can be done about it.
   *
   * It is the user's own mail, but the quote in it was written by someone
   * else, so it is sanitised and its remote images are blocked like any
   * other.
   */

  import * as api from './api'
  import { sanitizeMailHtml } from './mailHtml'
  import { showsRemoteContent } from './remoteContent'
  import { prepareMail } from './shownMail'
  import MailBody from './MailBody.svelte'
  import RemoteImagesBanner from './RemoteImagesBanner.svelte'
  import Icon from './Icon.svelte'
  import PasswordInput from './PasswordInput.svelte'
  import { m } from '../paraglide/messages'
  import { getLocale } from '../paraglide/runtime'
  import { parseFromHeader, senderLabel } from './fromHeader'
  import type { OutboxRowDto } from './OutboxList.svelte'

  interface Props {
    row: OutboxRowDto
    /** The setting of the same name. */
    autoLoadRemoteImages?: boolean
    linkCheckEnabled?: boolean
    /** Re-open this queued message in Compose for editing.  Same
     *  callback shape OutboxList used to forward; App.svelte
     *  deserialises the row's `OutgoingEmail`, opens Compose
     *  with `outboxSource: { id }` set so a successful send
     *  replaces the queued copy. */
    onedit: (row: OutboxRowDto) => void
    /** Name of the account, in the unified view. */
    accountName?: string
  }
  let { row, autoLoadRemoteImages = false, linkCheckEnabled = true, onedit, accountName = '' }: Props = $props()

  /** True while a retry / delete invoke is in flight against
   *  this row.  Disables both buttons so a user with a slow
   *  network can't kick off a flurry of duplicate retries.  */
  let busy = $state(false)
  let actionError = $state('')

  // An encrypted mail that failed needs the passphrase for the next try
  // (#341).  It is only passed on with the call, never stored.
  let passphraseInput = $state('')
  let passphraseError = $state('')
  let autoUnlock = $state(false)

  /** Auto-unlock fast path (#341, #355).  When the account this
   *  row belongs to has the per-account "Unlock automatically"
   *  toggle on, the backend's send pipeline resolves the
   *  passphrase from the OS keychain — no prompt needed.  We
   *  pre-check the toggle, and if it's on we just submit an empty
   *  passphrase to the awaiting retry command and let the backend
   *  precedence (caller -> keychain) handle the rest.  The check
   *  is per-row (the user may have a mix of opted-in and opted-out
   *  accounts), so we re-fetch on every retry click rather than
   *  caching the answer.  Falls back to the prompt path on any
   *  IPC error rather than blocking the user. */
  async function accountHasAutoUnlock(): Promise<boolean> {
    try {
      return await api.crypto.pgpHasUnlockAutomatically({
        accountId: row.accountId,
      })
    } catch (e) {
      console.warn('pgp_has_unlock_automatically lookup failed', e)
      return false
    }
  }

  async function retry() {
    if (busy) return
    if (pgpActive && row.lastError) {
      // The backend takes it from the keychain if it may.
      if (autoUnlock || passphraseInput) await submitWithPassphrase(autoUnlock ? '' : passphraseInput)
      return
    }
    busy = true
    actionError = ''
    try {
      await api.compose.retryOutboxEntry({ id: row.id })
    } catch (e) {
      actionError = `${e}`
    } finally {
      busy = false
    }
  }

  /** Waits for the answer, unlike a plain retry.  On success the row is
   *  gone from the outbox, and this card with it. */
  async function submitWithPassphrase(passphrase: string) {
    busy = true
    actionError = ''
    passphraseError = ''
    try {
      await api.compose.retryOutboxEntryWithPassphrase({
        id: row.id,
        pgpPassphrase: passphrase,
      })
      // Successful drain — clear the typed value and let the
      // outbox-updated event collapse the surface around us.
      passphraseInput = ''
    } catch (e) {
      // Stay on the panel so the user can re-type without
      // re-finding it.  We surface the raw error string —
      // "Crypto error: …" for a wrong passphrase, "Network
      // error: …" for transport, etc. — so the user can tell a
      // typo from a server problem.
      passphraseError = `${e}`
    } finally {
      busy = false
    }
  }

  async function discard() {
    // Cheap confirm — Outbox deletion drops the user's mail
    // before SMTP, so a misclick is destructive.
    const subject = row.subject || m.outbox_no_subject()
    if (!confirm(m.outbox_confirm_discard({ subject }))) {
      return
    }
    if (busy) return
    busy = true
    actionError = ''
    try {
      await api.compose.deleteOutboxEntry({ id: row.id })
    } catch (e) {
      actionError = `${e}`
    } finally {
      busy = false
    }
  }

  function edit() {
    onedit(row)
  }

  /** Parsed `OutgoingEmail` (the JSON-serialised one stored in
   *  the outbox table).  We re-deserialise on every row change
   *  so a `Retry now` that bumps `attempt_count` triggers a
   *  fresh paint of the same content.  Cheap — JSON.parse on a
   *  few KB. */
  interface ParsedOutgoing {
    from: string
    to: string[]
    cc: string[]
    bcc: string[]
    reply_to: string | null
    subject: string
    body_text: string | null
    body_html: string | null
    attachments: Array<{ filename: string; content_type: string }>
    /** Outgoing `OutgoingEmail.encryption_mode` (#57).  `"pgp"`
     *  means the row asked for PGP/MIME encryption; anything else
     *  (`null`, `"none"`) is plaintext from the encryption side. */
    encryption_mode?: string | null
    /** Outgoing `OutgoingEmail.signing_enabled` (#341 Part 7).
     *  `true` for the sign-only path which also needs the private
     *  key unlocked — same passphrase precedence as encryption. */
    signing_enabled?: boolean
  }

  let parsed = $derived.by<ParsedOutgoing | null>(() => {
    try {
      return JSON.parse(row.outgoingJson) as ParsedOutgoing
    } catch {
      return null
    }
  })

  let showImages = $state(false)

  // Our own mail, but the quote in it can track us.
  const cleanBody = $derived(parsed?.body_html ? sanitizeMailHtml(parsed.body_html) : '')
  const isEncrypted = $derived(['pgp', 'smime'].includes(parsed?.encryption_mode ?? ''))
  const rendered = $derived(
    prepareMail(cleanBody, {
      showRemote: showsRemoteContent(
        { protection: isEncrypted ? 'encrypted' : null },
        { asked: showImages, allowed: autoLoadRemoteImages },
      ),
    }),
  )

  /** True when this queued message will exercise the PGP private
   *  key on send — either full `multipart/encrypted` (encryption
   *  mode "pgp") or sign-only (#341 Part 7).  Both paths need the
   *  same passphrase prompt UX on a failed retry; plaintext rows
   *  fall back to the standard fire-and-forget Retry. */
  let pgpActive = $derived(
    parsed
      ? ['pgp', 'smime-sign'].includes(parsed.encryption_mode ?? '') ||
          parsed.signing_enabled === true
      : false,
  )

  const asksPassphrase = $derived(pgpActive && !!row.lastError && !autoUnlock)
  $effect(() => {
    if (pgpActive && row.lastError) void accountHasAutoUnlock().then((on) => (autoUnlock = on))
  })

  function formatTimestamp(unixSec: number): string {
    return new Date(unixSec * 1000).toLocaleString(getLocale(), { dateStyle: 'medium', timeStyle: 'short' })
  }

  const names = (list: string[]) => list.map((a) => senderLabel(parseFromHeader(a)) || a).join(', ')
</script>

<article class="uk-card uk-col gap-3.5 p-5">
  {#if !parsed}
    <p class="uk-s2">{m.outbox_view_unreadable()}</p>
  {:else}
    <div class="uk-r items-start!">
      <div class="uk-grow uk-col gap-1">
        <h3 class="text-base font-semibold leading-[22px] wrap-anywhere">{parsed.subject || m.outbox_no_subject()}</h3>
        <p class="uk-s2" title={[...parsed.to, ...parsed.cc, ...parsed.bcc].join(', ')}>
          {m.mail_view_to({ names: names([...parsed.to, ...parsed.cc, ...parsed.bcc]) || m.outbox_no_recipients() })}
        </p>
      </div>
      {#if isEncrypted}
        <span class="uk-chip acc"><Icon name="encrypted" size={14} />{m.compose_crypto_encrypt_active()}</span>
      {/if}
    </div>
    <dl class="uk-kv">
      {#if accountName}
        <dt>{m.outbox_view_label_from()}</dt>
        <dd>{accountName}</dd>
      {/if}
      <dt>{m.outbox_view_label_queued_at()}</dt>
      <dd>{formatTimestamp(row.queuedAt)}</dd>
      {#if row.attemptCount > 0}
        <dt>{m.outbox_view_label_attempts()}</dt>
        <dd>{row.attemptCount}</dd>
      {/if}
      {#if row.lastError}
        <dt>{m.outbox_label_last_error()}</dt>
        <dd>{row.lastError}</dd>
      {/if}
      {#if parsed.attachments?.length}
        <dt>{m.search_filter_attachment()}</dt>
        <dd>{parsed.attachments.map((a) => a.filename || a.content_type).join(', ')}</dd>
      {/if}
    </dl>

    <form
      class="uk-r flex-wrap"
      onsubmit={(e) => {
        e.preventDefault()
        void retry()
      }}
    >
      {#if asksPassphrase}
        <PasswordInput
          class="min-w-[200px] flex-1"
          inputClass="uk-fld"
          placeholder={m.outbox_passphrase_input_placeholder()}
          bind:value={passphraseInput}
          disabled={busy}
        />
      {/if}
      <button class="uk-btn pri" disabled={busy || (asksPassphrase && !passphraseInput)} title={m.outbox_button_retry_title()}>
        {#if busy}<Icon name="loading" size={16} />{/if}
        {m.outbox_button_retry()}
      </button>
      <button type="button" class="uk-btn" title={m.outbox_button_edit_title()} onclick={edit}>{m.outbox_button_edit()}</button>
      <button type="button" class="uk-btn q dng" disabled={busy} title={m.outbox_button_delete_title()} onclick={() => void discard()}>
        {m.outbox_button_delete()}
      </button>
    </form>
    {#if passphraseError || actionError}
      <p class="uk-sm text-err wrap-anywhere" role="alert">{passphraseError || actionError}</p>
    {/if}

    <details>
      <summary class="uk-sm uk-m cursor-pointer">{m.outbox_view_show_text()}</summary>
      <div class="uk-paper mt-3 rounded-lg p-4 shadow-[inset_0_0_0_1px_var(--uk-line)]">
        {#if rendered.html}
          {#if rendered.hadBlocked}
            <div class="pb-3"><RemoteImagesBanner onshow={() => (showImages = true)} /></div>
          {/if}
          <MailBody
            html={rendered.html}
            urls={rendered.urls}
            checkLinks={linkCheckEnabled}
            class="email-html-body email-html-body--white uk-body overflow-x-auto"
          />
        {:else if parsed.body_text}
          <pre class="whitespace-pre-wrap font-sans wrap-anywhere">{parsed.body_text}</pre>
        {:else}
          <p class="uk-m">{m.outbox_view_empty_body()}</p>
        {/if}
      </div>
    </details>
  {/if}
</article>
