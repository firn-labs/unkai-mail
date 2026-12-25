/**
 * A cache or settings file that can't be read is renamed, and the app
 * starts with an empty one.  The user is told once per file, because
 * mail that only exists here (outbox, archives) may be in it.
 */

import { m } from '../paraglide/messages'
import * as api from './api'

const TOLD_KEY = 'unkai.files-set-aside-told'

function told(): string[] {
  try {
    const list: unknown = JSON.parse(localStorage.getItem(TOLD_KEY) ?? '[]')
    return Array.isArray(list) ? list : []
  } catch {
    return []
  }
}

export async function reportFilesSetAside(): Promise<void> {
  try {
    const known = told()
    const fresh = (await api.settings.listFilesSetAside()).filter((f) => !known.includes(f))
    if (fresh.length === 0) return
    localStorage.setItem(TOLD_KEY, JSON.stringify([...known, ...fresh]))
    alert(m.files_set_aside({ files: fresh.join('\n') }))
  } catch (e) {
    console.warn('listing the files set aside failed:', e)
  }
}
