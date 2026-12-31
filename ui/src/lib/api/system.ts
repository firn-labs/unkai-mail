/**
 * Desktop-shell integration: native notifications, window/app
 * lifecycle, external openers (Office/PDF/print/URL), mailto/file
 * handoff, fonts, and the dialog-paired attachment save (#477).
 *
 * Generated wrappers over the backend commands (#473) — one typed
 * function per `#[tauri::command]`. Argument keys mirror the Rust
 * parameter names (camelCased, as Tauri expects on the wire).
 */

import { call } from './core'
import type {
  ViewerFile,
} from './types'

export function sendNativeNotification(args: {
  title: string
  body: string
  accountId?: string | null
  folder?: string | null
  uid?: number | null
}): Promise<boolean> {
  return call('send_native_notification', args)
}

export function getNotificationIconPath(): Promise<string> {
  return call('get_notification_icon_path')
}

/**
 * Map a soon-to-be-created popout window's label to the calling
 * window's profile (#535).  The shared popout helper awaits this
 * BEFORE `new WebviewWindow(...)` so the popout's very first
 * command already resolves to the right profile.
 */
export function registerPopoutWindow(args: { label: string }): Promise<void> {
  return call('register_popout_window', args)
}

/** Leave JSON for a popout that is about to open. */
export function putPopoutPayload(args: { label: string; payload: string }): Promise<void> {
  return call('put_popout_payload', args)
}

/** What was left for this window, once. */
export function takePopoutPayload(): Promise<string | null> {
  return call('take_popout_payload')
}

export function quitApp(): Promise<void> {
  return call('quit_app')
}

/** How this window answers `save-work`; see `saveWork.ts`. */
export function answerFarewell(args: {
  answer: 'saving' | 'asking' | 'leave' | 'stay'
}): Promise<void> {
  return call('answer_farewell', args)
}

export function restartApp(): Promise<void> {
  return call('restart_app')
}

/** The running app's version, from `tauri.conf.json` (#229). */
export function getAppVersion(): Promise<string> {
  return call('get_app_version')
}

export function openUrl(args: { url: string }): Promise<void> {
  return call('open_url', args)
}

export function openDefaultAppsSettings(): Promise<void> {
  return call('open_default_apps_settings')
}

/* ── login item ─────────────────────────────────────────────────
 * Routed through Rust rather than `@tauri-apps/plugin-autostart`
 * so debug builds can refuse to register a console binary as the
 * OS autostart entry (#577); release builds delegate to the
 * plugin unchanged. */

export function setAutostart(enabled: boolean): Promise<void> {
  return call('set_autostart', { enabled })
}

export function isAutostartEnabled(): Promise<boolean> {
  return call('is_autostart_enabled')
}

export function takePendingMailtoUrls(): Promise<string[]> {
  return call('take_pending_mailto_urls')
}

export function takePendingFilesToOpen(): Promise<string[]> {
  return call('take_pending_files_to_open')
}

/**
 * #536 — stamp this window with its profile's identity: the title
 * ("Unkai Mail — Work") and the composited window/taskbar icon
 * (PNG bytes rendered by `profileIcon.ts`; `iconPng` omitted keeps
 * the window's current icon).  Primary windows only — the backend
 * ignores calls from popouts.
 */
export function setWindowIdentity(args: {
  title: string
  iconPng?: Uint8Array | null
}): Promise<void> {
  return call('set_window_identity', args)
}

/** Lets the pressed mouse button move this window.  Only `dragRegion` in
 *  `windowFrame.ts` calls it. */
export function startWindowDrag(): Promise<void> {
  return call('start_window_drag')
}

export function listSystemFonts(): Promise<string[]> {
  return call('list_system_fonts')
}

export function printAttachment(args: { fileName: string; bytes: Uint8Array }): Promise<void> {
  return call('print_attachment', args)
}

/**
 * #574 — "desktop" share-open mode: the backend downloads the
 * Nextcloud file at `path` into a temp folder and hands it to the
 * OS default app for its type. Bytes and the temp path both stay
 * on the Rust side.
 */
export function openNextcloudFileInDesktopApp(args: {
  ncId: string
  path: string
}): Promise<void> {
  return call('open_nextcloud_file_in_desktop_app', args)
}

export function viewerOpenAttachment(args: {
  ncId: string
  filename: string
  data: Uint8Array
  contentType?: string | null
}): Promise<ViewerFile> {
  return call('viewer_open_attachment', args)
}

export function viewerCloseAttachment(args: { ncId: string; tempPath: string }): Promise<void> {
  return call('viewer_close_attachment', args)
}

export function viewerSweepTemp(args: { ncId: string }): Promise<number> {
  return call('viewer_sweep_temp', args)
}

/**
 * #477 — attachment Download with the "Save As" dialog and the
 * fetch + write on the Rust side; no filesystem path (and no
 * multi-MB byte array) crosses the IPC boundary. `pgpPassphrase`
 * non-null routes through the decrypt-aware fetch (empty string =
 * keychain auto-unlock). Resolves to the chosen path, or `null`
 * when the user cancels.
 */
export function saveAttachmentAs(args: {
  accountId: string
  folder: string
  uid: number
  partId: number
  fileName: string
  pgpPassphrase?: string | null
}): Promise<string | null> {
  return call('save_attachment_as', args)
}
