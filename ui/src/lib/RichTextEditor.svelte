<script lang="ts" module>
  // Module-scope cache for the system font list (#142).  Shared
  // across every RichTextEditor instance in the session so
  // re-opening compose doesn't re-pay the IPC cost.  Filled by
  // the first instance that resolves `list_system_fonts`; the
  // backend cache itself is warmed at app startup, so this ends
  // up being a single ~1ms IPC for the lifetime of the app.
  let systemFontsCache = $state<string[]>([])
</script>

<script lang="ts">
  /**
   * RichTextEditor — Tiptap-based WYSIWYG editor for composing emails.
   *
   * One row of formatting controls; what needs more room (font,
   * paragraph style, table, link, image, emoji) opens from there.
   *
   * The editor exposes its HTML content reactively via `onchange` so the
   * parent (Compose) can read it at send time.
   */

  import { anchorRect, layoutViewport, visualDeltaToLayout, visualToLayoutRatio } from './coords'
  import { onDestroy, onMount } from 'svelte'
  import { createEditor, EditorContent } from 'svelte-tiptap'
  import { Node as TiptapNode, mergeAttributes, type Editor } from '@tiptap/core'
  import { DOMSerializer } from '@tiptap/pm/model'
  import StarterKit from '@tiptap/starter-kit'
  import Underline from '@tiptap/extension-underline'
  import Link from '@tiptap/extension-link'
  import Image from '@tiptap/extension-image'
  import { sanitizeMailHtml } from './mailHtml'
  import { BLOCKED_IMAGE, blockRemoteContent, isRemoteAddress } from './remoteContent'
  import RemoteImagesBanner from './RemoteImagesBanner.svelte'
  import TextAlign from '@tiptap/extension-text-align'
  import Placeholder from '@tiptap/extension-placeholder'
  import { TextStyle } from '@tiptap/extension-text-style'
  import { FontFamily } from '@tiptap/extension-font-family'
  import Color from '@tiptap/extension-color'
  import Highlight from '@tiptap/extension-highlight'
  import { Table } from '@tiptap/extension-table'
  import TableRow from '@tiptap/extension-table-row'
  import TableCell from '@tiptap/extension-table-cell'
  import TableHeader from '@tiptap/extension-table-header'
  import Mention from '@tiptap/extension-mention'
  import type { Range } from '@tiptap/core'
  import Avatar from './Avatar.svelte'
  import EmojiPicker from './EmojiPicker.svelte'
  import { prepareEmojis } from './emoji/emojiSupport'
  import FileTypeIcon from './FileTypeIcon.svelte'
  import Icon, { type IconName } from './Icon.svelte'
  import { m } from '../paraglide/messages'
  import { getLocale } from '../paraglide/runtime'
  import { thumbUrlSync } from './AttachmentThumb.svelte'
  import * as api from './api'
  import { webAddress } from './links'

  /**
   * Imperative handle the parent gets via `onready`. Tiptap is
   * stateful and managed inside this component, so the parent can't
   * just reassign `content` and expect the editor to follow. Instead
   * we hand back targeted operations the parent might need.
   */
  export interface EditorApi {
    /** Append raw HTML to the end of the document. Used by Compose
     *  to drop in Nextcloud share links without disturbing the user's
     *  cursor or undo history. */
    appendHtml: (html: string) => void
    /** Replace the entire document with the given HTML. Used by
     *  Compose to swap the active signature when the user picks a
     *  different From: account — caller is responsible for passing
     *  the *full* new body, not a diff. */
    setHtml: (html: string) => void
    /** Insert an image at the current selection. Used by the "insert
     *  from Nextcloud" flow: the parent opens the file picker,
     *  downloads bytes, converts to a data URL, and calls this. */
    insertImage: (src: string) => void
    /** Insert HTML at the **top** of the user's sign-off region.
     *
     *  The signoff region is everything between the lead-spacer
     *  typing area and the signature (a `<p>` whose text starts
     *  with the RFC 3676 `-- ` separator).  New blocks stack
     *  *above* any existing `unkaiBlock` cards already sitting in
     *  that region, so a freshly inserted share-link paragraph
     *  isn't buried beneath a previously inserted meeting card
     *  (#320 follow-up).  Falls back to just-above-signature when
     *  the region is empty, then to just-above the first
     *  `unkaiBlock` overall (signature absent → quoted-history is
     *  the only landmark), then to appending at the end (fresh
     *  compose).  Used by Compose's mid-compose meeting / Talk /
     *  Nextcloud-share block injection — all three want the same
     *  landing zone. */
    insertAboveSignature: (html: string) => void
    /** Exchange cards that are already in the document, in one undo
     *  step.  `change` gets the HTML of every `unkaiBlock` of the kinds
     *  asked for and returns the new HTML, or null to leave it. */
    replaceBlocks: (kinds: string[], change: (html: string) => string | null) => void
  }

  interface Props {
    /** Initial HTML content (e.g. quoted reply body). */
    content?: string
    /** Load the remote images of a quoted mail.  Off by default; the
     *  user can turn it on in the editor.  Only about what is on
     *  screen: `onchange` always reports the original addresses. */
    showRemoteImages?: boolean
    /** `content` is a finished mail (a draft), so images outside of the
     *  quote can be from someone else, too. */
    foreignContent?: boolean
    /** Placeholder text shown when the editor is empty. */
    placeholder?: string
    /** Fires on every content change with the current HTML. */
    onchange?: (html: string) => void
    /** Fires once the editor instance is ready, handing over a small
     *  imperative API for operations the parent can't drive via props. */
    onready?: (api: EditorApi) => void
    /** If set, the "insert image from Nextcloud" toolbar button calls
     *  this instead of prompting for a URL. The parent is expected to
     *  mount the `NextcloudFilePicker` and hand the picked image's
     *  data URL back via `editorApi.insertImage`. When not provided
     *  the button falls back to the plain URL prompt so embedders
     *  without Nextcloud (tests, future standalone usage) still work. */
    onrequestncimage?: () => void
    /** Async query for the `@` contact picker. Returns two parallel
     *  lists — `participants` (currently in To/Cc/Bcc) shown above the
     *  divider, `others` (rest of the address book matching `query`)
     *  below. The popup wires the keyboard / click → `oncontactpicked`. */
    oncontactquery?: (query: string) => Promise<{
      participants: ContactSuggestion[]
      others: ContactSuggestion[]
    }>
    /** Fires after a `@` contact mention has been inserted. Compose
     *  uses this to add the contact to Cc when the email isn't
     *  already on To/Cc/Bcc — keeps the recipient list and the
     *  body's mentions in sync. */
    oncontactpicked?: (contact: ContactSuggestion) => void
    /** Live attachment list for the `/` reference picker. Each entry
     *  needs `content_id` (the cid: target) and `filename`. The
     *  editor reads this snapshot at every keystroke of the picker —
     *  no separate event needed when the parent's attachments
     *  change. */
    attachmentsForRef?: AttachmentRef[]
    /** Where the formatting row sits.  Compose has it below the text and
     *  can hide it. */
    toolbar?: 'top' | 'bottom' | 'none'
    /** At the right end of the formatting row. */
    actionsTrailing?: import('svelte').Snippet
    /** Scrolls with the text, below it (the attachments of a mail). */
    below?: import('svelte').Snippet
  }

  /** A row in the `@` contact picker. */
  export interface ContactSuggestion {
    /** Stable key — typically the email. */
    id: string
    /** Display name shown in the chip and the popup. */
    label: string
    /** Email address used in the mailto: href and plain-text
     *  serialization. */
    email: string
    /** Optional avatar URL (e.g. `api.platform.assetUrl(id, 'contact-photo')`). */
    photoUrl?: string | null
    /** Optional secondary line in the popup row (e.g. organization). */
    hint?: string | null
  }

  /** A row in the `/` attachment picker. */
  export interface AttachmentRef {
    /** RFC 2392 Content-ID, used as the `cid:` target on the
     *  inserted link. Stamped at attachment-pick time in Compose. */
    content_id: string
    filename: string
    /** MIME type — drives the per-format icon in the `/` picker
     *  popup.  Optional so older callers (and the picker's
     *  parseHTML round-trip) keep working without it. */
    content_type?: string
    /** Raw bytes of the attachment, when available — Compose
     *  always has them in memory so we can render an inline
     *  image / video thumbnail in the picker dropdown.  Omitted
     *  for non-Compose callers (the picker then falls back to
     *  the typed icon). */
    data?: Uint8Array
  }
  let {
    showRemoteImages = false,
    foreignContent = false,
    content = '',
    placeholder = m.editor_placeholder(),
    onchange,
    onready,
    onrequestncimage,
    oncontactquery,
    oncontactpicked,
    attachmentsForRef = [],
    toolbar = 'top',
    actionsTrailing,
    below,
  }: Props = $props()

  // \u2500\u2500 Inline `@` and `/` picker state \u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500\u2500
  // Tiptap's suggestion plugin owns the trigger detection and
  // emits lifecycle hooks; we mirror the relevant bits into Svelte
  // state so the popup renders declaratively below the editor.
  // Two independent slots so `@` and `/` can't both be open at once
  // wins out by sharing `pickerKey` \u2014 only one is mounted at a time.
  /** A style attribute, see `anchorBelow`. */
  type PickerPosition = string
  interface MentionPickerState {
    visible: boolean
    items: ContactSuggestion[]
    /** Number of `participants` items at the head of `items`. The
     *  popup draws a divider after `participantsCount - 1` so the
     *  user can tell "already on this mail" from "rest of the
     *  address book". Zero = no divider. */
    participantsCount: number
    selectedIndex: number
    position: PickerPosition
    command: ((c: ContactSuggestion) => void) | null
  }
  let mentionPicker = $state<MentionPickerState>({
    visible: false,
    items: [],
    participantsCount: 0,
    selectedIndex: 0,
    position: '',
    command: null,
  })

  interface AttachmentPickerState {
    visible: boolean
    items: AttachmentRef[]
    selectedIndex: number
    position: PickerPosition
    command: ((a: AttachmentRef) => void) | null
  }
  let attachmentPicker = $state<AttachmentPickerState>({
    visible: false,
    items: [],
    selectedIndex: 0,
    position: '',
    command: null,
  })
  /** Compute the popup anchor from the trigger char's bounding
   *  rect. Clamped to the viewport so a `@` typed near the right
   *  edge of the modal doesn't push the popup off-screen. */
  /** The most a picker grows to (`max-h-72`). */
  const PICKER_HEIGHT = 288
  function anchorBelow(rect: DOMRect | null | undefined): PickerPosition {
    if (!rect) return 'left: 8px; top: 8px'
    const gap = 4
    // Tiptap hands us a visual-space DOMRect — convert into the
    // fixed-position (layout) space the popup is styled in.
    const ratio = visualToLayoutRatio()
    const vp = layoutViewport()
    const left = Math.max(8, Math.min(rect.left * ratio, vp.width - 320))
    // Compose sits at the bottom of the window, so the list often has more
    // room above the text.
    const above = rect.top * ratio - gap
    const below = vp.height - rect.bottom * ratio - gap
    return below < PICKER_HEIGHT && above > below
      ? `left: ${left}px; bottom: ${vp.height - above}px`
      : `left: ${left}px; top: ${rect.bottom * ratio + gap}px`
  }

  /** Forward editor keystrokes to the visible picker (arrows /
   *  enter / tab / escape) and return whether we consumed them.
   *  Tiptap suggestion uses the boolean to decide whether to let
   *  the keystroke fall through to the editor. Each picker has
   *  its own handler because they own different state slots, but
   *  both share the same key-mapping. */
  function handleMentionKey(event: KeyboardEvent): boolean {
    const len = mentionPicker.items.length
    if (len === 0) return event.key === 'Escape'
    if (event.key === 'ArrowDown') {
      mentionPicker.selectedIndex = (mentionPicker.selectedIndex + 1) % len
      return true
    }
    if (event.key === 'ArrowUp') {
      mentionPicker.selectedIndex =
        (mentionPicker.selectedIndex - 1 + len) % len
      return true
    }
    if (event.key === 'Enter' || event.key === 'Tab') {
      const item = mentionPicker.items[mentionPicker.selectedIndex]
      if (item && mentionPicker.command) mentionPicker.command(item)
      return true
    }
    return event.key === 'Escape'
  }
  function handleAttachmentKey(event: KeyboardEvent): boolean {
    const len = attachmentPicker.items.length
    if (len === 0) return event.key === 'Escape'
    if (event.key === 'ArrowDown') {
      attachmentPicker.selectedIndex = (attachmentPicker.selectedIndex + 1) % len
      return true
    }
    if (event.key === 'ArrowUp') {
      attachmentPicker.selectedIndex =
        (attachmentPicker.selectedIndex - 1 + len) % len
      return true
    }
    if (event.key === 'Enter' || event.key === 'Tab') {
      const item = attachmentPicker.items[attachmentPicker.selectedIndex]
      if (item && attachmentPicker.command) attachmentPicker.command(item)
      return true
    }
    return event.key === 'Escape'
  }

  // ── Remote images ──────────────────────────────────────────
  //
  // A quoted mail can hold tracking images.  The document keeps their
  // addresses, because the recipient should get the mail as it was, but
  // the screen only shows them if the user wants that.

  // svelte-ignore state_referenced_locally
  let remoteShown = $state(showRemoteImages)
  let remoteHidden = $state(false)
  const remoteRenderers = new Set<(show: boolean) => boolean>()

  /** Run `render` now and again when the user asks for the images.  It
   *  returns whether it had to hide something.  Returns a function that
   *  ends this. */
  function renderRemote(render: (show: boolean) => boolean): () => void {
    if (render(remoteShown)) remoteHidden = true
    remoteRenderers.add(render)
    return () => remoteRenderers.delete(render)
  }

  function showRemote() {
    remoteShown = true
    remoteHidden = false
    for (const render of remoteRenderers) render(true)
  }

  /** Like `editor.getHTML()`, but built in a document that is not on
   *  screen.  Tiptap uses the page itself, and there the browser loads
   *  every image of a quote again with each key press. */
  function currentHtml(e: Editor): string {
    const doc = document.implementation.createHTMLDocument('')
    const box = doc.createElement('div')
    DOMSerializer.fromSchema(e.schema).serializeFragment(
      e.state.doc.content,
      { document: doc },
      box,
    )
    return box.innerHTML
  }

  // ── UnkaiBlock — atom node for embedded styled HTML blocks ─
  //
  // Tiptap's StarterKit schema unwraps generic <div> wrappers and
  // strips inline styles, so the modern invite cards + the muted
  // "previous conversation" block (#195) couldn't survive a round
  // trip through the editor. UnkaiBlock recognises any element
  // carrying `data-unkai-block="<kind>"`, captures its full
  // outerHTML into the node attribute, and renders it as a
  // contentEditable=false NodeView. The editor displays the
  // styled card verbatim; `currentHtml()` re-emits the
  // original markup for sending.
  //
  // The atom flag means the user can select-and-delete the
  // entire block with one Backspace — no separate × button
  // needed. Replaces the previous "out-of-editor preview"
  // approach with true in-editor WYSIWYG.
  //
  // (No image-URL swap any more: the chrome doesn't carry an
  // `<img>` because mail clients ate both the remote URL and
  // the inline data URI versions, leaving recipients with a
  // broken-icon. Brand header is typography-only now, so the
  // editor and the recipient see exactly the same thing.)
  const UnkaiBlock = TiptapNode.create({
    name: 'unkaiBlock',
    group: 'block',
    atom: true,
    selectable: true,
    draggable: false,
    parseHTML() {
      return [
        {
          tag: 'div[data-unkai-block]',
          getAttrs: (el) => {
            const dom = el as HTMLElement
            // The block is inserted into the page as it is, and it can
            // hold a quoted mail or pasted content.
            return { html: sanitizeMailHtml(dom.outerHTML), kind: dom.getAttribute('data-unkai-block') }
          },
        },
      ]
    },
    addAttributes() {
      return {
        html: { default: '' },
        kind: { default: '' },
      }
    },
    renderHTML({ node }) {
      // Rehydrate the original element from the stored HTML so
      // `currentHtml()` round-trips the full styled markup back out
      // for the recipient. Falls back to a bare wrapper if the
      // attribute somehow got cleared (defensive).
      const html = (node.attrs as { html: string }).html
      if (html) {
        const tmpl = document.createElement('template')
        tmpl.innerHTML = html
        const root = tmpl.content.firstElementChild
        if (root instanceof HTMLElement) return root
      }
      return [
        'div',
        mergeAttributes({
          'data-unkai-block': (node.attrs as { kind: string }).kind || '',
        }),
      ]
    },
    addNodeView() {
      return ({ node }) => {
        const dom = document.createElement('div')
        dom.className = 'foreign-html'
        dom.setAttribute('contenteditable', 'false')
        dom.style.userSelect = 'none'
        const stop = renderRemote((show) => {
          // Not on screen yet, so nothing loads before it is blocked.
          const template = document.createElement('template')
          template.innerHTML = (node.attrs as { html: string }).html
          const blocked = !show && blockRemoteContent(template.content)
          dom.replaceChildren(template.content)
          return blocked
        })
        return { dom, destroy: stop }
      }
    },
  })

  // svelte-ignore state_referenced_locally
  const editor = createEditor({
    extensions: [
      UnkaiBlock,
      StarterKit.configure({
        heading: { levels: [1, 2, 3] },
        // Tiptap 3 renamed `History` to `UndoRedo`. `newGroupDelay`
        // groups consecutive keystrokes inside a 500ms window into
        // one undo unit — Ctrl-Z then undoes a word (not a single
        // character), which is what every modern editor does.
        undoRedo: { newGroupDelay: 500 },
        // StarterKit ships its own Link + Underline; disable
        // them so the explicit `Link.extend(...)` and the
        // standalone `Underline` import below don't register a
        // second copy ("Duplicate extension names found:
        // ['link', 'underline']" in the console).
        link: false,
        underline: false,
      }),
      Underline,
      // Extend the Link mark so every rendered <a> carries a `title`
      // attribute equal to its href. Browsers show `title` as a native
      // tooltip on hover, which lets the user preview where a link
      // actually leads — important both for reviewing what we just
      // pasted and for spotting phishing-style "click here" anchors
      // whose visible text differs from the real destination.
      Link.extend({
        renderHTML({ HTMLAttributes }) {
          const href = (HTMLAttributes as { href?: string }).href
          return [
            'a',
            mergeAttributes(
              this.options.HTMLAttributes,
              HTMLAttributes,
              href ? { title: href } : {},
            ),
            0,
          ]
        },
      }).configure({
        openOnClick: false,
        // Auto-promote pasted / typed URLs into real anchors so
        // the receiving side's URLhaus check (#165) sees them
        // as `<a href>` rather than plain text — and so the
        // sender benefits from the same hover-tooltip behaviour
        // we add for explicitly-inserted links.
        autolink: true,
        HTMLAttributes: { target: '_blank', rel: 'noopener noreferrer' },
      }),
      // Image extended with drag-to-resize. A plain `<img>` doesn't
      // expose a native resize affordance, so we:
      //   1. add optional `width` / `height` attributes that parse
      //      from and render into the HTML, so sizes round-trip
      //      through save/open/send,
      //   2. plug in a NodeView that renders a wrapper span around
      //      the `<img>` with a small bottom-right corner handle;
      //      dragging the handle resizes the image in real time
      //      and commits the final width as an attr on pointer-up.
      // The NodeView is plain DOM (no Svelte NodeView wrapper) so
      // it stays under 80 lines and doesn't drag Svelte runtime
      // into ProseMirror's view layer.
      Image.extend({
        addAttributes() {
          return {
            ...this.parent?.(),
            width: {
              default: null,
              parseHTML: (el) => {
                const w = el.getAttribute('width')
                if (w && /^\d+$/.test(w)) return parseInt(w, 10)
                return null
              },
              renderHTML: (attrs) =>
                attrs.width ? { width: String(attrs.width) } : {},
            },
            height: {
              default: null,
              parseHTML: (el) => {
                const h = el.getAttribute('height')
                if (h && /^\d+$/.test(h)) return parseInt(h, 10)
                return null
              },
              renderHTML: (attrs) =>
                attrs.height ? { height: String(attrs.height) } : {},
            },
          }
        },
        addNodeView() {
          return ({ node, editor: ed, getPos }) => {
            const wrap = document.createElement('span')
            wrap.className = 'ev-resizable-img'
            wrap.style.display = 'inline-block'
            wrap.style.position = 'relative'
            wrap.style.maxWidth = '100%'

            const img = document.createElement('img')
            const src: string = node.attrs.src ?? ''
            const stop = renderRemote((show) => {
              const blocked = !show && foreignContent && isRemoteAddress(src)
              img.src = blocked ? BLOCKED_IMAGE : src
              return blocked
            })
            img.alt = node.attrs.alt ?? ''
            if (node.attrs.width) img.style.width = `${node.attrs.width}px`
            img.style.maxWidth = '100%'
            img.style.height = 'auto'
            img.style.display = 'block'
            wrap.appendChild(img)

            const handle = document.createElement('span')
            handle.className = 'ev-resize-handle'
            handle.setAttribute('aria-hidden', 'true')
            // The corner measures itself against the image through this.
            const frame = document.createElement('span')
            frame.className = 'ev-resize-frame'
            frame.appendChild(handle)
            wrap.appendChild(frame)

            handle.addEventListener('pointerdown', (e) => {
              e.preventDefault()
              e.stopPropagation()
              const startX = e.clientX
              const startWidth = img.offsetWidth || img.naturalWidth || 200
              let latestWidth = startWidth
              const onMove = (ev: PointerEvent) => {
                // Delta in layout pixels — the width attribute is
                // layout-space, so a raw client-coordinate delta
                // would out- or under-run the cursor while the
                // UI-scale zoom (#191) is active.
                latestWidth = Math.max(50, startWidth + visualDeltaToLayout(ev.clientX - startX))
                img.style.width = `${latestWidth}px`
              }
              const onUp = () => {
                window.removeEventListener('pointermove', onMove)
                window.removeEventListener('pointerup', onUp)
                const pos = typeof getPos === 'function' ? getPos() : null
                if (pos == null) return
                // Commit the final width as an attribute so it
                // round-trips through save/send. `setNodeSelection`
                // puts the cursor on the node so `updateAttributes`
                // lands on the right one.
                ed.chain()
                  .setNodeSelection(pos)
                  .updateAttributes('image', { width: Math.round(latestWidth) })
                  .run()
              }
              window.addEventListener('pointermove', onMove)
              window.addEventListener('pointerup', onUp)
            })

            return {
              dom: wrap,
              update(updatedNode) {
                // Reject updates of a different type so ProseMirror
                // falls back to full re-render; accept same-type
                // updates and re-sync the width.
                if (updatedNode.type.name !== 'image') return false
                if (updatedNode.attrs.src !== src) return false
                img.alt = updatedNode.attrs.alt ?? ''
                if (updatedNode.attrs.width) {
                  img.style.width = `${updatedNode.attrs.width}px`
                } else {
                  img.style.width = ''
                }
                return true
              },
              destroy: stop,
            }
          }
        },
      }).configure({
        inline: true,
        // #248 — without this, Tiptap's `parseHTML` strips
        // `<img src="data:…">` on re-mount, so any inline-encoded
        // image (signature builder, NC files attached as data URLs,
        // pasted screenshots) vanishes the second time the editor
        // opens against the same body.  In-memory Compose hides
        // this because the editor never re-parses its own
        // `getHTML()`; the signature panel exposes it because the
        // settings tab unmounts + remounts on every visit.
        allowBase64: true,
      }),
      TextAlign.configure({ types: ['heading', 'paragraph'] }),
      // svelte-ignore state_referenced_locally
      Placeholder.configure({ placeholder }),
      // TextStyle is the mark that FontFamily / Color attach to;
      // the extensions are cumulative — adding more marks here
      // doesn't invalidate existing content.
      TextStyle,
      FontFamily,
      Color,
      Highlight.configure({ multicolor: true }),
      Table.configure({ resizable: true }),
      TableRow,
      // Extend TableCell with a backgroundColor attribute so the
      // toolbar's cell-colour picker has somewhere to write.  The
      // attr round-trips via inline `style="background-color: …"`,
      // which every mail client renders correctly without needing
      // a class-based stylesheet on the recipient side.
      TableCell.extend({
        addAttributes() {
          return {
            ...this.parent?.(),
            backgroundColor: {
              default: null,
              parseHTML: (el: HTMLElement) =>
                el.style.backgroundColor || null,
              renderHTML: (attrs: Record<string, unknown>) => {
                const c = attrs.backgroundColor
                if (!c) return {}
                return { style: `background-color: ${c}` }
              },
            },
          }
        },
      }),
      TableHeader,
      // ── `@` contact mention ────────────────────────────────
      // Renamed from the default `mention` so it can coexist with
      // the `/` attachment-ref extension below (Tiptap's Mention is
      // a single Node type — to register two we extend twice with
      // different `name`s).
      //
      // Wire format (#93): mailto-anchor wrapping the pill, plus
      // *inline* styles that mirror our editor's Tailwind look.
      // Most mail clients strip `class=` and external CSS but
      // keep `style` attrs and `title` tooltips, so recipients
      // see a styled pill + can hover to read the full address.
      // The `data-contact-mention` marker survives the round-trip
      // so a Unkai reply re-parses our own pills.
      Mention.extend({
        name: 'contactMention',
        renderHTML({ node, HTMLAttributes }) {
          const email = node.attrs.id ?? ''
          const label = node.attrs.label ?? email
          return [
            'a',
            {
              ...HTMLAttributes,
              href: `mailto:${email}`,
              title: label && email && label !== email ? `${label} <${email}>` : email,
              style:
                'display:inline-block;padding:0 4px;border-radius:4px;' +
                'background:rgba(59,130,246,0.12);color:#1d4ed8;' +
                'text-decoration:none;font-weight:500;',
            },
            `@${label}`,
          ]
        },
        // Plain-text serialization: feed `body_text` an RFC-style
        // address rather than just the bare display name so the
        // text-only fallback still tells a recipient who Alice is.
        renderText({ node }) {
          const label = node.attrs.label ?? node.attrs.id ?? ''
          const email = node.attrs.id ?? ''
          if (label && email && label !== email) return `${label} <${email}>`
          return email || label
        },
        parseHTML() {
          return [
            {
              tag: 'a[data-contact-mention]',
              getAttrs: (el) => {
                const href = (el as HTMLElement).getAttribute('href') ?? ''
                const email = href.replace(/^mailto:/, '')
                const text = (el as HTMLElement).textContent ?? ''
                const label = text.replace(/^@/, '') || email
                return { id: email, label }
              },
            },
          ]
        },
      }).configure({
        // Backspace deletes the whole mention node without re-
        // inserting the trigger character — without this, a
        // user removing a contact pill ends up with a stray `@`
        // glyph after the deletion.
        deleteTriggerWithBackspace: true,
        HTMLAttributes: {
          'data-contact-mention': '',
          class:
            'inline-block px-1 rounded bg-(--uk-soft) text-accent-text no-underline',
        },
        suggestion: {
          char: '@',
          // `items` is called every time the query changes. We
          // delegate to the parent's `oncontactquery` (Compose hands
          // back the merged participants + address-book list) and
          // stash `participantsCount` on the array so the popup
          // hooks can read it back without changing Tiptap's
          // expected return shape.
          items: async ({ query }) => {
            if (!oncontactquery) return []
            const { participants, others } = await oncontactquery(query)
            const merged = [...participants, ...others]
            ;(merged as unknown as { __pcount: number }).__pcount = participants.length
            return merged
          },
          command: ({ editor, range, props }) => {
            const c = props as ContactSuggestion
            editor
              .chain()
              .focus()
              .insertContentAt(range, [
                { type: 'contactMention', attrs: { id: c.email, label: c.label } },
                { type: 'text', text: ' ' },
              ])
              .run()
            oncontactpicked?.(c)
          },
          render: () => ({
            onStart: (props) => {
              const items = props.items as ContactSuggestion[]
              const pcount =
                (items as unknown as { __pcount?: number }).__pcount ?? 0
              mentionPicker.items = items
              mentionPicker.participantsCount = pcount
              mentionPicker.selectedIndex = 0
              mentionPicker.command = (c) =>
                (props.command as (data: ContactSuggestion) => void)(c)
              mentionPicker.position = anchorBelow(props.clientRect?.())
              mentionPicker.visible = true
            },
            onUpdate: (props) => {
              const items = props.items as ContactSuggestion[]
              const pcount =
                (items as unknown as { __pcount?: number }).__pcount ?? 0
              mentionPicker.items = items
              mentionPicker.participantsCount = pcount
              mentionPicker.selectedIndex = 0
              mentionPicker.command = (c) =>
                (props.command as (data: ContactSuggestion) => void)(c)
              mentionPicker.position = anchorBelow(props.clientRect?.())
            },
            onKeyDown: ({ event }) => handleMentionKey(event),
            onExit: () => {
              mentionPicker.visible = false
              mentionPicker.items = []
              mentionPicker.command = null
            },
          }),
        },
      }),

      // ── `/` attachment reference ───────────────────────────
      // Same Mention machinery, different node + char + render.
      //
      // Wire format (#93): cid-anchor + inline styles + a title
      // tooltip identifying it as an attachment.  Clients that
      // resolve `cid:` (including our own renderer) get a direct
      // jump to the part; clients that strip `cid:` URLs still
      // show a styled "🖇️ filename (attached)" badge and the file
      // is in the message's attachment tray anyway.
      //
      // The plain-text fallback annotates the filename with
      // "(attached)" so a recipient reading the text/plain part
      // immediately knows the reference points at the attachment
      // tray, not a missing inline link.
      Mention.extend({
        name: 'attachmentRef',
        // Render as <a href="cid:..."> so Unkai's own reader
        // (`prepareMail` in shownMail.ts) picks it up the same way
        // it always did — by matching cid: anchors and routing
        // their click to the attachment via `data-unkai-cid`.
        // The data-* attrs (data-cid, data-filename,
        // data-attachment-ref) ride along for the new robust
        // click handler and as a cross-client identifier.
        // Cross-client trade-off: clients that strip `cid:` may
        // surface a "can't open cid:..." error if the user
        // *clicks* the link.  The visible badge + filename is
        // the part those recipients are meant to read; the
        // hyperlink is purely a Unkai affordance.
        renderHTML({ node, HTMLAttributes }) {
          const cid = node.attrs.id ?? ''
          const label = node.attrs.label ?? cid
          // Render an inline-styled file-type badge + filename
          // instead of a leading emoji.  A coloured rounded box
          // with the format code (PDF/DOC/XLS/PPT/CSV/ZIP) in
          // bold survives every major MUA's content sanitiser
          // because it's just <span style="..."> — no <svg>, no
          // class names, no external CSS.  Recipients on any
          // major mail client get a typed-icon look close to
          // what they'd see in a file explorer.
          //
          // `data-label` carries the filename verbatim so a
          // round-trip back into Tiptap recovers it without
          // having to slice the badge out of textContent.
          const ext = label.includes('.')
            ? label.slice(label.lastIndexOf('.') + 1).toLowerCase()
            : ''
          let badgeText = 'FILE'
          let badgeBg = '#64748b' // slate
          if (ext === 'pdf') {
            badgeText = 'PDF'
            badgeBg = '#e11d48' // rose
          } else if (
            ['doc', 'docx', 'docm', 'dot', 'dotx', 'dotm', 'odt', 'ott', 'rtf'].includes(ext)
          ) {
            badgeText = 'DOC'
            badgeBg = '#2563eb' // blue
          } else if (['xls', 'xlsx', 'xlsm', 'xlt', 'xltx', 'xltm', 'ods', 'ots'].includes(ext)) {
            badgeText = 'XLS'
            badgeBg = '#059669' // emerald-600
          } else if (['csv', 'tsv'].includes(ext)) {
            badgeText = 'CSV'
            badgeBg = '#10b981' // emerald-500
          } else if (['ppt', 'pptx', 'pptm', 'pot', 'potx', 'potm', 'odp', 'otp'].includes(ext)) {
            badgeText = 'PPT'
            badgeBg = '#f59e0b' // amber
          } else if (['zip', '7z', 'rar', 'tar', 'gz', 'xz', 'bz2', 'tgz'].includes(ext)) {
            badgeText = 'ZIP'
            badgeBg = '#7c3aed' // violet
          } else if (['md', 'markdown', 'mdx', 'mkd'].includes(ext)) {
            badgeText = 'MD'
            badgeBg = '#0ea5e9' // sky
          } else if (
            ['jpg', 'jpeg', 'png', 'gif', 'webp', 'avif', 'bmp', 'tif', 'tiff', 'svg', 'heic', 'heif', 'ico'].includes(ext)
          ) {
            badgeText = (ext === 'jpeg' ? 'JPG' : ext.toUpperCase()).slice(0, 4)
            badgeBg = '#06b6d4' // cyan
          } else if (
            ['mp4', 'mkv', 'mov', 'avi', 'wmv', 'flv', 'webm', 'm4v', 'mpg', 'mpeg', '3gp'].includes(ext)
          ) {
            badgeText = ext.toUpperCase().slice(0, 4)
            badgeBg = '#ec4899' // pink
          } else if (
            ['mp3', 'flac', 'wav', 'ogg', 'm4a', 'aac', 'opus', 'wma', 'aiff', 'alac'].includes(ext)
          ) {
            badgeText = ext.toUpperCase().slice(0, 4)
            badgeBg = '#a855f7' // purple
          }
          // Body badge (#158 final): plain coloured pill.  The
          // document-mark experiment was disrupting the body
          // line height regardless of how we sized it, so we
          // keep the FileTypeIcon document treatment on the
          // chip strip (which has its own row) and use a
          // simple inline pill in flowing body text.  Same
          // colour palette so the format is still recognised
          // at a glance; pure inline-styled <span> so it
          // survives every MUA sanitiser and renders
          // identically across clients.
          const badgeStyle =
            'display:inline-block;min-width:2.4em;padding:1px 6px;margin-right:6px;' +
            `background:${badgeBg};color:#ffffff;` +
            'border-radius:4px;font-size:0.68em;font-weight:800;' +
            'font-family:ui-sans-serif,system-ui,-apple-system,sans-serif;' +
            'letter-spacing:0.05em;text-align:center;vertical-align:middle;' +
            'line-height:1.4;'
          return [
            'a',
            {
              ...HTMLAttributes,
              href: `cid:${cid}`,
              // i18n-ignore: part of the mail, the recipient reads it
              title: `Attached file: ${label}`,
              'data-label': label,
              'data-cid': cid,
              'data-filename': label,
              style:
                'display:inline-flex;align-items:center;padding:1px 8px 1px 3px;' +
                'border-radius:999px;background:rgba(120,120,120,0.10);' +
                'color:inherit;text-decoration:none;font-weight:500;',
            },
            ['span', { style: badgeStyle }, badgeText],
            label,
          ]
        },
        renderText({ node }) {
          const label = node.attrs.label ?? ''
          return label ? `${label} (attached)` : ''
        },
        parseHTML() {
          return [
            {
              // Match both the new <span> and the legacy <a>
              // shape so messages composed before the cid-anchor
              // → span migration still re-import correctly.
              tag: '[data-attachment-ref]',
              getAttrs: (el) => {
                const e = el as HTMLElement
                // Prefer `data-cid` (new), fall back to parsing
                // the legacy href="cid:..." attribute.
                const dataCid = e.getAttribute('data-cid')
                const href = e.getAttribute('href') ?? ''
                const id = dataCid || href.replace(/^cid:/, '')
                // `data-label` is the canonical recovery path
                // (set by renderHTML).  Older messages that
                // pre-date the badge still parse via textContent
                // with the leading badge code or emoji stripped.
                const dataLabel = e.getAttribute('data-label') ?? e.getAttribute('data-filename')
                if (dataLabel) return { id, label: dataLabel }
                const text = e.textContent ?? ''
                const label =
                  text
                    // Strip any 2–4 letter ALL-CAPS leader
                    // (PDF / DOC / XLS / CSV / PPT / ZIP / MD /
                    // JPG / PNG / SVG / TIFF / FILE / …) the
                    // wire-format renderer might have prepended.
                    .replace(/^[A-Z]{2,4}\s+/, '')
                    .replace(/^(?:🖇️|📕|📘|📗|📙|🗜️|📎|🔗)\s*/, '') || id
                return { id, label }
              },
            },
          ]
        },
      }).configure({
        // Backspace removes the whole reference node without
        // dropping a stray `/` glyph — same reasoning as the
        // contactMention configure block above.
        deleteTriggerWithBackspace: true,
        // Use a truthy marker value rather than the empty
        // string — some HTML serialisers drop empty-valued
        // attributes during round-trip, which would silently
        // break the MailView click handler that looks for
        // `[data-attachment-ref]`.
        HTMLAttributes: {
          'data-attachment-ref': 'true',
          class: 'inline-block text-accent-text underline',
        },
        suggestion: {
          char: '/',
          items: ({ query }) => {
            const q = query.trim().toLowerCase()
            return attachmentsForRef
              .filter((a) => a.content_id)
              .filter((a) => !q || a.filename.toLowerCase().includes(q))
              .slice(0, 8)
          },
          command: ({ editor, range, props }) => {
            // Tiptap types `props` as MentionNodeAttrs; we always
            // pass our own AttachmentRef shape from `items` above,
            // so the unknown-cast is the standard escape hatch.
            const a = props as unknown as AttachmentRef
            editor
              .chain()
              .focus()
              .insertContentAt(range, [
                { type: 'attachmentRef', attrs: { id: a.content_id, label: a.filename } },
                { type: 'text', text: ' ' },
              ])
              .run()
          },
          render: () => ({
            onStart: (props) => {
              attachmentPicker.items = props.items as unknown as AttachmentRef[]
              attachmentPicker.selectedIndex = 0
              attachmentPicker.command = props.command as unknown as (
                data: AttachmentRef,
              ) => void
              attachmentPicker.position = anchorBelow(props.clientRect?.())
              attachmentPicker.visible = true
            },
            onUpdate: (props) => {
              attachmentPicker.items = props.items as unknown as AttachmentRef[]
              attachmentPicker.selectedIndex = 0
              attachmentPicker.command = props.command as unknown as (
                data: AttachmentRef,
              ) => void
              attachmentPicker.position = anchorBelow(props.clientRect?.())
            },
            onKeyDown: ({ event }) => handleAttachmentKey(event),
            onExit: () => {
              attachmentPicker.visible = false
              attachmentPicker.items = []
              attachmentPicker.command = null
            },
          }),
        },
      }),
    ],
    // svelte-ignore state_referenced_locally
    content,
    onUpdate: ({ editor: e }) => {
      onchange?.(currentHtml(e))
    },
  })

  onDestroy(() => {
    $editor?.destroy()
  })

  // Hand the parent a small imperative API once the editor is live.
  // Tiptap's createEditor returns a Readable store that publishes the
  // instance asynchronously (after the DOM mounts), so we wait for the
  // first non-null value before firing onready.
  $effect(() => {
    const ed = $editor
    if (ed && onready) {
      onready({
        appendHtml: (html: string) => {
          // `insertContentAt(end)` keeps the user's selection where it
          // is — appending a paragraph at the document end is the
          // expected gesture for "append" rather than "insert here".
          ed.chain().insertContentAt(ed.state.doc.content.size, html).run()
        },
        setHtml: (html: string) => {
          // `emitUpdate: false` skips the `onUpdate` callback — the
          // caller already knows the new content (they passed it) and
          // we don't want to round-trip back through `onchange` and
          // re-trigger reactive effects watching `bodyHtml`.
          ed.commands.setContent(html, { emitUpdate: false })
        },
        insertImage: (src: string) => {
          // Run through `chain().focus()` so the editor takes focus
          // even if the insert was triggered from a modal in the
          // parent — otherwise Tiptap's selection can sit outside
          // the document and the image lands in the wrong place.
          ed.chain().focus().setImage({ src }).run()
        },
        insertAboveSignature: (html: string) => {
          // Single doc walk collects the two landmark positions
          // we need: the topmost `unkaiBlock` (any kind —
          // meeting / Talk / share-card or quoted-history) and
          // the signature paragraph.  RFC 3676 separator is
          // exactly `-- ` (dash-dash-space) on its own line;
          // Tiptap may strip the trailing space on parse so we
          // accept both `-- ` and a bare `--` paragraph as the
          // signature marker.
          let firstBlockPos: number | null = null
          let sigPos: number | null = null
          ed.state.doc.descendants((node, p) => {
            if (firstBlockPos === null && node.type.name === 'unkaiBlock') {
              firstBlockPos = p
            }
            if (sigPos === null && node.type.name === 'paragraph') {
              const text = node.textContent
              if (text === '--' || text.startsWith('-- ')) {
                sigPos = p
              }
            }
            return true
          })

          // Land at the top of the signoff region so new blocks
          // stack ABOVE previously inserted cards (a tiny share
          // link otherwise disappears beneath a big meeting card
          // — #320).  Cases:
          //
          //   - unkaiBlock sitting above sig (or sig absent) →
          //     insert at that block's position so the new
          //     content reads first.
          //   - sig present, no block above it → insert at sig
          //     position (first card in the signoff region).
          //   - neither found → append at end (fresh compose
          //     with no signature and no cards yet — the block
          //     lands below the lead-spacer typing area).
          let pos: number
          if (firstBlockPos !== null && (sigPos === null || firstBlockPos < sigPos)) {
            pos = firstBlockPos
          } else if (sigPos !== null) {
            pos = sigPos
          } else {
            pos = ed.state.doc.content.size
          }
          ed.chain().insertContentAt(pos, html).run()
        },
        replaceBlocks: (kinds, change) => {
          const { tr } = ed.state
          ed.state.doc.descendants((node, pos) => {
            if (node.type.name !== 'unkaiBlock' || !kinds.includes(node.attrs.kind)) return
            const html = change(node.attrs.html)
            // The size of an atom never changes, so later positions stay right.
            if (html !== null) tr.setNodeMarkup(pos, undefined, { ...node.attrs, html: sanitizeMailHtml(html) })
          })
          if (tr.docChanged) ed.view.dispatch(tr)
        },
      })
    }
  })

  // ── Toolbar helpers ─────────────────────────────────────────

  // ── Toolbar helpers ─────────────────────────────────────────
  // Each helper grabs the editor from the store at call time (not
  // capture time) so it's always the live instance.

  function cmd() {
    return $editor!.chain().focus()
  }

  function toggleHeading(level: 1 | 2 | 3) {
    cmd().toggleHeading({ level }).run()
  }

  function doUndo() { cmd().undo().run() }
  function doRedo() { cmd().redo().run() }

  // ── Link popover ────────────────────────────────────────────
  // #317 — `window.prompt` is disabled in Tauri 2 webviews and even
  // when supported it stole focus from the editor and dropped the
  // selection, leaving us with no range for `extendMarkRange` to
  // operate on.  Replaced with an inline popover anchored to the
  // Link toolbar button, matching the font / table / emoji picker
  // idiom already in this file.
  let linkUrlInput = $state('')
  /** Whether the click that opened the popover landed inside an
   *  existing link.  Drives the visibility of the Remove button —
   *  there's nothing to remove when the user is creating a new
   *  link, so hiding the button keeps the popover compact. */
  let linkPopoverHasExisting = $state(false)
  /** Reference to the URL input so we can autofocus + select on
   *  open without round-tripping through a `bind:this` snapshot. */
  let linkInputEl: HTMLInputElement | null = $state(null)

  function openLinkPopover(e: MouseEvent) {
    const prev = ($editor?.getAttributes('link')?.href as string) ?? ''
    linkUrlInput = prev
    linkPopoverHasExisting = prev !== ''
    openPopover('link', e)
  }

  /** Apply the URL currently in the input.  Empty string removes
   *  the link (matches the previous `window.prompt` behaviour).
   *
   *  Three cases:
   *    1. URL empty + on existing link → strip the link mark.
   *    2. URL non-empty + range selected → apply the link mark to
   *       the selection (Tiptap's `extendMarkRange('link')` widens
   *       the range to cover the full anchor text when the cursor
   *       sits inside one).
   *    3. URL non-empty + cursor only (no selection) → insert the
   *       URL as visible text with the link mark.  Without this
   *       branch `setLink` silently no-ops because there's no
   *       range to apply the mark to — which is exactly the
   *       "Insert link does nothing" symptom from #317. */
  function commitLink() {
    const url = linkUrlInput.trim()
    if (url === '') {
      cmd().extendMarkRange('link').unsetLink().run()
    } else if ($editor && $editor.state.selection.empty) {
      cmd()
        .insertContent({
          type: 'text',
          text: url,
          marks: [{ type: 'link', attrs: { href: url } }],
        })
        .run()
    } else {
      cmd().extendMarkRange('link').setLink({ href: url }).run()
    }
    popover = null
  }

  function removeLink() {
    cmd().extendMarkRange('link').unsetLink().run()
    popover = null
  }

  /** Insert an image from a local file (embedded as data URL). */
  function addImageFromFile() {
    const input = document.createElement('input')
    input.type = 'file'
    input.accept = 'image/*'
    input.onchange = () => {
      const file = input.files?.[0]
      if (!file) return
      const reader = new FileReader()
      reader.onload = () => {
        const src = reader.result as string
        cmd().setImage({ src }).run()
      }
      reader.readAsDataURL(file)
    }
    input.click()
  }

  /** An image from the parent's picker (Nextcloud files), or from an
   *  address if there is no picker.  The address is asked for in the same
   *  popover, because `window.prompt` doesn't work in every webview. */
  function addImageFromNcOrUrl() {
    if (onrequestncimage) {
      popover = null
      onrequestncimage()
      return
    }
    imageUrlInput = ''
    popover = 'image-url'
  }

  let imageUrlInput = $state('')
  const imageUrl = $derived(webAddress(imageUrlInput.trim()))
  function commitImageUrl() {
    if (!imageUrl) return
    cmd().setImage({ src: imageUrl }).run()
    popover = null
  }

  // ── Font family picker ─────────────────────────────────────
  //
  // Families we expose in the toolbar. Each entry is `{label, css}`
  // — label is what the user sees, `css` is the literal
  // `font-family` value Tiptap writes into `<span style="font-
  // family: …">`. Using system-font stacks (not single names)
  // means the recipient's client renders something reasonable
  // even when their OS doesn't have the exact face installed.
  const CURATED_FONTS: Array<{ label: string; css: string }> = [
    { label: m.editor_font_default(), css: '' },
    {
      label: m.editor_font_sans(),
      css: '-apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif',
    },
    { label: m.editor_font_serif(), css: 'Georgia, "Times New Roman", Times, serif' },
    {
      label: m.editor_font_mono(),
      css: '"SF Mono", Menlo, Consolas, "Liberation Mono", monospace',
    },
    { label: 'Arial', css: 'Arial, Helvetica, sans-serif' }, // i18n-ignore: name of a font
    { label: 'Times', css: '"Times New Roman", Times, serif' }, // i18n-ignore: name of a font
  ]
  /** OS-installed font families discovered via the
   *  `list_system_fonts` Tauri command (#142).  Loaded once on
   *  mount; failures (sandboxed dev / missing perm) leave the
   *  list empty so the dropdown still shows the curated stacks.
   *  Module-scope cached so multiple compose windows in one
   *  session don't each round-trip to the backend. */
  let systemFonts = $state<string[]>(systemFontsCache)
  // `onMount`, not `$effect`: the cache is reactive, so an empty font
  // list would load again and again.
  onMount(() => void prepareEmojis(getLocale()))

  onMount(() => {
    if (systemFontsCache.length > 0) {
      systemFonts = systemFontsCache
      return
    }
    void api.system.listSystemFonts()
      .then((rows) => {
        const curatedLabels = new Set(
          CURATED_FONTS.map((f) => f.label.toLowerCase()),
        )
        systemFontsCache = rows.filter((f) => !curatedLabels.has(f.toLowerCase()))
        systemFonts = systemFontsCache
      })
      .catch((e) => {
        console.warn('list_system_fonts failed', e)
      })
  })
  /** Quote a single family name for safe insertion into a CSS
   *  `font-family` string.  Names that contain spaces or non-
   *  word characters need surrounding quotes per CSS3. */
  function familyToCss(name: string): string {
    if (/^[\w-]+$/.test(name)) return name
    return `"${name.replace(/"/g, '\\"')}"`
  }
  /** Combined picker rows — curated stacks at the top, then the
   *  user's OS fonts filtered by the in-picker search box. */
  const FONT_FAMILIES = $derived.by(() => {
    const q = fontPickerQuery.trim().toLowerCase()
    const curated = q
      ? CURATED_FONTS.filter((f) => f.label.toLowerCase().includes(q))
      : CURATED_FONTS
    const os = (q
      ? systemFonts.filter((f) => f.toLowerCase().includes(q))
      : systemFonts
    ).map((f) => ({ label: f, css: familyToCss(f) }))
    return [...curated, ...os]
  })
  let fontPickerQuery = $state('')
  // ── Font picker windowing (#142 follow-up) ─────────────────
  // Even with content-visibility, Svelte mounts a DOM node per
  // {#each} entry on first show.  ~500 buttons × per-button
  // font-family = perceptible click-to-open lag on the first
  // open after launch.  Window the list manually: render only
  // the rows actually visible plus a small buffer, with a tall
  // spacer reserving the full scroll height.
  const FONT_ROW_H = 28
  const FONT_VIEWPORT_H = 288 // mirrors `max-h-72`
  // Buffer is the compromise between open-latency (more rows
  // = more DOM creation on first show) and scroll smoothness
  // (more rows = a fast flick stays inside the mounted window).
  // 20 rows ≈ 560px of overshoot on either side, ~50 rows
  // mounted total, which keeps both ends snappy.
  const FONT_BUFFER = 20
  let fontScrollY = $state(0)
  let fontScrollEl: HTMLDivElement | null = $state(null)
  const fontWindow = $derived.by(() => {
    const total = FONT_FAMILIES.length
    const visibleCount = Math.ceil(FONT_VIEWPORT_H / FONT_ROW_H) + FONT_BUFFER * 2
    const start = Math.max(0, Math.floor(fontScrollY / FONT_ROW_H) - FONT_BUFFER)
    const end = Math.min(total, start + visibleCount)
    return {
      start,
      end,
      total,
      slice: FONT_FAMILIES.slice(start, end),
    }
  })
  // Reset scroll back to 0 whenever the picker opens or the
  // search query changes — otherwise a previous scroll position
  // would carry over into a filtered list whose total height is
  // smaller, leaving the user staring at empty space.
  $effect(() => {
    void fontPickerQuery
    void popover
    if (fontScrollEl) fontScrollEl.scrollTop = 0
    fontScrollY = 0
  })

  /** Label for the toolbar button, reflecting the font at the current
      cursor position. `$editor` is a svelte-tiptap store that re-emits
      on every editor transaction, so this function re-runs after every
      selection change or edit — the label flips in step with the
      cursor. Falls back to the generic "Font" when the cursor sits in
      text carrying a family we don't have a pretty label for. */
  function currentFontLabel(): string {
    if (!$editor) return m.editor_font()
    const css = ($editor.getAttributes('textStyle')?.fontFamily as string | undefined) ?? ''
    if (!css) return m.editor_font_default()
    const curated = CURATED_FONTS.find((f) => f.css === css)
    if (curated) return curated.label
    const sys = systemFonts.find((f) => familyToCss(f) === css)
    if (sys) return sys
    return m.editor_font()
  }

  function setFont(css: string) {
    popover = null
    if (!$editor) return
    const ed = $editor

    // Non-empty selection: apply the mark to the selected range. This
    // has always worked via Tiptap's `setFontFamily` helper and we
    // keep using it so existing behavior (selected text rewrites to
    // the new face) is unchanged.
    if (!ed.state.selection.empty) {
      if (css === '') {
        ed.chain().focus().unsetFontFamily().run()
      } else {
        ed.chain().focus().setFontFamily(css).run()
      }
      return
    }

    // Empty selection: we want the *next* typed characters to use the
    // picked font. Tiptap's `setFontFamily` delegates to ProseMirror's
    // `setMark`, which on an empty selection adds to `storedMarks` —
    // in theory that's enough. In practice, because the toolbar
    // button steals focus on click and the click-to-editor focus
    // handoff produces an extra selection transaction, the stored
    // mark was getting cleared before the user's next keystroke.
    //
    // Dispatching `addStoredMark` as a standalone transaction —
    // *after* we explicitly return focus to the editor — sidesteps
    // the focus-handoff race: by the time this tr lands, the editor
    // owns focus and the selection is stable, so the mark stays
    // attached to the cursor position and rides along with the next
    // character the user types.
    ed.commands.focus()
    const { state, view } = ed
    const markType = state.schema.marks.textStyle
    if (!markType) return
    let tr = state.tr
    tr = css === ''
      ? tr.removeStoredMark(markType)
      : tr.addStoredMark(markType.create({ fontFamily: css }))
    view.dispatch(tr)
  }

  // ── Table grid picker state ────────────────────────────────
  let tableHoverRows = $state(0)
  let tableHoverCols = $state(0)
  const TABLE_GRID = 8  // 8x8 picker, the common mail-toolbar size

  /** Selection (cursor position) snapshotted when the user opens
   *  the table picker.  We restore it before inserting so the
   *  table lands where the user's cursor was, not wherever Tiptap
   *  thinks the focus moved to during the dropdown interaction. */
  let savedTableSelection: { from: number; to: number } | null = null

  function openTablePicker(e: MouseEvent) {
    if ($editor) {
      const sel = $editor.state.selection
      savedTableSelection = { from: sel.from, to: sel.to }
    }
    tableHoverRows = tableHoverCols = 0
    openPopover('table', e)
  }

  function insertTable(rows: number, cols: number) {
    if (savedTableSelection) {
      cmd()
        .setTextSelection(savedTableSelection)
        .insertTable({ rows, cols, withHeaderRow: true })
        .run()
    } else {
      cmd().insertTable({ rows, cols, withHeaderRow: true }).run()
    }
    savedTableSelection = null
    popover = null
  }

  // ── Table editing actions (#103 follow-up) ─────────────────────
  // Thin wrappers around Tiptap's table commands.  The toolbar
  // disables them when the cursor isn't inside a table, so calling
  // them in that state would no-op anyway — but keeping the chain
  // explicit means future "is the cursor in a header row?" checks
  // can branch here without each call site reimplementing it.
  function tblAddRowAbove() { cmd().addRowBefore().run() }
  function tblAddRowBelow() { cmd().addRowAfter().run() }
  function tblAddColLeft()  { cmd().addColumnBefore().run() }
  function tblAddColRight() { cmd().addColumnAfter().run() }
  function tblDeleteRow()   { cmd().deleteRow().run() }
  function tblDeleteCol()   { cmd().deleteColumn().run() }
  function tblDelete()      { cmd().deleteTable().run() }
  function tblSetCellColor(e: Event) {
    const color = (e.target as HTMLInputElement).value
    cmd().setCellAttribute('backgroundColor', color).run()
  }
  function tblClearCellColor() {
    cmd().setCellAttribute('backgroundColor', null).run()
  }

  /** Reactive: is the cursor currently inside a table?  Drives the
   *  enabled/disabled state of the table-edit buttons in the
   *  Insert tab. */
  function tableActive(): boolean {
    return !!$editor?.isActive('table')
  }

  // ── Popovers of the formatting row ──────────────────────────
  type Popover = 'font' | 'style' | 'align' | 'link' | 'image' | 'image-url' | 'table' | 'emoji'
  let popover = $state<Popover | null>(null)
  /** `position: fixed` next to the button, because the row scrolls on its
   *  own when it is narrow (#267).  Upwards if the row is at the bottom. */
  let popoverPlace = $state('')

  /** Back to writing, where the cursor was. */
  function closePopover() {
    popover = null
    fontPickerQuery = ''
    // `commands.focus()` waits for the next frame, and a key pressed before
    // that would be lost.
    $editor?.view.focus()
  }

  function openPopover(name: Popover, e: MouseEvent) {
    if (popover === name) {
      closePopover()
      return
    }
    const button = anchorRect(e.currentTarget as HTMLElement)
    const view = layoutViewport()
    const width = name === 'emoji' ? 360 : name === 'link' || name === 'image' ? 320 : 264
    const left = Math.max(8, Math.min(button.left, view.width - width - 8))
    popoverPlace =
      button.bottom > view.height / 2
        ? `left: ${left}px; bottom: ${view.height - button.top + 6}px`
        : `left: ${left}px; top: ${button.bottom + 6}px`
    popover = name
  }

  $effect(() => {
    if (!popover) return
    const close = () => {
      popover = null
      fontPickerQuery = ''
    }
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return
      // Only the popover, not the whole Compose.
      e.stopPropagation()
      closePopover()
    }
    const timer = setTimeout(() => document.addEventListener('mousedown', close), 0)
    document.addEventListener('keydown', onKey, true)
    return () => {
      clearTimeout(timer)
      document.removeEventListener('mousedown', close)
      document.removeEventListener('keydown', onKey, true)
    }
  })

  // Autofocus the URL input every time the popover opens, and pre-
  // select its content so the user can immediately overtype an
  // existing URL.  Keyed on the popover so re-opening the
  // popover (close → reopen on a different word) re-runs the focus.
  // setTimeout(0) rather than queueMicrotask so we land *after* the
  // DOM has actually committed — queueMicrotask can race the render
  // and find `linkInputEl` still null.
  $effect(() => {
    if (popover !== 'link' && popover !== 'image-url') return
    const t = setTimeout(() => {
      linkInputEl?.focus()
      linkInputEl?.select()
    }, 0)
    return () => clearTimeout(t)
  })

  function insertEmoji(e: string | null) {
    if (!e) return
    cmd().insertContent(e).run()
    popover = null
  }

  /** Strip every mark + collapse the current block down to the
   *  default paragraph node.  The "Clear formatting" button. */
  function clearFormatting() {
    cmd().unsetAllMarks().clearNodes().run()
  }

  function setColor(e: Event) {
    const color = (e.target as HTMLInputElement).value
    cmd().setColor(color).run()
  }

  function setHighlight(e: Event) {
    const color = (e.target as HTMLInputElement).value
    cmd().toggleHighlight({ color }).run()
  }

  function isActive(name: string, attrs?: Record<string, unknown>): boolean {
    return $editor?.isActive(name, attrs) ?? false
  }

  // ── Paragraph style ─────────────────────────────────────────
  const styles: { label: string; on: () => boolean; set: () => void }[] = [
    {
      label: m.editor_paragraph(),
      on: () => !isActive('heading') && !isActive('blockquote'),
      set: () => cmd().clearNodes().run(),
    },
    ...([1, 2, 3] as const).map((level) => ({
      label: m.editor_heading({ level }),
      on: () => isActive('heading', { level }),
      set: () => toggleHeading(level),
    })),
    {
      label: m.editor_quote(),
      on: () => isActive('blockquote'),
      set: () => cmd().toggleBlockquote().run(),
    },
  ]
  const currentStyle = $derived.by(() => {
    void $editor
    return (styles.slice(1).find((s) => s.on()) ?? styles[0]).label
  })

  const alignments: { value: string; icon: IconName; label: string }[] = [
    { value: 'left', icon: 'align-left', label: m.editor_left_title() },
    { value: 'center', icon: 'align-center', label: m.editor_center_title() },
    { value: 'right', icon: 'align-right', label: m.editor_right_title() },
    { value: 'justify', icon: 'justify', label: m.editor_justify() },
  ]
  const isAligned = (value: string) => $editor?.isActive({ textAlign: value }) ?? false
  const currentAlignment = $derived(alignments.find((a) => isAligned(a.value)) ?? alignments[0])

  /** Close the popover and do something. */
  function pick(action: () => unknown) {
    popover = null
    action()
  }
