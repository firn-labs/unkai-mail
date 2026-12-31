/**
 * The window frame the app draws itself on Windows.
 *
 * Windows has no title bar of its own there: the top bar, or a free strip
 * in windows without one, takes over moving the window, and
 * `WindowFrame.svelte` brings the buttons.  On macOS and Linux the system
 * draws the frame and nothing in here does anything.
 *
 * This is the only place that knows the platform and calls the window.
 * The Rust side is `use_own_frame` and `start_drag` in `src-tauri/src/windows.rs`.
 */

import { getCurrentWindow } from '@tauri-apps/api/window'
import { startWindowDrag } from './api/system'

/** `main` has the top bar, `popout` a strip above its content. */
export type FrameKind = 'main' | 'popout'

/** The three buttons in layout pixels, as `--uk-win-w` in `components.css`. */
export const FRAME_BUTTONS_WIDTH = 132

/** The popouts (`?view=…`) that get the buttons.  The reminder is a card
 *  without a frame and has its own way to close. */
const FRAMED_POPOUTS = ['mail', 'mailfile', 'compose', 'event-editor', 'signature-editor']

export function drawsOwnFrame(userAgent: string): boolean {
  // i18n-ignore: part of the user agent
  return userAgent.includes('Windows NT')
}

export const hasOwnFrame = typeof navigator !== 'undefined' && drawsOwnFrame(navigator.userAgent)

/** The frame for a route of `main.ts`; `null` if the app draws none. */
export function frameOf(view: string | null, own = hasOwnFrame): FrameKind | null {
  if (!own || view === 'reminder') return null
  return view && FRAMED_POPOUTS.includes(view) ? 'popout' : 'main'
}

/**
 * Lets the user move the window by the free area of an element, and
 * maximise it with a double click.  What is inside of it stays clickable.
 *
 * Not `data-tauri-drag-region`: a click on the bar of a maximised window
 * would switch off moving for good (`start_drag` in `windows.rs`).
 */
export function dragRegion(node: HTMLElement): (() => void) | void {
  if (!hasOwnFrame) return
  const onDown = (e: MouseEvent) => {
    if (e.target !== node || e.button !== 0) return
    // No text cursor and no selection.  The click still reaches the
    // document, where open menus wait for it to close.
    e.preventDefault()
    if (e.detail === 2) toggleMaximizeWindow()
    else if (e.detail === 1) report(startWindowDrag())
  }
  node.addEventListener('mousedown', onDown)
  return () => node.removeEventListener('mousedown', onDown)
}

function report(action: Promise<unknown>) {
  void action.catch((e) => console.warn('window action failed:', e))
}

export const minimizeWindow = () => report(getCurrentWindow().minimize())
export const toggleMaximizeWindow = () => report(getCurrentWindow().toggleMaximize())
/** Asks the window to close, so that the tray setting and unsaved work are
 *  respected.  Never `destroy()`. */
export const closeWindow = () => report(getCurrentWindow().close())

/** Tells whether the window is maximised, now and after every change. */
export function watchMaximized(onchange: (maximized: boolean) => void): () => void {
  let timer: ReturnType<typeof setTimeout> | undefined
  let stopped = false
  const ask = () =>
    getCurrentWindow()
      .isMaximized()
      .then((maximized) => {
        if (!stopped) onchange(maximized)
      })
      .catch((e) => console.warn('is_maximized failed:', e))
  // Pulling at an edge resizes many times a second.
  const onResize = () => {
    clearTimeout(timer)
    timer = setTimeout(ask, 80)
  }
  void ask()
  window.addEventListener('resize', onResize)
  return () => {
    stopped = true
    clearTimeout(timer)
    window.removeEventListener('resize', onResize)
  }
}
