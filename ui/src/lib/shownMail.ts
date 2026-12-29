/**
 * Turns the sanitised body of a mail into what `MailBody` shows.  Every
 * view of a mail goes through here, because the order of the passes matters
 * and a view that leaves one out may load tracking images.
 */

import { type ContrastContext, ensureReadableEmailText } from './emailContrast'
import { applyInlineImages } from './inlineImages'
import { linkify } from './linkify'
import { prepareLinks } from './links'
import { foldQuotedBlocks } from './quotedBlocks'
import { blockRemoteContent } from './remoteContent'

export interface ShownMail {
  html: string
  /** Whether there is something for `RemoteImagesBanner` to offer. */
  hadBlocked: boolean
  /** The web addresses in the mail, for the link check. */
  urls: string[]
}

export interface MailOptions {
  /** From `showsRemoteContent`. */
  showRemote: boolean
  /** The images inside of the mail, by content ID. */
  inlineImages?: { urls: Record<string, string>; loading: boolean }
  /** The page behind a mail that isn't shown on white. */
  canvas?: ContrastContext
}

/** Make web addresses in plain text links, so that they are clickable and
 *  the link check sees them. */
function autolink(doc: Document) {
  const walker = doc.createTreeWalker(doc.body, NodeFilter.SHOW_TEXT)
  const targets: Text[] = []
  while (walker.nextNode()) {
    const text = walker.currentNode as Text
    if (/https?:\/\//i.test(text.data) && !text.parentElement?.closest('a, script, style')) {
      targets.push(text)
    }
  }
  for (const text of targets) {
    text.replaceWith(
      ...linkify(text.data).map((segment) => {
        if (segment.kind === 'text') return segment.text
        const a = doc.createElement('a')
        a.setAttribute('href', segment.href)
        a.textContent = segment.text
        return a
      }),
    )
  }
}

/** `cleanHtml` comes from `sanitizeMailHtml`. */
export function prepareMail(cleanHtml: string, options: MailOptions): ShownMail {
  const nothing = { html: '', hadBlocked: false, urls: [] }
  if (!cleanHtml) return nothing
  try {
    const doc = new DOMParser().parseFromString(cleanHtml, 'text/html')
    autolink(doc)
    const hadBlocked = !options.showRemote && blockRemoteContent(doc)
    // After the images, whose placeholder has a tooltip as well: in a
    // link the address is what the user needs to see.
    const urls = prepareLinks(doc)
    // These are in the mail already, so nobody has to allow them.  Before
    // the quotes are folded, as they can be in one (#471).
    if (options.inlineImages) {
      applyInlineImages(doc, options.inlineImages.urls, options.inlineImages.loading)
    }
    foldQuotedBlocks(doc)
    // Last, so that folded quotes are readable too (#472).
    if (options.canvas) ensureReadableEmailText(doc.body, options.canvas)
    return { html: doc.body.innerHTML, hadBlocked, urls }
  } catch (e) {
    console.warn('prepareMail failed:', e)
    return nothing
  }
}
