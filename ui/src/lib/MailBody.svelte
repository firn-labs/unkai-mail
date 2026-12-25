<script lang="ts">
  /**
   * MailBody: shows the HTML of a mail and handles clicks in it.  Used
   * wherever a mail is on screen: the reader, opened files and the outbox.
   *
   * The caller sanitises the HTML, hides remote images and runs
   * `prepareLinks`.  This component keeps the mail inside of its box,
   * checks the links against the URLhaus list (#165) and opens them
   * outside of the app.
   */
  import * as api from './api'
  import type { LinkVerdict } from './api'
  import Icon from './Icon.svelte'
  import { m } from '../paraglide/messages'
  import { followsLink, hasScheme, linkAt, linkTarget, openOutside, webAddress } from './links'
  import { summarizeLinkVerdicts, type LinkSafetySummary } from './linkSafety'

  interface Props {
    html: string
    /** The web addresses in `html`, from `prepareLinks`. */
    urls: string[]
    /** The "check links" setting. */
    checkLinks?: boolean
    class?: string
    /** What the check says about the mail as a whole. */
    summary?: LinkSafetySummary | null
    /** The user clicked an attachment that the text mentions. */
    onattachment?: (ref: { cid: string; filename: string }) => void
    /** Offered when the user clicks a dangerous link. */
    ondeletemail?: () => void
  }
  let {
    html,
    urls,
    checkLinks = true,
    class: className = '',
    summary = $bindable(null),
    onattachment,
    ondeletemail,
  }: Props = $props()

  let container = $state<HTMLElement>()

  let verdicts = $state.raw<Record<string, LinkVerdict>>({})

  // The HTML changes when images or the theme do.  Only different links
  // are a reason to check again.
  const urlKey = $derived(checkLinks ? urls.join('\n') : '')

  $effect(() => {
    const wanted = urlKey ? urlKey.split('\n') : []
    verdicts = {}
    if (wanted.length === 0) return
    let outdated = false
    void checkUrls(wanted).then((found) => {
      if (!outdated) verdicts = found
    })
    return () => {
      outdated = true
    }
  })

  async function checkUrls(wanted: string[]): Promise<Record<string, LinkVerdict>> {
    try {
      const rows = await api.mail.checkUrls({ urls: wanted })
      return Object.fromEntries(rows.map((row) => [row.url, row]))
    } catch (e) {
      console.warn('check_urls failed', e)
      return Object.fromEntries(
        wanted.map((url) => [
          url,
          { url, verdict: 'unknown', threat: null, tags: null, exact: false },
        ]),
      )
    }
  }

  const currentSummary = $derived(checkLinks ? summarizeLinkVerdicts(Object.values(verdicts)) : null)
  $effect(() => {
    summary = currentSummary
    return () => {
      summary = null
    }
  })

  /** Put a red pill in front of each dangerous link.  Safe ones get none
   *  (#482), or a newsletter would drown in green. */
  function markUnsafeLinks(source: string): string {
    const doc = new DOMParser().parseFromString(source, 'text/html')
    for (const el of doc.querySelectorAll('a, area')) {
      const verdict = verdicts[webAddress(linkTarget(el) ?? '') ?? '']
      if (verdict?.verdict !== 'unsafe') continue
      const pill = doc.createElement('span')
      pill.style.cssText =
        'display:inline-block;font-size:0.7rem;font-weight:600;' +
        'padding:0.1rem 0.4rem;margin-right:0.25rem;border-radius:9999px;' +
        'background:#dc2626;color:#fff;vertical-align:middle;'
      pill.textContent = m.mail_view_link_pill_unsafe()
      if (verdict.threat) {
        pill.title = verdict.exact
          ? m.mail_view_link_unsafe_tooltip_exact({ threat: verdict.threat })
          : m.mail_view_link_unsafe_tooltip_domain({ threat: verdict.threat })
      }
      // Next to an SVG or an image map, not inside: neither shows a span.
      const outer = el.closest('svg, map') ?? el
      outer.before(pill)
    }
    return doc.body.innerHTML
  }

  const shownHtml = $derived((currentSummary?.unsafe ?? 0) > 0 ? markUnsafeLinks(html) : html)

  /** The dangerous link the user clicked. */
  let unsafeLink = $state<LinkVerdict | null>(null)

  async function openLink(address: string) {
    if (checkLinks) {
      // The user can be faster than the check.
      const verdict = verdicts[address] ?? (await checkUrls([address]))[address]
      if (verdict?.verdict === 'unsafe') {
        unsafeLink = verdict
        return
      }
    }
    await openOutside(address)
  }

  function scrollToAnchor(name: string) {
    if (!name) return
    const escaped = CSS.escape(name)
    container?.querySelector(`#${escaped}, [name="${escaped}"]`)?.scrollIntoView({ block: 'start' })
  }

  /** `<span data-attachment-ref>` from Unkai (#93), and `cid:` links from
   *  other mail programs and older versions. */
  function attachmentAt(e: Event): { cid: string; filename: string } | null {
    const ref = e.target instanceof Element ? e.target.closest('[data-attachment-ref]') : null
    const href = linkAt(e)?.href ?? ''
    const linkedCid = hasScheme(href, 'cid:') ? href.slice(4) : ''
    if (!ref && !linkedCid) return null
    const cid = ref?.getAttribute('data-cid') || linkedCid
    const filename =
      ref?.getAttribute('data-filename') ||
      ref?.getAttribute('data-label') ||
      // The visible text starts with a badge like "PDF".
      (ref?.textContent ?? '').trim().replace(/^[A-Z]{2,4}\s+/, '')
    return { cid: cid.trim().replace(/^<|>$/g, ''), filename: filename.trim() }
  }

  function onClick(e: MouseEvent) {
    if (!followsLink(e)) return
    const attachment = attachmentAt(e)
    if (attachment) {
      e.preventDefault()
      onattachment?.(attachment)
      return
    }
    const href = linkAt(e)?.href
    if (href === undefined) return
    const address = webAddress(href)
    if (address) {
      e.preventDefault()
      void openLink(address)
    } else if (href.startsWith('#')) {
      e.preventDefault()
      scrollToAnchor(href.slice(1))
    }
    // The link guard of the window does the rest.
  }
