/**
 * Spawn a standalone Tauri webview window for the signature editor
 * (#314).
 *
 * Mirrors `standaloneComposeWindow.ts`: the new window is the same
 * Vite bundle, but `main.ts` checks `view=signature-editor` and
 * mounts `StandaloneSignatureEditor.svelte` instead of `App.svelte`.
 *
 * Save flow is auto-save, same as the inline editor in
 * `MailAccountSettings.svelte` — every keystroke (debounced) writes
 * through `update_account` from inside the popout and emits
 * `signature-updated-from-popout` so the settings panel in the main
 * window can refresh its in-memory `account.signature`.  When the
 * popout closes it emits `signature-popout-closed`, which is the
 * signal the main window uses to re-enable its inline editor.
 */

import { m } from '../paraglide/messages'
import { openPopout, takePopoutPayload } from './standalonePopoutWindow'

/** What we hand to the standalone window. */
export interface SignatureEditorPopoutPayload {
  /** Account row id this signature belongs to.  The popout looks
   *  the full account up via `get_accounts` rather than receiving
   *  the entire row — that
   *  avoids serialising fields the user isn't allowed to edit from
   *  this window (host / port / passwords stay backend-side). */
  accountId: string
  /** Friendly account label for the window title.  Falls back to
   *  the email address if the account has no display name set. */
  accountLabel: string
  /** Initial signature HTML.  Empty string when the account has no
   *  signature yet (the inline editor passes `account.signature ?? ''`). */
  initialHtml: string
}

export async function openSignatureEditorInStandaloneWindow(
  payload: SignatureEditorPopoutPayload,
): Promise<void> {
  await openPopout({
    view: 'signature-editor',
    payload,
    window: {
      title: m.signature_window_title({ account: payload.accountLabel }),
      width: 900,
      height: 700,
      minWidth: 500,
      minHeight: 400,
      focus: true,
    },
  })
}

/** See `takePopoutPayload`. */
export const takeSignatureEditorPopoutPayload = () => takePopoutPayload<SignatureEditorPopoutPayload>()

/* The popout's event names live in the typed registry in `api/events`
 * (#473); re-exported here so the window helper stays the popout's
 * single import point. */
export { SIGNATURE_UPDATED_EVENT, SIGNATURE_POPOUT_CLOSED_EVENT } from './api/events'
