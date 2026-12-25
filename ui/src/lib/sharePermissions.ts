/** What a public Nextcloud link allows, as its own share dialog offers
 *  it.  The bits: 1 read, 2 update, 4 create, 8 delete, 16 share. */

import { m } from '../paraglide/messages'

export const SHARE_PERMISSIONS = [
  {
    value: 1,
    label: () => m.shares_view_perm_view_only(),
    hint: () => m.share_perm_view_only_hint(),
    folderOnly: false,
  },
  {
    value: 3,
    label: () => m.shares_view_perm_view_edit(),
    hint: () => m.share_perm_view_edit_hint(),
    folderOnly: false,
  },
  {
    value: 15,
    label: () => m.shares_view_perm_full(),
    hint: () => m.share_perm_full_hint(),
    folderOnly: true,
  },
  {
    value: 4,
    label: () => m.shares_view_perm_filedrop(),
    hint: () => m.share_perm_filedrop_hint(),
    folderOnly: true,
  },
] as const
