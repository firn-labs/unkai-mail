/**
 * archivesStore — the local mail archives of this profile (#658).
 *
 * Kept apart from `accountsStore`, so archives can't end up in
 * anything that sends, syncs or merges accounts.  Like there, which
 * archive is open is App.svelte's concern.
 */

import * as api from './api'
import type { Account } from './api'
import { formatError } from './errors'

class ArchivesStore {
  /** Oldest first. */
  list = $state<Account[]>([])

  /** Why the last load failed, '' when it worked. */
  error = $state('')

  async load(): Promise<Account[]> {
    try {
      this.list = await api.archives.listArchives()
      this.error = ''
    } catch (e) {
      console.warn('list_archives failed:', e)
      this.error = formatError(e)
    }
    return this.list
  }
}

export const archivesStore = new ArchivesStore()
