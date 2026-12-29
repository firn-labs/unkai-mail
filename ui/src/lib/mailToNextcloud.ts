/** Notes and tasks made from a mail (#67, #92). */

import { m } from '../paraglide/messages'
import * as api from './api'
import { formatError } from './errors'
import type { OpenMail } from './mailAnswers'
import { wasEncrypted } from './mailDraft'
import { htmlToText } from './mailHtml'
import { isNextcloudSource } from './ncSources'

/** How the user learns that it worked, see `DesktopNotifications.tell`. */
type Tell = (title: string, body: string, alertText: string) => void

export interface MailRefWithSubject {
  account_id: string
  folder: string
  uid: number
  subject: string
  from: string
}

/** The Nextcloud things made from a mail go to.  Says so when there
 *  is none. */
export async function firstNextcloudId(): Promise<string | null> {
  try {
    const account = (await api.nextcloud.getNextcloudAccounts()).find(isNextcloudSource)
    if (!account) alert(m.mail_to_nextcloud_no_account())
    return account?.id ?? null
  } catch (e) {
    alert(m.mail_to_nextcloud_accounts_failed({ error: formatError(e) }))
    return null
  }
}

/** Into the first list.  The task links back to the mail. */
export async function createTaskFromMail(mail: MailRefWithSubject, tell: Tell) {
  const ncId = await firstNextcloudId()
  if (!ncId) return

  let lists: { id: string; display_name: string; name: string }[]
  try {
    lists = await api.tasks.listNextcloudTaskLists({ ncId })
    // Not synced yet, as every server has a list.
    if (lists.length === 0) lists = await api.tasks.syncNextcloudTaskLists({ ncId })
  } catch (e) {
    alert(m.mail_to_task_lists_failed({ error: formatError(e) }))
    return
  }
  if (lists.length === 0) {
    alert(m.mail_to_task_no_lists())
    return
  }
  const list = lists[0].display_name || lists[0].name

  try {
    await api.tasks.createNextcloudTaskFromMail({
      ncId,
      listId: lists[0].id,
      mailAccountId: mail.account_id,
      folder: mail.folder,
      uid: mail.uid,
      subject: mail.subject || '',
      from: mail.from || '',
    })
  } catch (e) {
    alert(m.mail_to_task_failed({ error: formatError(e) }))
    return
  }
  const title = mail.subject || m.mail_no_subject()
  tell(m.mail_to_task_added({ list }), title, m.mail_to_task_created({ title, list }))
}

/** With the headers, so that the note makes sense months later. */
export async function saveMailAsNote(mail: OpenMail, tell: Tell) {
  // The note holds the decrypted text, readable for the server.
  if (wasEncrypted(mail) && !confirm(m.note_from_encrypted_mail_confirm())) return
  const ncId = await firstNextcloudId()
  if (!ncId) return

  const headers = [
    `**${m.mail_header_from()}:** ${mail.from}`,
    mail.to.length ? `**${m.mail_header_to()}:** ${mail.to.join(', ')}` : null,
    mail.cc.length ? `**${m.mail_header_cc()}:** ${mail.cc.join(', ')}` : null,
    `**${m.mail_header_date()}:** ${new Date(mail.date).toLocaleString()}`,
  ].filter(Boolean)
  const text = (mail.body_text ?? '').trim()
  const body = text || (mail.body_html ? htmlToText(mail.body_html).trim() : '')
  const title = mail.subject || m.mail_no_subject()

  try {
    await api.notes.createNextcloudNote({
      ncId,
      title,
      content: `${headers.join('  \n')}\n\n---\n\n${body}`,
      category: 'Mail',
    })
  } catch (e) {
    alert(m.mail_to_note_failed({ error: formatError(e) }))
    return
  }
  tell(m.mail_to_note_saved(), title, m.mail_to_note_saved_title({ title }))
}
