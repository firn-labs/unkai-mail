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
  import { prepareLinks } from './links'
  import type { LinkSafetySummary } from './linkSafety'
  import LinkSafetyBox from './LinkSafetyBox.svelte'
  import MailBody from './MailBody.svelte'
  import { blockRemoteContent } from './remoteContent'
  import { isSenderTrusted } from './trustedSenders'
  import RemoteImagesBanner from './RemoteImagesBanner.svelte'
  import { onMount, onDestroy } from 'svelte'
  import Icon from './Icon.svelte'
  import { applyTheme, installSystemModeListener } from './theme'
  import { formatError } from './errors'
  import { m } from '../paraglide/messages'
  import {
    applyInlineImages,
    buildInlineImageUrls,
    inlineImageBlob,
  } from './inlineImages'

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
        showImages = isSenderTrusted(parsed.from)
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
  let showImages = $state(false)
  let checkLinks = $state(true)
  let linkSafety = $state<LinkSafetySummary | null>(null)

  // The same rules as in MailView.  A file from disk is a mail like any
  // other: opening it must not tell the sender.
  const cleanBody = $derived(email?.body_html ? sanitizeMailHtml(email.body_html) : '')

  const rendered = $derived.by(() => {
    if (!cleanBody) return { html: '', hadBlocked: false, urls: [] }
    const doc = new DOMParser().parseFromString(cleanBody, 'text/html')
    const hadBlocked = !showImages && !autoLoadRemoteImages && blockRemoteContent(doc)
    const urls = prepareLinks(doc)
    // #471 — `cid:` sources point at the file's own MIME parts; the
    // webview can't resolve that scheme, so swap in the object URLs
    // built from the bytes we read back off disk.
    applyInlineImages(doc, inlineImageUrls, inlineImagesLoading)
    return { html: doc.body.innerHTML, hadBlocked, urls }
  })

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

<div class="h-screen flex flex-col bg-surface-50 dark:bg-surface-900 text-surface-900 dark:text-surface-100">
  {#if loading}
    <div class="flex-1 flex items-center justify-center text-sm text-surface-500">
      {m.shell_loading()}
    </div>
  {:else if loadError}
    <div class="flex-1 flex items-center justify-center px-6">
      <div class="max-w-md text-center space-y-2">
        <div class="text-error-500"><Icon name="warning" size={32} /></div>
        <div class="text-base font-semibold">{m.mail_file_open_failed()}</div>
        <div class="text-sm text-surface-500 wrap-break-word">{loadError}</div>
        <button type="button" class="btn btn-sm preset-outlined-surface-500 mt-3" onclick={closeWindow}>
          {m.mail_file_close()}
        </button>
      </div>
    </div>
  {:else if email}
    <header class="px-6 pt-5 pb-4 border-b border-surface-300/60 dark:border-surface-700/60">
      <h1 class="text-lg font-semibold leading-snug wrap-break-word">
        {email.subject || m.mail_no_subject()}
      </h1>
      <dl class="mt-3 grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 text-sm">
        <dt class="text-surface-500">{m.mail_header_from()}</dt>
        <dd class="wrap-break-word">{email.from || m.mail_unknown_sender()}</dd>
        {#if email.to.length > 0}
          <dt class="text-surface-500">{m.mail_header_to()}</dt>
          <dd class="wrap-break-word">{email.to.join(', ')}</dd>
        {/if}
        {#if email.cc.length > 0}
          <dt class="text-surface-500">{m.mail_header_cc()}</dt>
          <dd class="wrap-break-word">{email.cc.join(', ')}</dd>
        {/if}
        {#if email.date}
          <dt class="text-surface-500">{m.mail_header_date()}</dt>
          <dd>{formatFullDate(email.date)}</dd>
        {/if}
      </dl>
      {#if email.attachments.length > 0}
        <div class="mt-3 flex flex-wrap items-center gap-2 text-xs text-surface-500">
          <span class="flex items-center gap-1">
            <Icon name="attachment" size={12} />
            {m.mail_attachment_count({ count: email.attachments.length })}
          </span>
          {#each email.attachments as a}
            <span class="px-2 py-0.5 rounded-full bg-surface-200 dark:bg-surface-800 wrap-break-word">
              {a.filename || a.content_type}
            </span>
          {/each}
        </div>
      {/if}
    </header>

    <LinkSafetyBox summary={linkSafety} />

    <section class="flex-1 overflow-auto">
      {#if rendered.html}
        {#if rendered.hadBlocked}
          <RemoteImagesBanner from={email.from} onshow={() => (showImages = true)} />
        {/if}
        <MailBody
          html={rendered.html}
          urls={rendered.urls}
          {checkLinks}
          bind:summary={linkSafety}
          class="email-html-body email-html-body--white"
        />
      {:else if email.body_text}
        <pre class="px-6 py-4 text-sm whitespace-pre-wrap wrap-break-word font-mono">{email.body_text}</pre>
      {:else}
        <div class="px-6 py-4 text-sm text-surface-500 italic">
          {m.mail_no_visible_body()}
        </div>
      {/if}
    </section>
  {/if}
</div>
