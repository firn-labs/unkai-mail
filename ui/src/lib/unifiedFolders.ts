import type { FolderRole } from './folderRole'
import { m } from '../paraglide/messages'

/**
 * Sentinel folder names used to route the global "All Sent" / "All
 * Drafts" entries through the same `selectedFolder` channel as real
 * IMAP folders.
 *
 * The unified Inbox can reuse the literal `INBOX` because that name
 * is canonical across every IMAP server we'd ship against; Sent and
 * Drafts can't (English `Sent`, German `Gesendete Elemente`, Gmail
 * `[Gmail]/Sent Mail`, …), so the sentinels below tell `MailList` and
 * the backend "this isn't a real folder name — resolve each account's
 * actual Sent/Drafts via `pick_*_folder` and merge."
 *
 * Picked with leading-and-trailing double underscores so an IMAP
 * server can't return a real folder that collides. The matching
 * routes on the backend live in `fetch_unified_special_envelopes`
 * (network) and `get_unified_special_cached_envelopes` (cache).
 */
export const UNIFIED_SENT_FOLDER = '__UnifiedSent__'
export const UNIFIED_DRAFTS_FOLDER = '__UnifiedDrafts__'
export const UNIFIED_JUNK_FOLDER = '__UnifiedJunk__'
export const UNIFIED_ARCHIVE_FOLDER = '__UnifiedArchive__'
export const UNIFIED_TRASH_FOLDER = '__UnifiedTrash__'

/** Backend-side identifier for the special-use kind a unified folder
 *  is aggregating. Matches the strings the Rust `unified_role`
 *  helper accepts. */
export type UnifiedSpecialKind = 'sent' | 'drafts' | 'junk' | 'archive' | 'trash'

/** Map a sentinel folder name back to the special-use kind the
 *  backend expects, or `null` if the folder isn't a unified special
 *  sentinel. Callers branch on the non-null result to dispatch to
 *  `fetch_unified_special_envelopes` / `get_unified_special_cached_envelopes`. */
export function unifiedSpecialKind(folder: string): UnifiedSpecialKind | null {
  switch (folder) {
    case UNIFIED_SENT_FOLDER:
      return 'sent'
    case UNIFIED_DRAFTS_FOLDER:
      return 'drafts'
    case UNIFIED_JUNK_FOLDER:
      return 'junk'
    case UNIFIED_ARCHIVE_FOLDER:
      return 'archive'
    case UNIFIED_TRASH_FOLDER:
      return 'trash'
    default:
      return null
  }
}

const ROLE_NAMES: Record<FolderRole, () => string> = {
  inbox: m.folder_name_inbox,
  drafts: m.folder_name_drafts,
  sent: m.folder_name_sent,
  flagged: m.folder_name_flagged,
  archive: m.folder_name_archive,
  junk: m.folder_name_junk,
  trash: m.folder_name_trash,
}

/** The name of a folder on screen.  A unified view and a folder with a
 *  role from `titledFolders` have one in the language of the app.  Any
 *  other name is the user's own and only loses the path before it.
 *
 *  Who only has the name of a folder asks `folderRolesStore.nameOf`. */
export function displayFolderName(
  folder: string,
  role?: FolderRole,
  delimiter: string | null = null,
): string {
  const known = unifiedSpecialKind(folder) ?? role
  if (known) return ROLE_NAMES[known]()
  if (folder.toUpperCase() === 'INBOX') return m.folder_name_inbox()
  return folder.split(delimiter || '/').at(-1) || folder
}
