// Drag-to-resize for the compose panel.
//
// The panel sits in the bottom right corner, so it grows from its left
// edge, its top edge and the corner between them.  The size goes into
// `--uk-cmp-w` and `--uk-cmp-h`; the style sheet keeps it inside the
// window.  A double click gives the default size back.

import type { Attachment } from 'svelte/attachments'
import { layoutViewport, visualDeltaToLayout } from './coords'

const STORAGE_KEY = 'unkai.resize.compose'
const MIN = { w: 480, h: 420 }

interface Size {
  w?: number
  h?: number
}

function readSize(): Size {
  try {
    const { w, h } = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? '{}') ?? {}
    return { w: Number(w) || undefined, h: Number(h) || undefined }
  } catch {
    return {}
  }
}

function show(el: HTMLElement, size: Size) {
  for (const side of ['w', 'h'] as const) {
    const px = size[side]
    if (px) el.style.setProperty(`--uk-cmp-${side}`, `${px}px`)
    else el.style.removeProperty(`--uk-cmp-${side}`)
  }
}

export function resizableCorner(): Attachment<HTMLElement> {
  return (el) => {
    let size = readSize()
    show(el, size)

    const save = () => {
      show(el, size)
      try {
        localStorage.setItem(STORAGE_KEY, JSON.stringify(size))
      } catch {
        // Then it counts until the window closes.
      }
    }

    const handles = (
      [
        ['w', 'ew-resize', 'left:-4px;top:12px;bottom:12px;width:8px'],
        ['h', 'ns-resize', 'top:-4px;left:12px;right:12px;height:8px'],
        ['wh', 'nwse-resize', 'left:-4px;top:-4px;width:16px;height:16px'],
      ] as const
    ).map(([sides, cursor, place]) => {
      const handle = document.createElement('div')
      handle.style.cssText = `position:absolute;z-index:2;touch-action:none;cursor:${cursor};${place}`
      handle.addEventListener('pointerdown', (e) => {
        if (e.button !== 0) return
        e.preventDefault()
        handle.setPointerCapture(e.pointerId)
        // `offset*` are layout pixels, like the size that is set.
        const from = { x: e.clientX, y: e.clientY, w: el.offsetWidth, h: el.offsetHeight }
        const view = layoutViewport()
        const onMove = (move: PointerEvent) => {
          const next = { ...size }
          if (sides.includes('w')) {
            next.w = Math.min(view.width - 24, Math.max(MIN.w, from.w + visualDeltaToLayout(from.x - move.clientX)))
          }
          if (sides.includes('h')) {
            next.h = Math.min(view.height - 56, Math.max(MIN.h, from.h + visualDeltaToLayout(from.y - move.clientY)))
          }
          size = next
          show(el, size)
        }
        const onEnd = () => {
          handle.removeEventListener('pointermove', onMove)
          handle.removeEventListener('pointerup', onEnd)
          handle.removeEventListener('pointercancel', onEnd)
          save()
        }
        handle.addEventListener('pointermove', onMove)
        handle.addEventListener('pointerup', onEnd)
        handle.addEventListener('pointercancel', onEnd)
      })
      handle.addEventListener('dblclick', () => {
        size = {}
        save()
      })
      el.append(handle)
      return handle
    })

    return () => handles.forEach((handle) => handle.remove())
  }
}
