/** What the folders of the accounts are for and how they are called on
 *  screen, for the parts of the shell that only hold a folder's name. */

import * as api from './api'
import { folderRoles, titledFolders, type FolderLike, type FolderRole } from './folderRole'
import { displayFolderName, unifiedSpecialKind } from './unifiedFolders'

interface AccountFolders {
  roles: Map<string, FolderRole>
  titled: Map<string, FolderRole>
  /** One server uses the same for all folders. */
  delimiter: string | null
}

class FolderRolesStore {
  #byAccount = $state.raw<Record<string, AccountFolders>>({})

  async load(accountId: string): Promise<void> {
    try {
      const folders: FolderLike[] = await api.mail.getCachedFolders({ accountId })
      const roles = folderRoles(folders)
      const delimiter = folders.find((f) => f.delimiter)?.delimiter ?? null
      this.#byAccount = {
        ...this.#byAccount,
        [accountId]: { roles, titled: titledFolders(roles), delimiter },
      }
    } catch (e) {
      console.warn('get_cached_folders for the folder roles failed:', e)
    }
  }

  /** Load the accounts nobody has asked for yet. */
  loadMissing(accountIds: string[]): void {
    for (const id of accountIds) if (!this.#byAccount[id]) void this.load(id)
  }

  /** `folder` can also be the name of a unified view. */
  roleOf(accountId: string | null, folder: string): FolderRole | undefined {
    return unifiedSpecialKind(folder) ?? this.#byAccount[accountId ?? '']?.roles.get(folder)
  }

  /** The name to show.  `folder` can also be the name of a unified view. */
  nameOf(accountId: string | null | undefined, folder: string): string {
    const known = this.#byAccount[accountId ?? '']
    return displayFolderName(folder, known?.titled.get(folder), known?.delimiter)
  }
}

export const folderRolesStore = new FolderRolesStore()
