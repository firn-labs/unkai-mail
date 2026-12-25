/**
 * The blocks that Compose puts into a mail: cards for meetings, Talk
 * rooms and forms (#195, #572), and the wrappers around quoted and
 * forwarded mail.  The look of the cards is in `inviteCard.html`.
 */

import template from './inviteCard.html?raw'
// These values go into text and into attributes, so escape for both.
import { escapeAttribute as esc } from './mailHtml'

/** Format an ISO / Date pair as a single human line:
 *  "Tuesday, May 6 · 14:00 – 15:00".  Locale-aware via Intl,
 *  weekday-first because that's how every mature calendar
 *  invitation reads. */
function formatRange(start: Date, end: Date): string {
  const sameDay =
    start.getFullYear() === end.getFullYear() &&
    start.getMonth() === end.getMonth() &&
    start.getDate() === end.getDate()
  const dateFmt = new Intl.DateTimeFormat(undefined, {
    weekday: 'long',
    month: 'long',
    day: 'numeric',
  })
  const timeFmt = new Intl.DateTimeFormat(undefined, {
    hour: '2-digit',
    minute: '2-digit',
  })
  const datePart = dateFmt.format(start)
  if (sameDay) {
    return `${datePart} · ${timeFmt.format(start)} – ${timeFmt.format(end)}`
  }
  return `${datePart} ${timeFmt.format(start)} – ${dateFmt.format(end)} ${timeFmt.format(end)}`
}

/** The parts of the cards, shared with the MCP server. */
const PARTS = new Map(
  template
    .split('<!-- part: ')
    .slice(1)
    .map((part) => {
      const end = part.indexOf(' -->')
      return [part.slice(0, end), part.slice(end + 4).trim()] as const
    }),
)

/** Fill in one part.  The values are HTML, so escape text before.  They
 *  are not looked at again: a title may contain braces. */
function part(name: string, values: Record<string, string>): string {
  const html = PARTS.get(name)
  if (html === undefined) throw new Error(`no such part: ${name}`)
  return html.replace(/\{\{(\w+)\}\}/g, (_, key: string) => values[key] ?? '')
}

const row = (emoji: string, label: string, value: string) => part('row', { emoji, label, value })
const strong = (text: string) => part('strong', { text: esc(text) })
const link = (url: string) => part('link', { url: esc(url) })
const button = (url: string, text: string) => part('button', { url: esc(url), text })

// ── Public renderers ────────────────────────────────────────────

export interface TalkInvite {
  /** Display name of the Talk room. */
  name: string
  /** Full join URL the recipient will click. */
  url: string
}

/** Render a Talk-meeting invitation card.  Used by Compose's
 *  "Insert Talk link" flow when the user attaches a freshly-
 *  created Talk room to an outgoing message. */
export function talkInviteHtml(invite: TalkInvite): string {
  return part('card', {
    kind: 'talk-invite',
    title: "You're invited to a Talk meeting",
    subtitle:
      'Click the button below to join the conversation in Nextcloud Talk — works in any modern browser, no install.',
    rows: [
      row('💬', 'Talk room', strong(invite.name)),
      row('🔗', 'Join link', link(invite.url)),
    ].join('\n'),
    button: button(invite.url, 'Join Talk meeting'),
    footer: part('footer', { text: "You'll also be added as a participant in Nextcloud Talk." }),
  })
}

export interface FormInvite {
  /** Form title as shown in Nextcloud Forms. */
  title: string
  /** Public link (`/apps/forms/s/<hash>`) the recipient opens. */
  url: string
}

/** Render a Nextcloud Forms invitation card (#572).  Used by
 *  Compose's "Form" button (after the form shell is minted) and
 *  by FormsView's "Share in mail" action.  Same chrome as the
 *  Talk card so a mail carrying both reads as one invitation. */
export function formInviteHtml(invite: FormInvite): string {
  return part('card', {
    kind: 'form-invite',
    title: 'Please fill out this form',
    subtitle: 'Open the link below to answer in your browser — no account or install needed.',
    rows: [
      row('📋', 'Form', strong(invite.title)),
      row('🔗', 'Link', link(invite.url)),
    ].join('\n'),
    button: button(invite.url, 'Open form'),
  })
}

export interface MeetingInvite {
  /** Event title / summary line. */
  summary: string
  /** Event start (Date or ISO string the constructor accepts). */
  start: Date | string
  /** Event end (Date or ISO string). */
  end: Date | string
  /** Optional location text (free-form — a room name, address, or
   *  Talk URL the user typed into the Location field). */
  location?: string | null
  /** Optional notes / description.  Plain text; we wrap-preserve
   *  newlines so a multi-line agenda survives the render. */
  description?: string | null
  /** Optional Talk room URL.  Rendered as its own row + a second
   *  CTA button so the recipient can join the conversation
   *  ahead of the meeting if they want. */
  talkUrl?: string | null
}

/** Render a calendar-meeting invitation card.  Used after the
 *  user saves an event from the "Respond with meeting" flow —
 *  Compose opens with this block pre-filled in the body. */
