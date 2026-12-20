/**
 * Local mail archives and importing mail from files (#658).
 *
 * An archive's folders and messages are read through `api.mail` with
 * the archive's id as `accountId`.
 */

import { call } from './core'
import type { Account, MailFileContents, MailImportJob, MailImportRequest } from './types'

export function listArchives(): Promise<Account[]> {
  return call('list_archives')
}

export function renameArchive(args: { accountId: string; name: string }): Promise<void> {
  return call('rename_archive', args)
}

/** Deletes the copy inside Unkai.  The imported file is untouched. */
export function removeArchive(args: { accountId: string }): Promise<void> {
  return call('remove_archive', args)
}

/** Path of the file the user picked, `null` if they cancelled. */
export function pickMailFile(): Promise<string | null> {
  return call('pick_mail_file')
}

export function inspectMailFile(args: { path: string }): Promise<MailFileContents> {
  return call('inspect_mail_file', args)
}

/** The mail accounts an import can copy into. */
export function listImportAccounts(): Promise<Account[]> {
  return call('list_import_accounts')
}

/** Resolves once the import is accepted; it then runs in the
 *  background, also after a restart.  Components follow it through `mailImportsStore`. */
export function startMailImport(args: { request: MailImportRequest }): Promise<void> {
  return call('start_mail_import', args)
}

/** Oldest first. */
export function listMailImports(): Promise<MailImportJob[]> {
  return call('list_mail_imports')
}

/** Continue an import whose upload ended early. */
export function resumeMailImport(args: { importId: string }): Promise<void> {
  return call('resume_mail_import', args)
}

/** Take an import that has ended off the list.  It can't be continued
 *  after this. */
export function dismissMailImport(args: { importId: string }): Promise<void> {
  return call('dismiss_mail_import', args)
}

export function cancelMailImport(args: { importId: string }): Promise<boolean> {
  return call('cancel_mail_import', args)
}
