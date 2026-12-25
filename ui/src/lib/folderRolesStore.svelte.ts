/** What the folders of the accounts are for, for the parts of the shell
 *  that only hold a folder's name. */

import * as api from './api'
import { folderRoles, type FolderRole } from './folderRole'
import { unifiedSpecialKind } from './unifiedFolders'

class FolderRolesStore {
  #byAccount = $state.raw<Record<string, Map<string, FolderRole>>>({})

  async load(accountId: string): Promise<void> {
    try {
      const roles = folderRoles(await api.mail.getCachedFolders({ accountId }))
      this.#byAccount = { ...this.#byAccount, [accountId]: roles }
    } catch (e) {
      console.warn('get_cached_folders for the folder roles failed:', e)
    }
  }

  /** `folder` can also be the name of a unified view. */
  roleOf(accountId: string | null, folder: string): FolderRole | undefined {
    return unifiedSpecialKind(folder) ?? this.#byAccount[accountId ?? '']?.get(folder)
  }
}

export const folderRolesStore = new FolderRolesStore()
