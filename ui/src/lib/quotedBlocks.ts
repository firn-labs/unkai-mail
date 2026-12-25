/**
 * Folding the quoted part of a mail into a card (#330), so that the new
 * text comes first and the previous conversation opens on demand.
 *
 * This only changes what is shown.  Reply and forward work with the mail
 * as it was sent.
 *
 * Mail programs mark quotes in different ways, see `foldQuotedBlocks`.
 * Nodes are moved into their card, never copied: a long conversation is
 * a quote in a quote in a quote, and copying each level again would take
 * ages.
 */

import { m } from '../paraglide/messages'

/** Whether there is anything to see.  Many programs use empty
 *  blockquotes and divs as spacing. */
function hasVisibleContent(el: Element): boolean {
  if ((el.textContent ?? '').trim().length > 0) return true
  return el.querySelector('img, video, audio, picture, canvas, svg') !== null
}

function isInCard(el: Element): boolean {
  return el.closest('.quoted-collapse') !== null
}

function plainText(nodes: Node[]): string {
  return nodes
    .map((node) => node.textContent ?? '')
    .join(' ')
    .replace(/\s+/g, ' ')
    .trim()
}

const FORWARD_PREAMBLE_RE =
  /(?:begin\s+forwarded\s+message|forwarded\s+message|anfang\s+der\s+weitergeleiteten\s+nachricht|weitergeleitete\s+nachricht|mensaje\s+reenviado|message\s+transféré|messaggio\s+inoltrato)/i
const FROM_LABEL_RE = /\b(?:from|von|de|fra|od):/i
const DATE_LABEL_RE = /\b(?:date|datum|sent|fecha|envoyé|data|inviato|gesendet):/i
const SUBJECT_LABEL_RE = /\b(?:subject|betreff|asunto|objet|oggetto):/i

/** Most programs use the same markup for replies and forwards.  A forward
 *  starts with a set phrase or with the headers of the mail. */
export function looksForwarded(text: string): boolean {
  return (
    FORWARD_PREAMBLE_RE.test(text) ||
    (FROM_LABEL_RE.test(text) && (DATE_LABEL_RE.test(text) || SUBJECT_LABEL_RE.test(text)))
  )
}

/** Move `nodes` into a closed card, which takes the place of the first. */
function wrapInCard(nodes: ChildNode[], forwarded: boolean, header?: Element) {
  const doc = nodes[0].ownerDocument!
  const make = (tag: string, className: string) => {
    const el = doc.createElement(tag)
    el.className = className
    return el
  }
  const card = make('details', 'quoted-collapse')
  const summary = make('summary', 'quoted-collapse__summary')
  summary.textContent = forwarded ? m.quoted_show_forwarded() : m.quoted_show_history()
  const content = make('div', 'quoted-collapse__content')
  const body = make('div', 'quoted-collapse__body')
  if (header) content.append(header)
  content.append(body)
  card.append(summary, content)
  nodes[0].before(card)
  body.append(...nodes)
}

/** Take the From / Date / Subject / To rows out of a mail forwarded with
 *  Unkai (see `forwardedMailHtml` in `inviteHtml.ts`), as a table. */
function extractForwardedHeader(el: Element): Element | undefined {
  const doc = el.ownerDocument
  const header = doc.createElement('div')
  header.className = 'quoted-collapse__header'
  for (const row of Array.from(el.children)) {
    const text = (row.textContent ?? '').trim()
    const isDelimiter = /^-{5,}\s*forwarded message\s*-{5,}$/i.test(text)
    const label = /^(From|Date|Subject|To|Cc):\s*/i.exec(text)
    if (!isDelimiter && !(label && row.querySelector('b'))) break
    row.remove()
    if (isDelimiter || !label) continue
    const field = doc.createElement('div')
    field.className = 'quoted-collapse__field'
    const parts = [
      ['quoted-collapse__label', label[1]],
      ['quoted-collapse__value', text.slice(label[0].length)],
    ]
    for (const [className, value] of parts) {
      const part = doc.createElement('span')
      part.className = className
      part.textContent = value
      field.append(part)
    }
    header.append(field)
  }
  return header.hasChildNodes() ? header : undefined
}

/** `start` and the matching elements right after it.  Some programs split
 *  one quote into several, e.g. one for the headers and one for the text. */
