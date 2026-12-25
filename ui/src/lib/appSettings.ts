/**
 * Saving app settings.  The backend only takes the whole set, and
 * several places write to it (the settings panels, the updater, zooming
 * with the mouse wheel).  Whoever sends a copy it loaded earlier takes
 * back what the others saved since, so every change goes through here:
 * read the current settings, change them, save, one after the other.
 */

import * as api from './api'
import type { AppSettings } from './api'

let last: Promise<unknown> = Promise.resolve()

export function changeAppSettings(change: (settings: AppSettings) => void): Promise<AppSettings> {
  const saved = last.then(async () => {
    const settings = await api.settings.getAppSettings()
    change(settings)
    await api.settings.updateAppSettings({ newSettings: settings })
    return settings
  })
  last = saved.catch(() => {})
  return saved
}

/** The fields of `after` that are not the same in `before`. */
export function changedFields<T extends object>(before: T, after: T): Partial<T> {
  const changed: Partial<T> = {}
  for (const key of Object.keys(after) as (keyof T)[]) {
    if (JSON.stringify(before[key]) !== JSON.stringify(after[key])) changed[key] = after[key]
  }
  return changed
}
