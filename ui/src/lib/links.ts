/**
 * What happens when the user clicks a link.
 *
 * The app is a web page, so a link the app doesn't handle replaces it with
 * the website.  That page would then look like a part of the app.
 * `installLinkGuard` catches every click in a window, and the shell refuses
 * to leave the app as a second line of defence (`navigation.rs`).
 *
 * Links in a mail can take many forms: an image map (`<area>`), SVG with
 * `xlink:href`, MathML, `//example.org`, `https:\\example.org`.  Go through
 * `linkAt` and `webAddress` instead of looking for `a[href]`.
 */

import * as api from './api'
import { parseMailtoUrl, type MailtoParsed } from './mailtoUrl'

const XLINK = 'http://www.w3.org/1999/xlink'

/** No real address, to tell "/page" from "//example.org/page". */
const NOWHERE = 'https://unkai.invalid'

/**
 * The web address a link leads to, the way a browser understands it, or
 * `null` if it isn't one.  All spellings of an address give the same
 * result, so it can be shown, checked and opened as one string.
 */
export function webAddress(href: string): string | null {
  let url: URL
  try {
    url = new URL(href)
  } catch {
    try {
      url = new URL(href, NOWHERE)
    } catch {
      return null
    }
    if (url.origin === NOWHERE) return null
  }
  return url.protocol === 'https:' || url.protocol === 'http:' ? url.href : null
}

/** Whether a link starts with `scheme` (e.g. `mailto:`). */
export function hasScheme(href: string, scheme: string): boolean {
  return href.trim().slice(0, scheme.length).toLowerCase() === scheme
}

/** The target of an element, if a click on it follows a link. */
export function linkTarget(el: Element): string | null {
  const isLink =
    el.localName === 'a' ||
    el.localName === 'area' ||
    el.namespaceURI === 'http://www.w3.org/1998/Math/MathML'
  if (!isLink) return null
  const href = el.getAttribute('href') ?? el.getAttributeNS(XLINK, 'href') ?? el.getAttribute('xlink:href')
  return href === null ? null : href.trim()
}

export interface Link {
  el: Element
  href: string
}

/** The link an event happened in. */
export function linkAt(e: Event): Link | null {
  let el = e.target instanceof Element ? e.target : null
  for (; el; el = el.parentElement) {
    const href = linkTarget(el)
    if (href !== null) return { el, href }
  }
  return null
}

/** Whether a mouse event follows a link.  The right button causes an
 *  `auxclick` too, but only opens the menu. */
export function followsLink(e: MouseEvent): boolean {
  return e.type === 'click' || (e.type === 'auxclick' && e.button === 1)
}

/**
 * Make the links of a (sanitised, not yet shown) mail honest: the tooltip
 * is always the address that will be opened, whatever the sender wrote
 * there.  Returns the web addresses, for the link check.
 */
export function prepareLinks(doc: Document): string[] {
  const addresses = new Set<string>()
  for (const el of doc.querySelectorAll('a, area, math, math *')) {
    const href = linkTarget(el)
    if (href === null) continue
    const address = webAddress(href)
    if (address) addresses.add(address)
    // The words of the sender must not hide the address, not even from an
    // element inside of the link.
    for (const titled of el.querySelectorAll('[title]')) titled.removeAttribute('title')
    el.setAttribute('title', address ?? href)
    if (address && el.hasAttribute('href')) el.setAttribute('href', address)
  }
  return [...addresses]
}

/** Open a web address or phone number outside of the app. */
export async function openOutside(href: string): Promise<void> {
  const address = webAddress(href) ?? (hasScheme(href, 'tel:') ? href : null)
  if (!address) return
  try {
    await api.system.openUrl({ url: address })
  } catch (e) {
    console.warn('open_url failed', e)
  }
}

let composeMailto: (init: MailtoParsed) => void = (init) => {
  void api.emitAppEventToParent('mailto-from-mail', { init }).catch((e) => {
    console.warn('mailto-from-mail emit failed', e)
  })
}

/** Set by the main window.  Every other window asks it for a new mail. */
export function setMailtoHandler(handler: (init: MailtoParsed) => void) {
  composeMailto = handler
}

function onUnhandledLink(e: MouseEvent) {
  if (e.defaultPrevented || !followsLink(e)) return
  const link = linkAt(e)
  if (!link) return
  e.preventDefault()
  // In the editor a click places the cursor.
  if (link.el.closest('.ProseMirror')) return
  if (hasScheme(link.href, 'mailto:')) composeMailto(parseMailtoUrl(link.href))
  else void openOutside(link.href)
}

/**
 * Handle every link that no component handled itself.  A component that
 * does must call `preventDefault()`.
 */
export function installLinkGuard() {
  window.addEventListener('click', onUnhandledLink)
  window.addEventListener('auxclick', onUnhandledLink)
}
