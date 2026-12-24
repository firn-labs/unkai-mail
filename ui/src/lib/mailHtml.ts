/**
 * Turning content the app didn't write into HTML that is safe to put
 * into the page.
 *
 * Everything that comes from a mail, a draft or a note goes through
 * this module before it reaches `{@html}`, `innerHTML` or the editor.
 * The webview can call the backend, so script from a mail would run
 * with the rights of the app.  The CSP in `tauri.conf.json` is the
 * second line of defence, not a replacement.
 */

import DOMPurify from 'dompurify'

/** Elements that run code, load documents or restyle the app.  Inline
 *  styles stay, so the formatting of a mail survives. */
const FORBIDDEN_TAGS = [
  'script', 'noscript', 'object', 'embed', 'applet',
  'iframe', 'frame', 'frameset',
  'form', 'input', 'textarea', 'select', 'button',
  'base', 'meta', 'link', 'style',
]

/** DOMPurify's default list of harmless links, plus the `mail://` links
 *  that notes use to point at a message. */
const NOTE_LINKS =
  /^(?:(?:(?:f|ht)tps?|mailto|tel|callto|sms|cid|xmpp|matrix|mail):|[^a-z]|[a-z+.-]+(?:[^a-z+.\-:]|$))/i

/** Clean the HTML of a mail, a draft or an embedded block. */
export function sanitizeMailHtml(html: string): string {
  return DOMPurify.sanitize(html, {
    FORBID_TAGS: FORBIDDEN_TAGS,
    ADD_ATTR: ['target'],
    FORCE_BODY: true,
  })
}

/** Clean HTML rendered from Markdown.  Task lists need their checkbox,
 *  so `input` is allowed here. */
export function sanitizeNoteHtml(html: string): string {
  return DOMPurify.sanitize(html, {
    FORBID_TAGS: FORBIDDEN_TAGS.filter((tag) => tag !== 'input'),
    ALLOWED_URI_REGEXP: NOTE_LINKS,
  })
}

/** Plain text as HTML that shows exactly the same characters. */
export function escapeTextToHtml(text: string): string {
  return text
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/\r?\n/g, '<br>')
}

/**
 * The body of a received mail, for quoting it in a reply or forward.
 *
 * Text is always escaped, even if it looks like HTML: the sender
 * decides what is in it, and can leave the HTML part empty.
 */
export function quotableBody(text: string | null | undefined, html: string | null | undefined): string {
  return html ? sanitizeMailHtml(html) : escapeTextToHtml(text ?? '')
}

/**
 * The text of an HTML string.
 *
 * Don't use a `<div>` and `innerHTML` for this: that loads images and
 * runs their event handlers, even if the element is never shown.  A
 * parsed document does neither.
 */
export function htmlToText(html: string): string {
  return new DOMParser().parseFromString(html, 'text/html').body.textContent ?? ''
}
