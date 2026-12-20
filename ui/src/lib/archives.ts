/**
 * Helpers for local mail archives (#658).
 *
 * An archive is opened with the same commands as a mail account, but
 * nothing in it can be sent or synced, and deleting is always final.
 * Mail and folders can be moved and renamed, but only inside the
 * archive.  Components ask `isArchive` before offering anything else.
 */

import type { MailFileFolder, MailImportJob } from './api'
import type { IconName } from './Icon.svelte'

/** Same prefix as `unkai_core::archive_id`. */
export function isArchive(accountId: string | null | undefined): boolean {
  return !!accountId?.startsWith('archive-')
}

/** The folder to show when an archive is opened. */
export function firstArchiveFolder(
  folders: { name: string; attributes: string[] }[],
): string | null {
  const inbox = folders.find((f) => f.attributes.includes('\\Inbox'))
  return (inbox ?? folders[0])?.name ?? null
}

/** Default name for an archive: the file name.  The title stored in a
 *  file is often just "Outlook Data File". */
export function archiveNameFromPath(path: string): string {
  const file = path.split(/[\\/]/).pop() ?? ''
  return file.replace(/\.[^.]+$/, '').trim() || file
}

/** What an import can bring over, with the icon of its folders. */
const importable: Partial<Record<MailFileFolder['kind'], IconName>> = {
  mail: 'files',
  contact: 'contacts',
  event: 'calendar',
  task: 'tasks',
  note: 'notes',
}

export function isImportable(folder: MailFileFolder): boolean {
  return folder.kind in importable
}

export function importFolderIcon(folder: MailFileFolder): IconName {
  return importable[folder.kind] ?? 'files'
}

/** Where an import put its mail, the archive first.  Empty if it had
 *  no mail. */
export function importTarget(job: MailImportJob): { archiveId?: string; accountId?: string } {
  if (job.state !== 'done') return {}
  if (job.report.archive) return { archiveId: job.report.archive.id }
  return job.accountId ? { accountId: job.accountId } : {}
}

/** The folders to choose from with their indentation, parents first.
 *  A folder that can't be imported is only there if it has others below
 *  it, because the tree would have a gap without it. */
export function importFolderRows(
  folders: MailFileFolder[],
): { folder: MailFileFolder; depth: number }[] {
  const byId = new Map(folders.map((f) => [f.id, f]))
  const needed = new Set<number>()
  for (const folder of folders.filter(isImportable)) {
    for (
      let f: MailFileFolder | undefined = folder;
      f && !needed.has(f.id);
      f = f.parent == null ? undefined : byId.get(f.parent)
    ) {
      needed.add(f.id)
    }
  }
  const depths = new Map<number, number>()
  return folders
    .filter((f) => needed.has(f.id))
    .map((folder) => {
      const depth = folder.parent == null ? 0 : (depths.get(folder.parent) ?? -1) + 1
      depths.set(folder.id, depth)
      return { folder, depth }
    })
}

/** Tick or untick a folder together with those below it. */
export function toggleFolder(
  folders: MailFileFolder[],
  chosen: ReadonlySet<number>,
  id: number,
  on: boolean,
): Set<number> {
  const branch = new Set([id])
  const next = new Set(chosen)
  // Parents come first in the list.
  for (const f of folders) {
    if (f.parent != null && branch.has(f.parent)) branch.add(f.id)
    if (!branch.has(f.id) || !isImportable(f)) continue
    if (on) next.add(f.id)
    else next.delete(f.id)
  }
  return next
}