</script>

<style>
  :global(.tiptap) {
    outline: none;
    min-height: 200px;
    padding: 0.75rem;
    font-size: 15px;
    line-height: 24px;
  }
  :global(.tiptap p.is-editor-empty:first-child::before) {
    content: attr(data-placeholder);
    float: left;
    pointer-events: none;
    height: 0;
    color: var(--uk-muted);
  }
  /* Basic table styling so it's visible in the editor. */
  :global(.tiptap table) {
    border-collapse: collapse;
    width: 100%;
    margin: 0.5rem 0;
  }
  :global(.tiptap th),
  :global(.tiptap td) {
    border: 1px solid var(--uk-line2);
    padding: 0.375rem 0.625rem;
    text-align: left;
    min-width: 80px;
  }
  :global(.tiptap th) {
    background: var(--uk-raised);
    font-weight: 600;
  }
  :global(.tiptap img) {
    max-width: 100%;
    height: auto;
  }
  :global(.tiptap blockquote) {
    border-left: 3px solid var(--uk-line2);
    padding-left: 0.75rem;
    margin: 0.5rem 0;
    color: var(--uk-ink2);
  }
  :global(.tiptap hr) {
    border: none;
    border-top: 1px solid var(--uk-line2);
    margin: 1rem 0;
  }
  :global(.tiptap ul),
  :global(.tiptap ol) {
    padding-left: 1.5rem;
    margin: 0.25rem 0;
  }
  :global(.tiptap ul) { list-style-type: disc; }
  :global(.tiptap ol) { list-style-type: decimal; }
  :global(.tiptap a) { color: var(--uk-acc-t); text-decoration: underline; }

  /* Image resize handle styling: a corner. Positioned at the bottom-right
     corner of the wrapper span inserted by our NodeView (see
     `addNodeView` on the Image extension). The handle stays
     invisible until the image or wrapper is hovered so the editor
     doesn't show UI chrome on every image on first render. */
  :global(.tiptap .ev-resizable-img) {
    line-height: 0;
  }
  :global(.tiptap .ev-resize-frame) {
    position: absolute;
    inset: 0;
    container-type: size;
    pointer-events: none;
  }
  /* The part that can be grabbed.  It reaches a bit over the image and
     covers the corner, but at least 10px of the image so that it can be
     hit, and never more than 40% of a tiny one, which stays clickable. */
  :global(.tiptap .ev-resize-handle) {
    --over: 6px;
    --corner: 20cqmin;
    --line: 3.5cqmin;
    position: absolute;
    right: calc(-1 * var(--over));
    bottom: calc(-1 * var(--over));
    width: calc(max(var(--corner), min(10px, 40cqmin)) + var(--over));
    aspect-ratio: 1;
    pointer-events: auto;
    cursor: nwse-resize;
    opacity: 0;
    transition: opacity 120ms ease;
    touch-action: none;
  }
  /* The visible corner, always the same share of the shorter side of the
     image. */
  :global(.tiptap .ev-resize-handle)::after {
    content: '';
    position: absolute;
    box-sizing: border-box;
    right: max(0px, var(--over) - var(--line));
    bottom: max(0px, var(--over) - var(--line));
    width: var(--corner);
    height: var(--corner);
    border: solid var(--uk-acc);
    border-width: 0 var(--line) var(--line) 0;
  }
  :global(.tiptap .ev-resizable-img:hover .ev-resize-handle) {
    opacity: 1;
  }
