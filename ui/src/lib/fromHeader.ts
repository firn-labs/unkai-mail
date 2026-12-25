/**
 * Parse an RFC 5322 "From"-style header into a display name and email
 * address.  The cached EmailEnvelope only carries the From header as a
 * single raw string (see `unkai-core::models::EmailEnvelope.from`),
 * so any consumer that wants to look the sender up in the contact
 * cache has to extract the email itself.
 *
 * Inputs we handle:
 *   `Alice Smith <alice@example.com>`     → name "Alice Smith", email "alice@example.com"
 *   `"Smith, Alice" <alice@example.com>`  → name "Smith, Alice", email "alice@example.com"
 *   `alice@example.com`                   → name "", email "alice@example.com"
 *   `(garbage with no @)`                 → name "(garbage with no @)", email ""
 *   `""` / `null` / `undefined`           → name "", email ""
 *
 * RFC 2047 encoded-word names (`=?UTF-8?Q?…?=`) are intentionally NOT
 * decoded here — the IMAP layer is expected to hand the UI a decoded
 * header.  Anything that still arrives encoded just falls through as
 * the raw text and the avatar's initial-letter fallback degrades
 * gracefully.
 */
export interface ParsedFrom {
  name: string
  email: string
}

/**
 * Split `Name <address>` into its parts, or return `null` if the text
 * doesn't have that form.
 *
 * The last bracket holds the address.  A sender can write anything into
 * the name, even `<someone@else.example>`.  No regular expression,
 * because a name with thousands of brackets would freeze the app.
 */
export function splitAddress(raw: string): ParsedFrom | null {
  const s = raw.trim()
  if (!s.endsWith('>')) return null
  const open = s.lastIndexOf('<')
  if (open < 0) return null
  const email = s.slice(open + 1, -1).trim()
  if (!email || email.includes('>')) return null

  let name = s.slice(0, open).trim()
  if (name.length > 1 && name.startsWith('"') && name.endsWith('"')) {
    name = name.slice(1, -1).replace(/\\(["\\])/g, '$1')
  }
  return { name, email }
}

/** The address of `Name <address>`, or the whole text if it is not in
 *  that form. */
export function bareAddress(raw: string): string {
  return splitAddress(raw)?.email ?? raw.trim()
}

/**
 * Write `Name <address>` so that `splitAddressList` and other mail
 * programs read exactly this one address from it.
 *
 * Without quotes a comma in the name starts the next recipient.  Someone
 * who calls themselves `eve@example.com, Alex` would get every answer.
 */
export function formatAddress(name: string | null | undefined, email: string): string {
  const address = email.trim()
  // eslint-disable-next-line no-control-regex
  const label = (name ?? '').replace(/[\u0000-\u001f\u007f]+/g, ' ').trim()
  if (!label || label === address) return /[\s,;"<>]/.test(address) ? `<${address}>` : address
  const plain = /^[\p{L}\p{M}\p{N} !#$%&'*+\-/=?^_`{|}~]+$/u.test(label)
  return `${plain ? label : `"${label.replace(/["\\]/g, '\\$&')}"`} <${address}>`
}

/** Addresses from mail headers as the text of a recipient field. */
export function joinAddressList(addresses: string[]): string {
  return addresses
    .map((raw) => {
      const parts = splitAddress(raw)
      return formatAddress(parts?.name, parts?.email ?? raw)
    })
    .filter(Boolean)
    .join(', ')
}

/** Where the addresses in a recipient field end.  Commas and semicolons
 *  in quotes or brackets belong to an address. */
function findSeparators(text: string): number[] {
  const found: number[] = []
  // A quote or bracket that is never closed, e.g. while typing, is just a
  // character.  Otherwise it would swallow the rest of the field.
  const lastQuote = text.lastIndexOf('"')
  const lastBracket = text.lastIndexOf('>')
  for (let i = 0; i < text.length; i += 1) {
    const char = text[i]
    if (char === ',' || char === ';') {
      found.push(i)
    } else if (char === '<' && i < lastBracket) {
      i = text.indexOf('>', i)
    } else if (char === '"' && i < lastQuote) {
      let end = i + 1
      while (end < text.length && text[end] !== '"') end += text[end] === '\\' ? 2 : 1
      // Only escaped quotes were left.  They end nothing, so neither does
      // the next one, and this can't happen again and again.
      if (end >= text.length) end = lastQuote
      i = end
    }
  }
  return found
}

/** Split a recipient field at commas and semicolons. */
export function splitAddressList(text: string): string[] {
  const pieces: string[] = []
  let start = 0
  for (const end of [...findSeparators(text), text.length]) {
    const piece = text.slice(start, end).trim()
    if (piece) pieces.push(piece)
    start = end + 1
  }
  return pieces
}

/** What the user is typing in a recipient field, and all before it. */
export function lastAddress(text: string): { prefix: string; token: string } {
  const start = (findSeparators(text).at(-1) ?? -1) + 1
  const token = text.slice(start).trimStart()
  return { prefix: text.slice(0, text.length - token.length), token }
}

export function parseFromHeader(raw: string | null | undefined): ParsedFrom {
  const s = (raw ?? '').trim()
  const parts = splitAddress(s)
  if (parts) return parts

  // No angle brackets: a bare email like `alice@example.com`, or a
  // display-name-only header (rare in practice but possible for
  // automated test data).
  if (s.includes('@')) return { name: '', email: s }
  return { name: s, email: '' }
}

/** Pick the best label for an avatar / sender chip — prefer a parsed
 *  display name, otherwise the local-part of the email so a stray
 *  `alice@example.com` still becomes a recognisable "A". */
export function senderLabel(p: ParsedFrom): string {
  if (p.name) return p.name
  if (p.email) {
    const at = p.email.indexOf('@')
    return at > 0 ? p.email.slice(0, at) : p.email
  }
  return ''
}

/** Build the 1-or-2-letter avatar caption from a display name:
 *
 *   "Max Mustermann"      → "MM"
 *   "Max"                 → "M"
 *   "Max von Mustermann"  → "MM"   (first + last word, skip middle)
 *   "Smith, Alice"        → "SA"   (the comma is non-letter, dropped)
 *   "alice"               → "A"
 *   ""                    → "?"
 *
 *  Word-boundary detection is Unicode-letter-aware (`\p{L}`) so the
 *  function doesn't lose "Émilie Renaud" to its accent or "李 明" to
 *  its CJK characters.  Tokens with no letter at all (e.g. an emoji-
 *  only word) are skipped so the next word's letter takes the slot.
 */
export function nameInitials(name: string | null | undefined): string {
  const cleaned = (name ?? '').trim()
  if (!cleaned) return '?'

  const firstLetter = (token: string): string => {
    const m = token.match(/\p{L}/u)
    return m ? m[0].toLocaleUpperCase() : ''
  }

  const letters = cleaned
    .split(/\s+/)
    .map(firstLetter)
    .filter((c) => c.length > 0)

  if (letters.length === 0) {
    // No letters anywhere — fall back to the first visible character
    // so the avatar still renders something instead of "?".
    return cleaned.slice(0, 1).toLocaleUpperCase() || '?'
  }
  if (letters.length === 1) return letters[0]
  return letters[0] + letters[letters.length - 1]
}
