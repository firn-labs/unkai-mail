/**
 * Single funnel for all backend command IPC (#473).
 *
 * Components never import `@tauri-apps/api` directly — they import the
 * typed wrappers from the sibling domain modules (`api/mail`,
 * `api/contacts`, …), each of which routes through `call()` below.
 * That buys three things:
 *
 *   1. Command names and argument keys are compile-checked: renaming a
 *      Rust command or parameter breaks the build here instead of
 *      failing silently at runtime.
 *   2. Cross-cutting concerns (error normalisation, logging, a locked-
 *      vault interceptor) have exactly one place to live.
 *   3. The transport is swappable: anything that can satisfy this
 *      module's contract (e.g. HTTP in a future self-hosted build) can
 *      replace Tauri IPC without touching a single component.
 *
 * The window-management helpers (`standalone*Window.ts`,
 * `reminderPopupWindow.ts`, `attachmentOpen.ts`) are the one sanctioned
 * exception to the no-direct-Tauri rule — opening webview windows is
 * genuinely window plumbing, not backend IPC.
 */

import { invoke } from '@tauri-apps/api/core'
import { encodeBytes } from '../bytes'

export function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  return invoke<T>(cmd, args && (encodeBytes(args) as Record<string, unknown>))
}

/** For commands that answer with the contents of a file. */
export async function callForBytes(
  cmd: string,
  args?: Record<string, unknown>,
): Promise<Uint8Array<ArrayBuffer>> {
  return new Uint8Array(await call<ArrayBuffer>(cmd, args))
}

/** The same, where the backend answers with nothing if there is no file. */
export async function callForMaybeBytes(
  cmd: string,
  args?: Record<string, unknown>,
): Promise<Uint8Array<ArrayBuffer> | null> {
  const bytes = await callForBytes(cmd, args)
  return bytes.length > 0 ? bytes : null
}
