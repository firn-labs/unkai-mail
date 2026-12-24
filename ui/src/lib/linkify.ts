/**
 * linkify — split a plain-text string into text / link segments so
 * the UI can render `http(s)://…` URLs in plain text (mails, event
 * descriptions, agendas) as clickable anchors.
 *
 * The caller renders each segment through the template as *text*
 * (never `innerHTML`), so linkifying introduces no injection
 * surface: a description containing `<script>` stays inert text,
 * only recognised URLs become `<a>` elements with the URL itself
 * as the href.
 *
 * Matching mirrors `extract_meeting_url` / CalendarView's inline
 * matcher: any `http(s)://` token counts — no conferencing-platform
 * whitelist, that bitrots quickly. Trailing punctuation that's
 * almost certainly prose rather than URL (`(see https://x.example).`)
 * is trimmed off the match, with one refinement: a closing `)` is
 * kept while the URL body has an unmatched `(`, so wiki-style URLs
 * like `https://x.example/Foo_(bar)` survive intact.
 */

export interface TextSegment {
  kind: 'text'
  text: string
}

export interface LinkSegment {
  kind: 'link'
  /** The exact substring of the input to display. */
  text: string
  /** Same as `text` — only absolute http(s) URLs are matched. */
  href: string
}

export type LinkifySegment = TextSegment | LinkSegment

const URL_RE = /https?:\/\/[^\s<>"]+/gi

/** Punctuation that ends a sentence around a URL more often than it
 *  ends the URL itself. `)` is handled separately (paren balance). */
const TRAILING_PUNCTUATION = ".,;:!?]'"

/** The text comes from strangers, so this counts the parentheses only
 *  once: a URL with thousands of them would freeze the app otherwise. */
function trimTrailingPunctuation(url: string): string {
  let unmatched = 0
  for (const char of url) {
    if (char === ')') unmatched += 1
    else if (char === '(') unmatched -= 1
  }
  let end = url.length
  while (end > 0) {
    const last = url[end - 1]
    if (last === ')' && unmatched > 0) unmatched -= 1
    else if (!TRAILING_PUNCTUATION.includes(last)) break
    end -= 1
  }
  return url.slice(0, end)
}

export function linkify(text: string): LinkifySegment[] {
  const segments: LinkifySegment[] = []
  let cursor = 0
  for (const match of text.matchAll(URL_RE)) {
    const url = trimTrailingPunctuation(match[0])
    // A bare "http://" with everything trimmed away isn't a link.
    if (!/^https?:\/\/.+/i.test(url)) continue
    if (match.index > cursor) {
      segments.push({ kind: 'text', text: text.slice(cursor, match.index) })
    }
    segments.push({ kind: 'link', text: url, href: url })
    cursor = match.index + url.length
  }
  if (cursor < text.length) {
    segments.push({ kind: 'text', text: text.slice(cursor) })
  }
  return segments
}

/** True when `text` contains at least one linkifiable URL. */
export function hasLinks(text: string): boolean {
  return linkify(text).some((s) => s.kind === 'link')
}

/** The first link to a Talk room in `text`, or `null`. */
export function findTalkUrl(text: string | null | undefined): string | null {
  for (const word of (text ?? '').split(/\s+/)) {
    const start = word.search(/https?:\/\//)
    if (start < 0) continue
    const url = word.slice(start)
    const room = /\/call\/[A-Za-z0-9]{4,32}\b/.exec(url)
    if (room) return url.slice(0, room.index + room[0].length)
  }
  return null
}
