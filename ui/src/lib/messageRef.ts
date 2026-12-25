/**
 * What names one mail.  An IMAP UID counts per folder, so UID 5 exists
 * in every folder of every account: a mail is the account, the folder
 * and the UID together.  Everything in the UI that has to say "this
 * mail" passes a `MessageRef` and compares with `isSameMessage`.
 */

export interface MessageRef {
  accountId: string
  folder: string
  uid: number
}

/** The part of a mail-list row that names its mail. */
export interface MessageRow {
  account_id: string
  folder: string
  uid: number
}

export function refOf(row: MessageRow): MessageRef {
  return { accountId: row.account_id, folder: row.folder, uid: row.uid }
}

/** For maps, sets and `{#each}` keys. */
export function messageKey(mail: MessageRef): string {
  return `${mail.accountId}::${mail.folder}::${mail.uid}`
}

export function isSameMessage(
  a: MessageRef | null | undefined,
  b: MessageRef | null | undefined,
): boolean {
  return !!a && !!b && a.uid === b.uid && a.folder === b.folder && a.accountId === b.accountId
}

/** The UIDs grouped by where they are, for the calls that take one
 *  account, one folder and many UIDs. */
export function groupByFolder(
  mails: MessageRef[],
): { accountId: string; folder: string; uids: number[] }[] {
  const groups = new Map<string, { accountId: string; folder: string; uids: number[] }>()
  for (const { accountId, folder, uid } of mails) {
    const key = `${accountId}\0${folder}`
    const group = groups.get(key)
    if (group) group.uids.push(uid)
    else groups.set(key, { accountId, folder, uids: [uid] })
  }
  return [...groups.values()]
}

const LINK_SCHEME = 'mail://'

/** The link to a mail that notes and tasks carry. */
export function mailLink({ accountId, folder, uid }: MessageRef): string {
  return `${LINK_SCHEME}${accountId}/${encodeURIComponent(folder)}/${uid}`
}

/** Read a `mail://` link.  Notes and tasks can come from other people,
 *  so the caller has to check that the account is one of the user's. */
export function parseMailLink(link: string | null | undefined): MessageRef | null {
  // A folder can contain unescaped slashes in old links.
  const parts = /^mail:\/\/([^/]+)\/(.+)\/(\d+)$/i.exec(link ?? '')
  if (!parts) return null
  const uid = Number(parts[3])
  if (!Number.isSafeInteger(uid) || uid <= 0) return null
  let folder = parts[2]
  try {
    folder = decodeURIComponent(folder)
  } catch {
    // A stray `%` in the name: it was never escaped.
  }
  return { accountId: parts[1], folder, uid }
}
