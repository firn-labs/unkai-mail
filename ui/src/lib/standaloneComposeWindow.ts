/**
 * Spawn a standalone Tauri webview window for Compose (#110).
 *
 * The new window is the same Vite bundle, but `main.ts` checks
 * `view=compose` and mounts `StandaloneCompose.svelte` instead of
 * `App.svelte`.  All the window plumbing — payload stash, label,
 * profile registration, parent threading — lives in the shared
 * `standalonePopoutWindow.ts` helper (#535).
 */

import type { ComposeInitial } from './Compose.svelte'
import { m } from '../paraglide/messages'
import { openPopout, takePopoutPayload } from './standalonePopoutWindow'

/** What we hand to the standalone window. Same shape as
 *  ComposeInitial plus the From-account selection (which lives on
 *  Compose itself, separate from the modal-open accountId prop). */
export interface ComposePopoutPayload {
  accountId: string
  initial: ComposeInitial
}

export async function openComposeInStandaloneWindow(
  payload: ComposePopoutPayload,
): Promise<void> {
  // `focus: true` makes the new window come up in the foreground —
  // matters most for #304, where the trigger is a button click in
  // a popped-out mail window and the user is staring at that
  // surface, not the main window.  Tauri's WindowBuilder default
  // is platform-dependent, so we set it explicitly.
  await openPopout({
    view: 'compose',
    payload,
    window: {
      title: payload.initial.subject || m.compose_window_title(),
      width: 800,
      height: 700,
      minWidth: 500,
      minHeight: 400,
      focus: true,
    },
  })
}

/** See `takePopoutPayload`. */
export const takeComposePopoutPayload = () => takePopoutPayload<ComposePopoutPayload>()
