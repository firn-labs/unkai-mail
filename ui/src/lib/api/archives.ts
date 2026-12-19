/**
 * Local mail archives and importing mail from files (#658).
 *
 * An archive's folders and messages are read through `api.mail` with
 * the archive's id as `accountId`.
 */

import { call } from './core'
import type { Account, MailFileContents, MailImportReport, MailImportRequest } from './types'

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

/** Runs until everything is copied.  Progress arrives as
 *  `mail-import-progress` events carrying the same `importId`. */
export function importMailFile(args: { request: MailImportRequest }): Promise<MailImportReport> {
  return call('import_mail_file', args)
}

export function cancelMailImport(args: { importId: string }): Promise<boolean> {
  return call('cancel_mail_import', args)
}