export function meetingInviteHtml(invite: MeetingInvite): string {
  const range = formatRange(new Date(invite.start), new Date(invite.end))
  const location = invite.location?.trim()
  const talkUrl = invite.talkUrl?.trim()
  const notes = invite.description?.trim()
  const rows = [row('📅', 'When', strong(range))]
  if (location) rows.push(row('📍', 'Where', esc(location)))
  if (talkUrl) rows.push(row('💬', 'Talk room', link(talkUrl)))
  if (notes) rows.push(row('📝', 'Notes', esc(notes).replace(/\r?\n/g, '<br />')))
  return part('card', {
    kind: 'meeting-invite',
    title: esc(invite.summary),
    subtitle:
      'A calendar invitation has been created in Nextcloud and shared with everyone on this thread.',
    rows: rows.join('\n'),
    button: talkUrl ? button(talkUrl, 'Join Talk meeting') : '',
    footer: part('footer', {
      text: "You'll be invited via Nextcloud — accepting in your mail client adds the event to your calendar.",
    }),
  })
}

// ── Quoted-history wrapper (#195 follow-up) ─────────────────────

/** Wrap a reply's quoted history in the long-standing standard
 *  reply format every receiving mail client recognises: an `On
 *  {date}, {from} wrote:` attribution line followed by a
 *  `<blockquote type="cite">` carrying the original body.
 *  Receiving clients render this natively (indent, vertical-bar
 *  accent, or their own collapse affordance) — no bespoke chrome
 *  from us on the wire.
 *
 *  The outer `data-unkai-block="quoted-history"` wrapper carries
 *  no visual styling — it exists purely so the editor's
 *  `UnkaiBlock` extension captures the whole chunk as an atom
 *  node.  Without that, Tiptap's StarterKit schema would unwrap
 *  the wrapper, strip the original message's inline styles, and
 *  can duplicate `<img>` nodes while reconciling complex
 *  `<table>` / `<picture>` markup against its block schema (same
 *  failure mode #319 hit for forwards).  Inside the atom Tiptap
 *  doesn't parse the interior, so the email's layout, inline
 *  styles, and embedded images survive untouched.  Unkai's own
 *  MailView display-time renderer (#330) detects the wrapper via
 *  the `data-unkai-block` attribute and folds it into the
 *  collapsible "Show conversation history" card; recipients on
 *  other clients see the standard reply convention. */
export function quotedHistoryHtml(args: {
  fromHeader: string
  whenText: string
  bodyHtml: string
}): string {
  const { fromHeader, whenText, bodyHtml } = args
  return `
<div data-unkai-block="quoted-history">
  <div>On ${esc(whenText)}, ${esc(fromHeader)} wrote:</div>
  <blockquote type="cite">${bodyHtml}</blockquote>
</div>
`.trim()
}

// ── Forwarded-mail wrapper (#319) ───────────────────────────────

/** Wrap a forwarded message's body so the original formatting
 *  is preserved verbatim and the header matches the long-standing
 *  forwarded-mail convention every receiving mail client knows.
 *
 *  The header is the de-facto-standard plain-text delimiter
 *  (`---------- Forwarded message ----------`) followed by
 *  bold-labelled `From:` / `Date:` / `Subject:` / `To:` lines.
 *  This is the same shape virtually every other mail client emits,
 *  so the recipient's client renders the forward the way they
 *  expect rather than seeing a bespoke chrome from us.
 *
 *  The `data-unkai-block` wrapper carries no visual styling — it
 *  exists purely so the editor's `UnkaiBlock` extension captures
 *  the whole chunk as an atom node. Without that, Tiptap's
 *  StarterKit schema unwraps the wrapper, strips the original
 *  message's inline styles, and can duplicate `<img>` nodes while
 *  reconciling complex `<table>` / `<picture>` markup against its
 *  block schema (the original visual symptom on #319). Inside the
 *  atom Tiptap doesn't parse the interior, so the email's table
 *  layout, inline styles, and `<img>` elements survive untouched.
 *  The chunk is non-editable; users add their note above it and
 *  remove it as a unit with one Backspace if they don't want it.
 *
 *  `toHeader` is optional because the field is occasionally
 *  missing on cached payloads — when absent we just omit the line
 *  rather than print an empty `To:`. */
export function forwardedMailHtml(args: {
  fromHeader: string
  whenText: string
  subjectText: string
  toHeader?: string
  bodyHtml: string
}): string {
  const { fromHeader, whenText, subjectText, toHeader, bodyHtml } = args
  const lines = [
    `<div><b>From:</b> ${esc(fromHeader)}</div>`,
    `<div><b>Date:</b> ${esc(whenText)}</div>`,
    `<div><b>Subject:</b> ${esc(subjectText)}</div>`,
  ]
  if (toHeader && toHeader.trim()) {
    lines.push(`<div><b>To:</b> ${esc(toHeader)}</div>`)
  }
  return `
<div data-unkai-block="forwarded-mail">
  <p>---------- Forwarded message ----------</p>
  ${lines.join('\n  ')}
  <p></p>
  ${bodyHtml}
</div>
`.trim()
}
