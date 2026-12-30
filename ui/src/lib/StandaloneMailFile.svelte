<script lang="ts">
  /**
   * StandaloneMailFile — view-only popout for an .eml file (#254).
   *
   * Mounted by main.ts when the URL carries
   * `?view=mailfile&path=...`.  The path points at a local .eml on
   * disk (typically supplied by the OS via "Open with… → Unkai").
   * We hand the path to the `parse_eml_file` Tauri command, which
   * runs the same MIME walker `fetch_message` uses internally and
   * returns the same Email shape.  No IMAP, no cache — just bytes
   * from disk turned into a renderable message.
   *
   * Read-only by design: the file isn't tied to any account or
   * folder, so reply / forward / archive don't have a well-defined
   * destination.  Subject + headers + body, sanitised HTML, that's
   * the entire UI.  Closing the window is the only outbound action.
   */

  import * as api from './api'
  import { getCurrentWindow } from '@tauri-apps/api/window'
  import { sanitizeMailHtml } from './mailHtml'
  import type { LinkSafetySummary } from './linkSafety'
  import LinkSafetyBox from './LinkSafetyBox.svelte'
  import MailBody from './MailBody.svelte'
  import { showsRemoteContent } from './remoteContent'
  import { prepareMail } from './shownMail'
  import { isSenderTrusted } from './trustedSenders'
  import RemoteImagesBanner from './RemoteImagesBanner.svelte'
  import { onMount, onDestroy } from 'svelte'
  import Icon from './Icon.svelte'
  import { applyTheme, installSystemModeListener } from './theme'
  import { formatError } from './errors'
  import { m } from '../paraglide/messages'
  import { buildInlineImageUrls, inlineImageBlob } from './inlineImages'

  interface EmailAttachment {
    filename: string
    content_type: string
    size: number | null
    part_id: number
    content_id?: string | null
  }

  interface ParsedEmail {
    id: string
    account_id: string
    folder: string
    from: string
    to: string[]
    cc: string[]
    subject: string
    body_text: string | null
    body_html: string | null
    date: string
    is_read: boolean
    is_starred: boolean
    has_attachments: boolean
    attachments: EmailAttachment[]
    protection?: string | null
    signature_status?: string | null
  }

  let { path }: { path: string } = $props()

  let email = $state<ParsedEmail | null>(null)
  let loading = $state(true)
  let loadError = $state('')
  let unlistenSystemMode: (() => void) | null = null

  onMount(() => {
    void (async () => {
      try {
        const prefs = await api.settings.getAppSettings()
        autoLoadRemoteImages = prefs.auto_load_remote_images ?? false
        checkLinks = prefs.link_check_enabled ?? true
        applyTheme(prefs.theme_name, prefs.theme_mode)
        unlistenSystemMode = installSystemModeListener(
          prefs.theme_mode,
          prefs.theme_name,
        )
      } catch (e) {
        console.warn('get_app_settings failed in standalone mailfile', e)
      }

      try {
        const parsed = await api.mail.parseEmlFile({ path })
        trustedSender = isSenderTrusted(parsed.from)
        email = parsed
      } catch (e) {
        loadError = formatError(e) || m.mail_file_parse_failed()
      } finally {
        loading = false
      }

      // #471 — inline body images, same treatment as the reading
      // pane.  Runs after the body so a slow image read can't hold
      // up the text, and failures stay a console warning: the
      // message is perfectly readable without its logo.
      try {
        const parts = await api.mail.parseEmlFileInlineImages({ path })
        inlineImageUrls = buildInlineImageUrls(parts, (part) => {
          const url = URL.createObjectURL(inlineImageBlob(part))
          inlineImageObjectUrls.push(url)
          return url
        })
      } catch (e) {
        console.warn('parse_eml_file_inline_images failed', e)
      } finally {
        inlineImagesLoading = false
      }
    })()
  })

  /** #471 — lookup key → object URL for the file's own image parts,
   *  plus the URLs we have to hand back on close. */
  let inlineImageUrls = $state<Record<string, string>>({})
  let inlineImagesLoading = $state(true)
  let inlineImageObjectUrls: string[] = []

  onDestroy(() => {
    unlistenSystemMode?.()
    for (const url of inlineImageObjectUrls) URL.revokeObjectURL(url)
    inlineImageObjectUrls = []
  })

  let autoLoadRemoteImages = $state(false)
  let trustedSender = $state(false)
  /** The user wants to see them. */
  let showImages = $state(false)
  let checkLinks = $state(true)
  let linkSafety = $state<LinkSafetySummary | null>(null)

  // The same rules as in MailView.  A file from disk is a mail like any
  // other: opening it must not tell the sender.
  const cleanBody = $derived(email?.body_html ? sanitizeMailHtml(email.body_html) : '')

  const rendered = $derived(
    prepareMail(cleanBody, {
      showRemote: showsRemoteContent(email ?? {}, {
        asked: showImages,
        allowed: trustedSender || autoLoadRemoteImages,
      }),
      inlineImages: { urls: inlineImageUrls, loading: inlineImagesLoading },
    }),
  )

  function formatFullDate(iso: string): string {
    if (!iso) return ''
    const d = new Date(iso)
    if (Number.isNaN(d.getTime())) return iso
    return d.toLocaleString()
  }

  function closeWindow() {
    void getCurrentWindow().close()
  }

  function onKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault()
      closeWindow()
    }
  }