</script>

<svelte:window
  onkeydowncapture={(e) => {
    if (!unsafeLink || e.key !== 'Escape') return
    e.stopPropagation()
    e.preventDefault()
    unsafeLink = null
  }}
/>

<!-- svelte-ignore a11y_click_events_have_key_events -->
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div
  bind:this={container}
  class="foreign-html {className}"
  role="region"
  aria-label={m.mail_body_label()}
  onclick={onClick}
  onauxclick={onClick}
>
  {@html shownHtml}
</div>

{#if unsafeLink}
  <div
    class="fixed inset-0 z-50 flex items-center justify-center bg-black/50"
    role="dialog"
    aria-modal="true"
    aria-labelledby="unsafe-link-title"
    tabindex="-1"
    onmousedown={(e) => {
      if (e.target === e.currentTarget) unsafeLink = null
    }}
  >
    <div class="glass-float rounded-2xl w-md max-w-full mx-4 p-6 space-y-4">
      <div class="flex items-start gap-3">
        <span class="inline-flex text-warning-500 shrink-0" aria-hidden="true"
          ><Icon name="warning" size={24} /></span
        >
        <div class="flex-1 min-w-0">
          <h3 id="unsafe-link-title" class="text-base font-semibold">{m.link_unsafe_title()}</h3>
          <p class="text-sm text-surface-600 dark:text-surface-300 mt-1">
            {unsafeLink.exact ? m.link_unsafe_exact() : m.link_unsafe_domain()}
            {#if unsafeLink.threat}
              <br />{m.link_unsafe_threat({ threat: unsafeLink.threat })}
            {/if}
          </p>
          <p class="text-xs text-surface-500 mt-2 break-all">{unsafeLink.url}</p>
        </div>
      </div>
      <div class="flex flex-wrap gap-2 justify-end">
        <button
          type="button"
          class="btn preset-outlined-surface-500"
          onclick={() => (unsafeLink = null)}>{m.link_unsafe_cancel()}</button
        >
        {#if ondeletemail}
          <button
            type="button"
            class="btn preset-outlined-error-500"
            onclick={() => {
              unsafeLink = null
              ondeletemail()
            }}>{m.link_unsafe_delete_mail()}</button
          >
        {/if}
        <button
          type="button"
          class="btn preset-filled-error-500"
          onclick={() => {
            const url = unsafeLink?.url
            unsafeLink = null
            if (url) void openOutside(url)
          }}>{m.link_unsafe_open()}</button
        >
      </div>
    </div>
  </div>
{/if}