</style>

{#snippet tool(icon: IconName, title: string, run: () => unknown, on = false)}
  <!-- `mousedown` would take the focus, and with it the selection. -->
  <button type="button" class={['uk-ib t', on && 'on']} {title} aria-label={title} aria-pressed={on} onmousedown={(e) => e.preventDefault()} onclick={() => run()}>
    <Icon name={icon} size={16} />
  </button>
{/snippet}

{#snippet letter(name: string, label: string, title: string, style: string, run: () => unknown)}
  <button
    type="button"
    class={['uk-ib t text-sm', style, isActive(name) && 'on']}
    {title}
    aria-label={title}
    aria-pressed={isActive(name)}
    onmousedown={(e) => e.preventDefault()}
    onclick={() => run()}
  >
    {label}
  </button>
{/snippet}

{#snippet opener(name: Popover, icon: IconName, title: string, open: (e: MouseEvent) => void, on = false)}
  <button
    type="button"
    class={['uk-ib t', (on || popover === name) && 'on']}
    {title}
    aria-label={title}
    aria-haspopup="menu"
    aria-expanded={popover === name}
    onmousedown={(e) => popover === name && e.stopPropagation()}
    onclick={open}
  >
    <Icon name={icon} size={16} />
  </button>
{/snippet}

{#snippet formatting()}
  <div
    class={[
      'uk-r flex-none flex-wrap gap-0! px-3 py-1',
      toolbar === 'bottom' ? 'shadow-[inset_0_1px_0_var(--uk-line)]' : 'shadow-[inset_0_-1px_0_var(--uk-line)]',
    ]}
    role="toolbar"
    aria-label={m.editor_toolbar()}
  >
    {@render tool('undo', m.editor_undo_title(), doUndo)}
    {@render tool('redo', m.editor_redo_title(), doRedo)}
    <span class="uk-sep"></span>
    {#each [{ name: 'font' as const, label: currentFontLabel(), title: m.editor_font_title() }, { name: 'style' as const, label: currentStyle, title: m.editor_paragraph_title() }] as s (s.name)}
      <button
        type="button"
        class={['uk-r uk-sm h-[30px] w-[104px] flex-none gap-1! rounded-lg px-2 hover:bg-(--uk-hover)', popover === s.name && 'bg-(--uk-hover)']}
        title={s.title}
        aria-haspopup="menu"
        aria-expanded={popover === s.name}
        onmousedown={(e) => popover === s.name && e.stopPropagation()}
        onclick={(e) => openPopover(s.name, e)}
      >
        <span class="uk-grow uk-el">{s.label}</span>
        <Icon name="caret-down" size={12} />
      </button>
    {/each}
    <span class="uk-sep"></span>
    {@render letter('bold', m.editor_bold().charAt(0), m.editor_bold_title(), 'font-bold', () => cmd().toggleBold().run())}
    {@render letter('italic', m.editor_italic().charAt(0), m.editor_italic_title(), 'italic', () => cmd().toggleItalic().run())}
    {@render letter('underline', 'U', m.editor_underline_title(), 'underline', () => cmd().toggleUnderline().run())}
    {@render letter('strike', 'S', m.editor_strike_title(), 'line-through', () => cmd().toggleStrike().run())}
    <label class="uk-ib t cursor-pointer" title={m.editor_color_title()}>
      <Icon name="text-color" size={16} />
      <input type="color" class="absolute h-0 w-0 opacity-0" aria-label={m.editor_color_title()} onchange={setColor} />
    </label>
    <label class="uk-ib t cursor-pointer" title={m.editor_highlight_title()}>
      <Icon name="highlight-text" size={16} />
      <input type="color" value="#fde68a" class="absolute h-0 w-0 opacity-0" aria-label={m.editor_highlight_title()} onchange={setHighlight} />
    </label>
    <span class="uk-sep"></span>
    {@render tool('bullet-list', m.editor_bullets_title(), () => cmd().toggleBulletList().run(), isActive('bulletList'))}
    {@render tool('numbered-list', m.editor_numbered_title(), () => cmd().toggleOrderedList().run(), isActive('orderedList'))}
    {@render opener('align', currentAlignment.icon, m.editor_align(), (e) => openPopover('align', e))}
    <span class="uk-sep"></span>
    {@render opener('link', 'share-links', m.editor_link_title(), openLinkPopover, isActive('link'))}
    {@render opener('image', 'insert-image', m.editor_image(), (e) => openPopover('image', e))}
    {@render opener('table', 'table', m.editor_table_title(), openTablePicker, tableActive())}
    {@render opener('emoji', 'emoji', m.editor_emoji_title(), (e) => openPopover('emoji', e))}
    {@render tool('eraser', m.editor_clear_title(), clearFormatting)}
    {#if actionsTrailing}
      <span class="uk-grow"></span>
      {@render actionsTrailing()}
    {/if}
  </div>
{/snippet}

{#if $editor}
<!-- `h-full min-h-0` lets the text fill whatever height the parent gives.
     In a parent without a height the editor keeps its own minimum. -->
<div class="flex h-full min-h-0 flex-col">
  {#if toolbar === 'top'}{@render formatting()}{/if}

  {#if remoteHidden}
    <div class="px-3 pt-3"><RemoteImagesBanner onshow={showRemote} /></div>
  {/if}

  <!-- The text takes the whole height, so that a click below its last line
       puts the cursor there. -->
  <div class="uk-scr flex flex-col">
    <EditorContent editor={$editor} class="flex shrink-0 grow flex-col *:grow" />
    {@render below?.()}
  </div>

  {#if toolbar === 'bottom'}{@render formatting()}{/if}
</div>

{#if popover}
  <div
    class={['uk-menu fixed! z-60!', popover === 'emoji' && 'min-w-0! p-0!', popover === 'align' && 'min-w-0!']}
    style={popoverPlace}
    role={popover === 'link' || popover === 'image-url' ? 'dialog' : 'menu'}
    aria-label={popover === 'link' ? m.editor_link_title() : popover === 'image-url' ? m.editor_image_web_title() : undefined}
    tabindex="-1"
    onmousedown={(e) => e.stopPropagation()}
  >
    {#if popover === 'font'}
      <input
        type="search"
        class="uk-fld mb-1.5 h-8!"
        placeholder={m.editor_font_search({ count: systemFonts.length })}
        aria-label={m.editor_font_search({ count: systemFonts.length })}
        bind:value={fontPickerQuery}
      />
      <!-- Only the rows in and near the visible part exist; the box inside
           keeps the full height for the scrollbar. -->
      <div
        bind:this={fontScrollEl}
        class="max-h-72 w-[252px] overflow-y-auto"
        onscroll={(e) => (fontScrollY = e.currentTarget.scrollTop)}
      >
        {#if fontWindow.total === 0}
          <p class="uk-sm uk-m px-2.5 py-2">{m.editor_font_none({ query: fontPickerQuery })}</p>
        {:else}
          <div class="relative" style="height: {fontWindow.total * FONT_ROW_H}px">
            {#each fontWindow.slice as f, i (f.label)}
              <!-- The generic face paints at once, until the asked one is
                   loaded. -->
              <button
                type="button"
                role="menuitem"
                class="uk-el absolute inset-x-0 rounded-lg px-2.5 text-start text-sm hover:bg-(--uk-hover)"
                style="top: {(fontWindow.start + i) * FONT_ROW_H}px; height: {FONT_ROW_H}px;{f.css ? ` font-family: ${f.css}, sans-serif;` : ''}"
                onclick={() => {
                  setFont(f.css)
                  fontPickerQuery = ''
                }}
              >
                {f.label}
              </button>
            {/each}
          </div>
        {/if}
      </div>
    {:else if popover === 'style'}
      {#each styles as s (s.label)}
        <button type="button" class="uk-mi" role="menuitemradio" aria-checked={s.on()} onclick={() => pick(s.set)}>
          <span class="uk-grow">{s.label}</span>
          {#if s.label === currentStyle}<Icon name="check" size={16} />{/if}
        </button>
      {/each}
      <div class="uk-ms"></div>
      <button type="button" class="uk-mi" role="menuitem" onclick={() => pick(() => cmd().setHorizontalRule().run())}>
        {m.editor_rule_title()}
      </button>
    {:else if popover === 'align'}
      <div class="uk-r gap-0.5!">
        {#each alignments as a (a.value)}
          {@render tool(a.icon, a.label, () => pick(() => cmd().setTextAlign(a.value).run()), isAligned(a.value))}
        {/each}
      </div>
    {:else if popover === 'link'}
      <div class="uk-r w-[308px] p-1">
        <input
          bind:this={linkInputEl}
          bind:value={linkUrlInput}
          type="url"
          placeholder="https://example.com"
          aria-label={m.editor_link()}
          class="uk-fld h-8!"
          onkeydown={(e) => {
            if (e.key !== 'Enter') return
            e.preventDefault()
            commitLink()
          }}
        />
        <button type="button" class="uk-btn pri sml" onclick={commitLink}>{m.editor_link_apply()}</button>
        {#if linkPopoverHasExisting}
          <button type="button" class="uk-ib t d" title={m.editor_link_remove_title()} aria-label={m.editor_link_remove_title()} onclick={removeLink}>
            <Icon name="trash" size={16} />
          </button>
        {/if}
      </div>
    {:else if popover === 'image'}
      <button type="button" class="uk-mi" role="menuitem" title={m.editor_image_title()} onclick={() => pick(addImageFromFile)}>
        <Icon name="insert-image" size={18} />
        {m.editor_image_file()}
      </button>
      <button type="button" class="uk-mi" role="menuitem" onclick={addImageFromNcOrUrl}>
        <Icon name={onrequestncimage ? 'cloud' : 'open-link'} size={18} />
        {onrequestncimage ? m.editor_image_nextcloud_title() : m.editor_image_web_title()}
      </button>
    {:else if popover === 'image-url'}
      <div class="uk-r w-[308px] p-1">
        <input
          bind:this={linkInputEl}
          bind:value={imageUrlInput}
          type="url"
          placeholder="https://example.com/image.png"
          aria-label={m.editor_image_url()}
          class="uk-fld h-8!"
          onkeydown={(e) => {
            if (e.key !== 'Enter') return
            e.preventDefault()
            commitImageUrl()
          }}
        />
        <button type="button" class="uk-btn pri sml" disabled={!imageUrl} onclick={commitImageUrl}>{m.editor_link_apply()}</button>
      </div>
    {:else if popover === 'table'}
      <div class="p-1.5" role="presentation" onmouseleave={() => (tableHoverRows = tableHoverCols = 0)}>
        <p class="uk-sm uk-m pb-1.5">
          {tableHoverRows > 0 ? `${tableHoverRows} × ${tableHoverCols}` : m.editor_table_size()}
        </p>
        <div class="grid w-fit gap-1" style="grid-template-columns: repeat({TABLE_GRID}, 1fr)">
          {#each { length: TABLE_GRID } as _, r}
            {#each { length: TABLE_GRID } as _, c}
              <button
                type="button"
                tabindex="-1"
                aria-label={m.editor_table_cell({ rows: r + 1, columns: c + 1 })}
                class={['size-[22px] rounded-sm', r < tableHoverRows && c < tableHoverCols ? 'bg-(--uk-soft2) shadow-[inset_0_0_0_1px_var(--uk-acc)]' : 'shadow-[inset_0_0_0_1px_var(--uk-line2)]']}
                onmouseenter={() => {
                  tableHoverRows = r + 1
                  tableHoverCols = c + 1
                }}
                onclick={() => insertTable(r + 1, c + 1)}
              ></button>
            {/each}
          {/each}
        </div>
      </div>
      {#if tableActive()}
        <div class="uk-ms"></div>
        <div class="uk-r gap-0.5! px-1">
          {@render tool('insert-row-above', m.editor_row_above_title(), tblAddRowAbove)}
          {@render tool('insert-row-below', m.editor_row_below_title(), tblAddRowBelow)}
          {@render tool('insert-column-left', m.editor_column_left_title(), tblAddColLeft)}
          {@render tool('insert-column-right', m.editor_column_right_title(), tblAddColRight)}
          {@render tool('delete-row', m.editor_row_delete_title(), tblDeleteRow)}
          {@render tool('delete-column', m.editor_column_delete_title(), tblDeleteCol)}
        </div>
        <div class="uk-ms"></div>
        <!-- Written as an inline style, which every mail program shows. -->
        <label class="uk-mi cursor-pointer" title={m.editor_cell_color_title()}>
          <Icon name="highlight-text" size={18} />
          {m.editor_cell_color()}
          <input type="color" class="absolute h-0 w-0 opacity-0" onchange={tblSetCellColor} />
        </label>
        <button type="button" class="uk-mi" role="menuitem" title={m.editor_cell_clear_title()} onclick={() => pick(tblClearCellColor)}>
          <Icon name="clear" size={18} />
          {m.editor_cell_clear()}
        </button>
        <button type="button" class="uk-mi d" role="menuitem" onclick={() => pick(tblDelete)}>
          <Icon name="trash" size={18} />
          {m.editor_table_delete_title()}
        </button>
      {/if}
    {:else}
      <EmojiPicker allowClear={false} onpick={(e) => insertEmoji(e)} />
    {/if}
  </div>
{/if}

<!-- ── `@` contact picker popup ────────────────────────────
     `position: fixed` anchored to the trigger char's bounding rect
     (computed in `anchorBelow`). z-60 so we sit on top of the
     Compose modal's z-50 backdrop. The whole panel only renders
     while the suggestion plugin says it should be visible — the
     popup never lingers in the DOM tree when no `@` is active. -->
{#if mentionPicker.visible}
  <ul
    class="uk-menu fixed! z-60! max-h-72 min-w-72 overflow-y-auto"
    style={mentionPicker.position}
    role="listbox"
  >
    {#if mentionPicker.items.length === 0}
      <li class="uk-sm uk-m px-2.5 py-2">{m.editor_no_contacts()}</li>
    {:else}
      {#each mentionPicker.items as c, i (c.id)}
        <li
          role="option"
          aria-selected={i === mentionPicker.selectedIndex}
          class={['uk-mi cursor-pointer', i === mentionPicker.selectedIndex && 'bg-(--uk-hover)']}
          onmousedown={(e) => {
            // mousedown so we commit before the editor sees a
            // focus-loss and tears the popup down.
            e.preventDefault()
            mentionPicker.command?.(c)
          }}
        >
          <Avatar photo={c.photoUrl} displayName={c.label} size={28} />
          <div class="flex-1 min-w-0">
            <p class="uk-el font-medium">{c.label}</p>
            <p class="uk-sm uk-m uk-el">{c.email}{c.hint ? `, ${c.hint}` : ''}</p>
          </div>
        </li>
        <!-- Divider after the last `participants` row, but only when
             there are also `others` below it. Pure visual separator
             — not selectable, not in the keyboard cycle. -->
        {#if i === mentionPicker.participantsCount - 1
              && i < mentionPicker.items.length - 1}
          <li
            aria-hidden="true"
            class="uk-ms"
          ></li>
        {/if}
      {/each}
    {/if}
  </ul>
{/if}

<!-- ── `/` attachment picker popup ─────────────────────────
     Same shape as the contact picker, narrower because rows are
     just a filename + a paperclip glyph. Only attachments with a
     `content_id` show up — everything else has nothing to link to. -->
<!-- Only there while it is open: an open listbox tells the dialogs around it
     to leave Escape alone. -->
{#if attachmentPicker.visible}
  <ul
    class="uk-menu fixed! z-60! max-h-72 min-w-64 overflow-y-auto"
    style={attachmentPicker.position}
    role="listbox"
  >
    {#if attachmentPicker.items.length === 0}
      <li class="uk-sm uk-m px-2.5 py-2">{m.editor_no_attachments()}</li>
    {:else}
      {#each attachmentPicker.items as a, i (a.content_id)}
        {const thumb = $derived(thumbUrlSync({
          // Key by content_id (stable string) — not by the
          // bytes ref, which gets wrapped in a $state proxy
          // by the time it reaches us and would miss the
          // WeakMap-by-ref cache prewarm() populated.
          cacheKey: a.content_id,
          bytes: a.data ?? null,
          contentType: a.content_type ?? null,
          filename: a.filename,
        }))}
        <li
          role="option"
          aria-selected={i === attachmentPicker.selectedIndex}
          class={['uk-mi cursor-pointer', i === attachmentPicker.selectedIndex && 'bg-(--uk-hover)']}
          onmousedown={(e) => {
            e.preventDefault()
            attachmentPicker.command?.(a)
          }}
        >
          {#if thumb}
            <img
              src={thumb}
              alt=""
              class="w-7 h-7 object-cover rounded-sm shrink-0 bg-(--uk-raised)"
            />
          {:else}
            <FileTypeIcon contentType={a.content_type ?? null} filename={a.filename} class="w-7 h-7" />
          {/if}
          <span class="truncate">{a.filename}</span>
        </li>
      {/each}
    {/if}
  </ul>
{/if}
{/if}
