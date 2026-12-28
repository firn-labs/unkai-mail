/**
 * The blocks that Compose puts into a mail: cards for meetings, Talk
 * rooms and forms (#195, #572), and the wrappers around quoted and
 * forwarded mail.  The look of the cards is in `inviteCard.html`.
 *
 * The recipient reads a card, so its language is chosen per mail and is
 * not always the one of the app (#701).
 */

import template from './inviteCard.html?raw'
// These values go into text and into attributes, so escape for both.
import { escapeAttribute as esc, htmlToText } from './mailHtml'
import { m } from '../paraglide/messages'
import { locales, type Locale } from '../paraglide/runtime'

/** The locale for dates in this language: the user's own variant of it,
 *  like `en-GB`, if there is one. */
function dateLocale(language: Locale): string {
  return navigator.languages.find((l) => l.split('-')[0] === language) ?? language
}

/** Format an ISO / Date pair as a single human line:
 *  "Tuesday, May 6 · 14:00 – 15:00".  Weekday-first because
 *  that's how every mature calendar invitation reads. */
function formatRange(start: Date, end: Date, language: Locale): string {
  const locale = dateLocale(language)
  const sameDay =
    start.getFullYear() === end.getFullYear() &&
    start.getMonth() === end.getMonth() &&
    start.getDate() === end.getDate()
  const dateFmt = new Intl.DateTimeFormat(locale, {
    weekday: 'long',
    month: 'long',
    day: 'numeric',
  })
  const timeFmt = new Intl.DateTimeFormat(locale, {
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
  // i18n-ignore: a mistake in this file, never shown
  if (html === undefined) throw new Error(`no such part: ${name}`)
  return html.replace(/\{\{(\w+)\}\}/g, (_, key: string) => values[key] ?? '')
}

const row = (emoji: string, label: string, value: string) => part('row', { emoji, label, value })
const strong = (text: string) => part('strong', { text: esc(text) })
const link = (url: string) => part('link', { url: esc(url) })
const button = (url: string, text: string) => part('button', { url: esc(url), text })
const footer = (text: string, language: Locale) =>
  part('footer', { text, hint: m.invite_card_accept_hint({}, { locale: language }) })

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
export function talkInviteHtml(invite: TalkInvite, language: Locale): string {
  const inLanguage = { locale: language }
  return part('card', {
    kind: 'talk-invite',
    title: m.invite_card_talk_title({}, inLanguage),
    subtitle: m.invite_card_talk_subtitle({}, inLanguage),
    rows: [
      row('💬', m.invite_card_talk_room({}, inLanguage), strong(invite.name)),
      row('🔗', m.invite_card_talk_link({}, inLanguage), link(invite.url)),
    ].join('\n'),
    button: button(invite.url, m.invite_card_talk_join({}, inLanguage)),
    footer: footer(m.invite_card_talk_footer({}, inLanguage), language),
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
export function formInviteHtml(invite: FormInvite, language: Locale): string {
  const inLanguage = { locale: language }
  return part('card', {
    kind: 'form-invite',
    title: m.invite_card_form_title({}, inLanguage),
    subtitle: m.invite_card_form_subtitle({}, inLanguage),
    rows: [
      row('📋', m.invite_card_form({}, inLanguage), strong(invite.title)),
      row('🔗', m.invite_card_form_link({}, inLanguage), link(invite.url)),
    ].join('\n'),
    button: button(invite.url, m.invite_card_form_open({}, inLanguage)),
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
export function meetingInviteHtml(invite: MeetingInvite, language: Locale): string {
  const inLanguage = { locale: language }
  const range = formatRange(new Date(invite.start), new Date(invite.end), language)
  const location = invite.location?.trim()
  const talkUrl = invite.talkUrl?.trim()
  const notes = invite.description?.trim()
  const rows = [row('📅', m.invite_card_when({}, inLanguage), strong(range))]
  if (location) rows.push(row('📍', m.invite_card_where({}, inLanguage), esc(location)))
  if (talkUrl) rows.push(row('💬', m.invite_card_talk_room({}, inLanguage), link(talkUrl)))
  if (notes) rows.push(row('📝', m.invite_card_notes({}, inLanguage), esc(notes).replace(/\r?\n/g, '<br />')))
  return part('card', {
    kind: 'meeting-invite',
    title: esc(invite.summary),
    subtitle: m.invite_card_meeting_subtitle({}, inLanguage),
    rows: rows.join('\n'),
    button: talkUrl ? button(talkUrl, m.invite_card_talk_join({}, inLanguage)) : '',
    footer: footer(m.invite_card_meeting_footer({}, inLanguage), language),
  })
}

// ── Changing the language of a card ─────────────────────────────

/** What a card was made from.  Compose keeps it to build the card again
 *  in another language: the dates can't be read back from the HTML. */
export type InviteCard =
  | { kind: 'meeting-invite'; invite: MeetingInvite }
  | { kind: 'talk-invite'; invite: TalkInvite }
  | { kind: 'form-invite'; invite: FormInvite }

export function inviteCardHtml(card: InviteCard, language: Locale): string {
  switch (card.kind) {
    case 'meeting-invite':
      return meetingInviteHtml(card.invite, language)
    case 'talk-invite':
      return talkInviteHtml(card.invite, language)
    case 'form-invite':
      return formInviteHtml(card.invite, language)
  }
}

/** Whether `html` is this card, in any language.  Compares the text
 *  only, because the editor and the sanitiser rewrite the markup. */
export function isInviteCard(html: string, card: InviteCard): boolean {
  const text = (html: string) => htmlToText(html).replace(/\s+/g, '')
  const wanted = text(html)
  return locales.some((language) => text(inviteCardHtml(card, language)) === wanted)
}

/** The subject for the new language, if `subject` is the one that Unkai
 *  wrote for this card.  One that the user wrote stays. */
export function translateInviteSubject(subject: string, card: InviteCard, language: Locale): string {
  if (card.kind !== 'talk-invite') return subject
  const { name } = card.invite
  const ours = locales.some((locale) => m.invite_card_talk_subject({ name }, { locale }) === subject)
  return ours ? m.invite_card_talk_subject({ name }, { locale: language }) : subject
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
