/**
 * Desktop-platform affordances that aren't backend commands (#473):
 * OS notifications via the plugin, and the
 * custom-protocol asset URLs (`contact-photo://`,
 * `unkai-logo://`) that `convertFileSrc` turns into webview-loadable
 * URLs.
 *
 * Same rationale as `api/core`: components stay free of direct
 * `@tauri-apps/*` imports so the desktop-only surface is enumerable in
 * one file — this module IS the list of what a non-desktop build would
 * have to re-provide.
 *
 * File dialogs are not here: the Rust side opens them (`pick_*` and
 * `import_*` commands), because it only reads files that were chosen
 * in a dialog of its own.
 */

import { convertFileSrc } from '@tauri-apps/api/core'
import {
  isPermissionGranted,
  requestPermission,
  sendNotification,
  type Options as NotificationOptions,
} from '@tauri-apps/plugin-notification'

/* ── notifications (plugin path — the richer per-OS toast path is
 *    the `send_native_notification` backend command in api/system) ── */

export function notificationsPermissionGranted(): Promise<boolean> {
  return isPermissionGranted()
}

export function requestNotificationsPermission(): Promise<NotificationPermission> {
  return requestPermission()
}

export function showNotification(options: NotificationOptions | string): void {
  sendNotification(options)
}

/* ── custom-protocol asset URLs ────────────────────────────────── */

export function assetUrl(filePath: string, protocol?: string): string {
  return convertFileSrc(filePath, protocol)
}