</script>

<svelte:window onkeydown={onKeydown} />

<svelte:head>
  <title>{email?.subject || 'Unkai Mail'}</title>
</svelte:head>

<div class="flex h-screen flex-col bg-sheet text-ink">
  {#if loading}
    <p class="uk-m m-auto">{m.shell_loading()}</p>
  {:else if loadError}
    <div class="uk-col m-auto max-w-md items-center gap-2 px-6 text-center">
      <span class="text-err"><Icon name="warning" size={32} /></span>
      <h1 class="uk-h2">{m.mail_file_open_failed()}</h1>
      <p class="uk-m wrap-anywhere">{loadError}</p>
      <button type="button" class="uk-btn mt-3" onclick={closeWindow}>{m.mail_file_close()}</button>
    </div>
  {:else if email}
    <header class="uk-col flex-none gap-3 px-6 pt-5 pb-4 shadow-[inset_0_-1px_0_var(--uk-line)]">
      <h1 class="uk-h2 wrap-break-word">{email.subject || m.mail_no_subject()}</h1>
      <dl class="uk-kv grid-cols-[auto_minmax(0,1fr)]! gap-y-1!">
        <dt>{m.mail_header_from()}</dt>
        <dd class="wrap-anywhere">{email.from || m.mail_unknown_sender()}</dd>
        {#if email.to.length > 0}
          <dt>{m.mail_header_to()}</dt>
          <dd class="wrap-anywhere">{email.to.join(', ')}</dd>
        {/if}
        {#if email.cc.length > 0}
          <dt>{m.mail_header_cc()}</dt>
          <dd class="wrap-anywhere">{email.cc.join(', ')}</dd>
        {/if}
        {#if email.date}
          <dt>{m.mail_header_date()}</dt>
          <dd>{formatFullDate(email.date)}</dd>
        {/if}
      </dl>
      {#if email.attachments.length > 0}
        <div class="uk-r flex-wrap gap-1.5!">
          <span class="uk-sm uk-m">{m.mail_attachment_count({ count: email.attachments.length })}</span>
          {#each email.attachments as a}
            <span class="uk-chip"><Icon name="attachment" size={14} />{a.filename || a.content_type}</span>
          {/each}
        </div>
      {/if}
    </header>

    <div class="flex flex-none flex-col items-start gap-2 px-6 py-2 empty:hidden">
      <LinkSafetyBox summary={linkSafety} part="chip" />
      <LinkSafetyBox summary={linkSafety} part="note" />
    </div>

    <section class="min-h-0 flex-1 overflow-auto">
      {#if rendered.html}
        {#if rendered.hadBlocked}
          <div class="px-6 py-2"><RemoteImagesBanner from={email.from} onshow={() => (showImages = true)} /></div>
        {/if}
        <div class="uk-paper m-4 rounded-lg p-6">
          <MailBody
            html={rendered.html}
            urls={rendered.urls}
            {checkLinks}
            bind:summary={linkSafety}
            class="email-html-body email-html-body--white uk-body overflow-x-auto"
          />
        </div>
      {:else if email.body_text}
        <pre class="px-6 py-4 font-[inherit] whitespace-pre-wrap wrap-break-word">{email.body_text}</pre>
      {:else}
        <p class="uk-m px-6 py-4">{m.mail_no_visible_body()}</p>
      {/if}
    </section>
  {/if}
</div>
