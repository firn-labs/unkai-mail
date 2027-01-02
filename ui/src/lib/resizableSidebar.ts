// Drag-to-resize for vertical sidebars (#288).
//
// Applied as a Svelte attachment on any element that should function as
// a resizable left sidebar:
//
//     <aside class="shrink-0 border-r ... flex flex-col"
//            {@attach resizableSidebar({
//              key: 'mail.folderSidebar',
//              defaultWidth: 224,
//              min: 160,
//              max: 480,
//            })}>
//
// The attachment takes over the element's inline `width`, puts a drag
// handle (`.uk-rsz`) right behind the element, and persists the user's
// chosen width to localStorage under `unkai.resize.<key>`.  On the next
// mount the saved width is read back and clamped to the current
// [min, max] bounds.
//
// The handle is a neighbour of the column and not a child: whether the
// column scrolls itself or a list inside of it, its scrollbar stays free
// at its right edge, and the handle begins behind it.
//
// IMPORTANT: don't keep a tailwind `w-*` class on the host element
// when this attachment is used — the inline style would still win, but
// removing the class avoids a one-frame flash to the wrong width
// before mount.  Keep `shrink-0` so the element doesn't get squeezed
// when its siblings demand space.  The parent has to be positioned.

import type { Attachment } from 'svelte/attachments'
import { anchorRect, visualDeltaToLayout } from './coords'
import { m } from '../paraglide/messages'

const STORAGE_PREFIX = 'unkai.resize.'

/** The most a column takes of its row, however wide the user made it. */
const MAX_SHARE = '42%'

export interface ResizableSidebarOptions {
  /** Stable identifier — becomes `unkai.resize.<key>` in localStorage.
   *  Pick one that won't collide across sidebars (e.g. `mail.folderSidebar`,
   *  `notes.notesList`). */
  key: string
  /** Width applied when no saved value exists yet, in CSS pixels. */
  defaultWidth: number
  /** Lower clamp.  Defaults to 140px — narrow enough for an icon-only
   *  collapse but wide enough that a single Tailwind `w-1` border
   *  doesn't dominate the column. */
  min?: number
  /** Upper clamp.  Defaults to 600px — past that the sidebar starts
   *  eating real estate the main pane needs. */
  max?: number
  /** A custom property on the root that gets the width, for what is laid
   *  out next to the column without being its neighbour. */
  widthVar?: `--${string}`
}

type Limits = Required<Omit<ResizableSidebarOptions, 'widthVar'>>

interface State {
  options: Limits
  handle: HTMLDivElement
  onPointerDown: (e: PointerEvent) => void
  cleanupDrag: (() => void) | null
}

function clamp(value: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, value))
}

function readPersisted(key: string): number | null {
  try {
    const raw = localStorage.getItem(STORAGE_PREFIX + key)
    if (raw === null) return null
    const n = Number.parseFloat(raw)
    return Number.isFinite(n) ? n : null
  } catch {
    return null
  }
}

function writePersisted(key: string, width: number): void {
  try {
    localStorage.setItem(STORAGE_PREFIX + key, String(Math.round(width)))
  } catch {
    /* storage unavailable — silent */
  }
}

function applyDefaults(o: ResizableSidebarOptions): Limits {
  return {
    key: o.key,
    defaultWidth: o.defaultWidth,
    min: o.min ?? 140,
    max: o.max ?? 600,
  }
}

function buildHandle(): HTMLDivElement {
  const handle = document.createElement('div')
  handle.setAttribute('role', 'separator')
  handle.setAttribute('aria-orientation', 'vertical')
  handle.setAttribute('aria-label', m.chrome_sidebar_resize_handle_label())
  handle.className = 'uk-rsz'
  return handle
}

export function resizableSidebar(rawOptions: ResizableSidebarOptions): Attachment<HTMLElement> {
  return (el) => attachHandle(el, rawOptions)
}

function attachHandle(el: HTMLElement, rawOptions: ResizableSidebarOptions): () => void {
  const state: State = {
    options: applyDefaults(rawOptions),
    handle: buildHandle(),
    onPointerDown: () => {},
    cleanupDrag: null,
  }

  const applyWidth = (w: number) => {
    const clamped = clamp(w, state.options.min, state.options.max)
    // An inline width beats the narrower widths of the style sheet, so it
    // has to leave room for the column next to it by itself.
    el.style.width = `min(${clamped}px, ${MAX_SHARE})`
    el.style.flexShrink = '0'
    return clamped
  }

  // Initial width: persisted value if any, otherwise the caller's
  // default.  Either way we clamp so a stale stored value from an
  // older min/max never escapes the new bounds.
  const persisted = readPersisted(state.options.key)
  applyWidth(persisted ?? state.options.defaultWidth)

  el.after(state.handle)
  // Layout pixels, like the `left` they are written to.  A hidden column
  // (the drawer of a small window) has no width and no handle.  An open
  // drawer lies above the page, and so does its handle.
  const place = () => {
    const { style } = state.handle
    style.display = el.offsetWidth ? '' : 'none'
    style.left = `${el.offsetLeft + el.offsetWidth}px`
    // Stays when the column goes: the other views keep the place.
    const { widthVar } = rawOptions
    if (widthVar && el.offsetWidth) document.documentElement.style.setProperty(widthVar, `${el.offsetWidth}px`)
    const level = Number.parseInt(getComputedStyle(el).zIndex, 10)
    style.zIndex = Number.isNaN(level) ? '' : String(level)
  }
  place()
  const watcher = new ResizeObserver(place)
  watcher.observe(el)

  state.onPointerDown = (e: PointerEvent) => {
    if (e.button !== 0) return
    e.preventDefault()
    e.stopPropagation()
    state.handle.dataset.dragging = 'true'
    state.handle.setPointerCapture(e.pointerId)

    const startX = e.clientX
    // Layout-space width — `style.width` is a layout value, so
    // measuring visually would inflate it by the UI-scale zoom
    // (#191) and make the drag jump on the first move.
    const startWidth = anchorRect(el).width

    // Lock cursor + selection globally so dragging across other
    // panes doesn't snap to a text-select cursor mid-drag.
    const prevBodyCursor = document.body.style.cursor
    const prevBodyUserSelect = document.body.style.userSelect
    document.body.style.cursor = 'col-resize'
    document.body.style.userSelect = 'none'

    const onMove = (ev: PointerEvent) => {
      const dx = visualDeltaToLayout(ev.clientX - startX)
      applyWidth(startWidth + dx)
    }
    const onUp = () => {
      const finalWidth = anchorRect(el).width
      writePersisted(state.options.key, finalWidth)
      teardown()
    }
    const teardown = () => {
      document.removeEventListener('pointermove', onMove)
      document.removeEventListener('pointerup', onUp)
      document.removeEventListener('pointercancel', onUp)
      document.body.style.cursor = prevBodyCursor
      document.body.style.userSelect = prevBodyUserSelect
      delete state.handle.dataset.dragging
      state.cleanupDrag = null
    }
    state.cleanupDrag = teardown

    document.addEventListener('pointermove', onMove)
    document.addEventListener('pointerup', onUp)
    document.addEventListener('pointercancel', onUp)
  }

  state.handle.addEventListener('pointerdown', state.onPointerDown)

  return () => {
    state.cleanupDrag?.()
    watcher.disconnect()
    state.handle.removeEventListener('pointerdown', state.onPointerDown)
    state.handle.remove()
  }
}
