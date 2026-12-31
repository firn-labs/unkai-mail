/**
 * THE shared popout-window helper (#535).
 *
 * Every standalone window (compose #110, mail reader #104, .eml
 * viewer #254, event editor #304, signature editor #314, reminder
 * popup #203, NC attachment viewer #162) used to hand-roll the
 * same pattern: leave a payload → `new WebviewWindow(label, { url: 'index.html?view=…' })`
 * → the standalone component takes it on mount.  This
 * module owns that pattern once, and adds the two #535 duties the
 * copies would each have needed:
 *
 *   1. **Profile registration** — before the window is created,
 *      `register_popout_window` maps its label to the calling
 *      window's profile in the backend registry, so the popout's
 *      very first IPC command already resolves to the right
 *      profile (a work-profile popout must talk to the work
 *      profile's cache).  Unregistered labels fall back to the
 *      startup profile.
 *   2. **Parent threading** — the URL carries `parent=<label>`:
 *      the window the popout's handoff events should target (see
 *      `api/events.emitAppEventToParent`).  A popout spawned from
 *      another popout forwards its own parent, so handoffs always
 *      land in the primary window that started the chain.
 *
 * The payload waits in the memory of the backend, by window label
 * (`src-tauri/src/handoff.rs`).  Nothing is written to the disk, and
 * attachments may be as large as they like.
 */

import { getCurrentWebviewWindow, WebviewWindow } from '@tauri-apps/api/webviewWindow'
import { m } from '../paraglide/messages'
import * as api from './api'
import { parseWithBytes, stringifyWithBytes } from './bytes'
import { parentWindowLabel } from './windowContext'
import { hasOwnFrame } from './windowFrame'

/** The `WebviewWindow` options the popouts actually use. */
export interface PopoutWindowOptions {
  title: string
  width: number
  height: number
  minWidth?: number
  minHeight?: number
  resizable?: boolean
  decorations?: boolean
  alwaysOnTop?: boolean
  skipTaskbar?: boolean
  focus?: boolean
  x?: number
  y?: number
}

export interface PopoutSpec {
  /** `main.ts` route (`?view=…`); doubles as the label prefix, so
   *  it must stay within the window patterns declared in
   *  `src-tauri/capabilities/default.json`. */
  view: 'mail' | 'mailfile' | 'compose' | 'reminder' | 'event-editor' | 'signature-editor'
  /** What the window needs to start; see `takePopoutPayload`. */
  payload?: unknown
  /** Extra URL query params (mail/mailfile state). */
  params?: Record<string, string>
  window: PopoutWindowOptions
}

/**
 * Open a standalone popout window.  Resolves once the window is
 * created (not mounted).
 */
export async function openPopout(spec: PopoutSpec): Promise<WebviewWindow> {
  const label = `${spec.view}-${crypto.randomUUID().replaceAll('-', '')}`

  const params = new URLSearchParams({ view: spec.view, ...(spec.params ?? {}) })
  if (spec.payload !== undefined) {
    await api.system.putPopoutPayload({ label, payload: stringifyWithBytes(spec.payload) })
  }
  // Handoff events target the primary window that started the
  // chain: a primary window hands its own label down, a popout
  // forwards the parent it was given.
  params.set('parent', parentWindowLabel ?? getCurrentWebviewWindow().label)

  // Map the label to this window's profile BEFORE creation (#535)
  // — awaited, so the popout's first command can't race the
  // registration and fall back to the startup profile.
  try {
    await api.system.registerPopoutWindow({ label })
  } catch (e) {
    console.warn('popout profile registration failed (startup-profile fallback):', e)
  }

  return new WebviewWindow(label, {
    url: `index.html?${params.toString()}`,
    // On Windows the page brings the buttons (`WindowFrame.svelte`).
    ...(hasOwnFrame && { decorations: false }),
    ...spec.window,
  })
}

/**
 * Open a popout onto an external URL (the NC attachment viewer) —
 * same window plumbing, no app bundle, no payload.  The label
 * still gets a fresh UUID under the given prefix; no profile
 * registration, because the external page never issues IPC.  It keeps the
 * system frame everywhere: a foreign page has no buttons of ours.
 *
 * Throws unless it is a web address: a server can put anything into the
 * links it sends us.
 */
export function openExternalPopout(
  labelPrefix: string,
  url: string,
  options: PopoutWindowOptions,
): WebviewWindow {
  if (!/^https?:$/.test(new URL(url).protocol)) throw new Error(m.popout_not_web_address({ url }))
  const label = `${labelPrefix}-${crypto.randomUUID().replaceAll('-', '')}`
  return new WebviewWindow(label, { url, ...options })
}

/**
 * The payload of this window.  Only the first call gets it; `null` when
 * there is none, for example after a reload.
 */
export async function takePopoutPayload<T>(): Promise<T | null> {
  try {
    const json = await api.system.takePopoutPayload()
    return json === null ? null : (parseWithBytes(json) as T)
  } catch (e) {
    console.warn('takePopoutPayload failed:', e)
    return null
  }
}
