/**
 * Hiding everything in a mail that would be loaded from the internet.
 *
 * Loading anything tells the sender that the mail was opened, when, and
 * from which address.  An `<img>` is only the most common way: CSS
 * backgrounds, video posters, `srcset` and SVG do the same.  So this
 * module doesn't look for known tricks, but goes by attribute and only
 * keeps addresses that can't leave the device.
 *
 * Every place that shows a mail uses it: the reader, opened files, the
 * outbox and the quote in Compose.  It must run on a document that is
 * not on screen (`DOMParser`, `<template>`), because an element in the
 * page starts loading before it could be cleaned.
 */

import { m } from '../paraglide/messages'

interface Protection {
  protection?: string | null
  signature_status?: string | null
}

/**
 * Whether a view shows the remote content of a mail: `asked` if the user
 * wants to see it for this mail, `allowed` if the sender is trusted or the
 * user turned blocking off.
 *
 * The second is not enough if the mail was encrypted, unless a valid signature says who wrote it.
 * Someone who intercepted an encrypted mail can build a new one around it
 * that puts the decrypted text into the address of an image.  Loading
 * that would send them the text.
 */
export function showsRemoteContent(
  mail: Protection,
  { asked, allowed }: { asked: boolean; allowed: boolean },
): boolean {
  const mayLoadUnasked =
    !mail.protection?.includes('encrypted') || mail.signature_status === 'valid'
  return asked || (allowed && mayLoadUnasked)
}

/** Shown instead of a blocked image. */
export const BLOCKED_IMAGE =
  'data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7'

/** Only elements that can load something, so that the browser skips the
 *  bulk of a mail for us. */
const CANDIDATES = '[src], [srcset], [poster], [background], [style], svg, svg *'

const LOCAL_ADDRESS = /^\s*(?:data:|cid:|blob:|#|$)/i

/** CSS functions that load a file.  A backslash can spell any of them
 *  differently (`u\72l(`), so it counts as well. */
const LOADING_CSS = /\b(?:url|src|image|image-set)\(|\\/i

const LOCAL_CSS_URL =
  /url\(\s*(?:"(?:data:|cid:|blob:|#)[^"\\]*"|'(?:data:|cid:|blob:|#)[^'\\]*'|(?:data:|cid:|blob:|#)[^"'()\\\s]*)\s*\)/gi

/** Whether an address points outside of the mail. */
export function isRemoteAddress(url: string): boolean {
  return !LOCAL_ADDRESS.test(url)
}

/** Whether a piece of CSS may load a file from outside of the mail. */
export function cssLoadsRemote(css: string): boolean {
  return LOADING_CSS.test(css) && LOADING_CSS.test(css.replace(LOCAL_CSS_URL, ''))
}

/** Remove the declarations that load something and keep the rest, so
 *  the mail doesn't lose its formatting. */
function blockInlineStyle(el: HTMLElement | SVGElement): boolean {
  if (!cssLoadsRemote(el.getAttribute('style') ?? '')) return false
  for (const property of Array.from(el.style)) {
    if (cssLoadsRemote(el.style.getPropertyValue(property))) {
      el.style.removeProperty(property)
    }
  }
  // The parser may have kept something in a form not seen above.
  if (cssLoadsRemote(el.getAttribute('style') ?? '')) el.removeAttribute('style')
  return true
}

function attributeLoadsRemote(el: Element, attr: Attr): boolean {
  switch (attr.localName) {
    case 'src':
    case 'poster':
    case 'background':
      return isRemoteAddress(attr.value)
    case 'srcset':
      // A list of addresses.  `src` is there for the case without it.
      return true
    case 'href':
      // A link only loads when clicked.  In SVG `href` is also the
      // source of an image.
      return el.localName !== 'a' && el.localName !== 'area' && isRemoteAddress(attr.value)
    case 'style':
      return false
    default:
      // SVG has CSS values in plain attributes, e.g. `fill="url(…)"`.
      return el.namespaceURI === 'http://www.w3.org/2000/svg' && cssLoadsRemote(attr.value)
  }
}

/** Leave a visible hint where an image was. */
function showPlaceholder(img: Element, address: string) {
  img.setAttribute('data-unkai-blocked-src', address)
  img.setAttribute('src', BLOCKED_IMAGE)
  if (!img.getAttribute('alt')) img.setAttribute('alt', m.remote_images_placeholder_alt())
  img.setAttribute('title', m.remote_images_placeholder_title())
}

/**
 * Hide all remote content below `root`.  Returns whether there was any,
 * so the caller can offer to show it.  To show it again, start over
 * from the original HTML.
 */
export function blockRemoteContent(root: ParentNode): boolean {
  let blocked = false
  for (const el of root.querySelectorAll<HTMLElement | SVGElement>(CANDIDATES)) {
    if (blockInlineStyle(el)) blocked = true
    for (const attr of Array.from(el.attributes)) {
      if (!attributeLoadsRemote(el, attr)) continue
      blocked = true
      el.removeAttributeNode(attr)
      if (el.localName === 'img' && !el.hasAttribute('src')) showPlaceholder(el, attr.value)
    }
  }
  return blocked
}

/** `blockRemoteContent` for (already sanitised) HTML in a string. */
export function hideRemoteContent(html: string): { html: string; hadBlocked: boolean } {
  const doc = new DOMParser().parseFromString(html, 'text/html')
  const hadBlocked = blockRemoteContent(doc)
  return { html: hadBlocked ? doc.body.innerHTML : html, hadBlocked }
}