function collectRun(start: Element, matches: (el: Element) => boolean): ChildNode[] {
  const run: ChildNode[] = [start]
  for (let node = start.nextSibling; node; node = node.nextSibling) {
    if (node instanceof Element) {
      if (!matches(node) && hasVisibleContent(node)) break
    } else if (node.nodeType === Node.TEXT_NODE && (node.textContent ?? '').trim()) {
      break
    }
    run.push(node)
  }
  return run
}

function foldAll(doc: Document, selector: string) {
  for (const el of Array.from(doc.querySelectorAll(selector))) {
    if (isInCard(el) || !hasVisibleContent(el)) continue
    const run = collectRun(el, (other) => other.matches(selector))
    wrapInCard(run, looksForwarded(plainText(run)))
  }
}

/** The block (directly below the body) that holds the line
 *  "---------- Forwarded message ----------", outside of any card. */
function findForwardedDelimiter(doc: Document): Element | null {
  const walker = doc.createTreeWalker(doc.body, NodeFilter.SHOW_TEXT)
  while (walker.nextNode()) {
    const text = walker.currentNode as Text
    if (!/-{5}\s*forwarded message\s*-{5}/i.test(text.data)) continue
    let block = text.parentElement
    if (!block || block === doc.body) continue
    if (isInCard(block)) return null
    while (block.parentElement && block.parentElement !== doc.body) block = block.parentElement
    return block
  }
  return null
}

/** Open the cards if they are what the mail is about: there is next to
 *  nothing around them, or only the introduction of a forward. */
function openIfMainContent(doc: Document) {
  const cards = Array.from(doc.querySelectorAll('details.quoted-collapse'))
  if (cards.length === 0) return
  let outside = ''
  const walker = doc.createTreeWalker(doc.body, NodeFilter.SHOW_ALL, (node) =>
    node instanceof Element && node.matches('details.quoted-collapse')
      ? NodeFilter.FILTER_REJECT
      : NodeFilter.FILTER_ACCEPT,
  )
  while (walker.nextNode()) {
    if (walker.currentNode instanceof Text) outside += walker.currentNode.data
  }
  outside = outside.replace(/\s+/g, ' ').trim()
  const inside = cards.reduce((sum, card) => sum + plainText([card]).length, 0)
  const total = outside.length + inside
  if (
    outside.length < 60 ||
    (outside.length < 500 && looksForwarded(outside)) ||
    (total > 100 && inside / total >= 0.85)
  ) {
    for (const card of cards) card.setAttribute('open', '')
  }
}

/** Fold every quote in a document that is not on screen. */
export function foldQuotedBlocks(doc: Document) {
  // Our own markup first, it says exactly what it is.
  for (const el of Array.from(doc.querySelectorAll('div[data-unkai-block="forwarded-mail"]'))) {
    if (isInCard(el) || !hasVisibleContent(el)) continue
    wrapInCard([el], true, extractForwardedHeader(el))
  }
  for (const el of Array.from(doc.querySelectorAll('div[data-unkai-block="quoted-history"]'))) {
    if (isInCard(el) || !hasVisibleContent(el)) continue
    wrapInCard([el], false)
  }

  // Apple Mail, Thunderbird and others.
  foldAll(doc, 'blockquote[type="cite" i]')
  // Webmail.
  foldAll(doc, 'div.gmail_quote, div.gmail_quote_container')

  // Thunderbird: "On …, … wrote:" next to the quote.
  for (const prefix of Array.from(doc.querySelectorAll('div.moz-cite-prefix'))) {
    const quote = prefix.nextElementSibling
    if (isInCard(prefix) || quote?.localName !== 'blockquote') continue
    if (!hasVisibleContent(prefix) && !hasVisibleContent(quote)) continue
    wrapInCard([prefix, quote], looksForwarded(plainText([prefix, quote])))
  }

  // Everything after the usual line, if nothing marks the forward.
  const start = findForwardedDelimiter(doc)
  if (start) {
    const rest: ChildNode[] = []
    for (let node: ChildNode | null = start; node; node = node.nextSibling) rest.push(node)
    if (rest.some((node) => node instanceof Element && hasVisibleContent(node))) wrapInCard(rest, true)
  }

  openIfMainContent(doc)
}
