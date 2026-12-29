/**
 * What a mail keeps on its way through Compose, however often it is
 * saved, reopened and sent.  Pure functions, so that the whole way can
 * be tested without the editor.
 */

import type { OutgoingEmail, RepliedTo } from './api/types'
import type { Attachment, ComposeInitial, Protection } from './Compose.svelte'
import { joinAddressList } from './fromHeader'

/** The headers that put a mail into its thread (RFC 5322 §3.6.4), as
 *  they go out.  IDs are without angle brackets, the oldest first. */
export interface Threading {
  in_reply_to: string | null
  references: string[]
  /** The account a draft was opened from.  The backend looks there for
   *  the answered mail, even if another account sends the answer. */
  draftAccountId?: string
}

export interface ThreadedMail {
  message_id?: string | null
  in_reply_to?: string | null
  references_ids?: string[]
}

/** For an answer to `parent`.  Without the parent's Message-ID the
 *  answer can't be threaded. */
export function threadingForReply(parent: ThreadedMail): Threading {
  const id = parent.message_id
  if (!id) return { in_reply_to: null, references: [] }
  return { in_reply_to: id, references: [...(parent.references_ids ?? []), id] }
}

/** For a draft that is edited again: exactly what it has.  Its own
 *  Message-ID doesn't belong in there, nobody ever got that mail. */
export function threadingOfDraft(draft: ThreadedMail): Threading {
  return {
    in_reply_to: draft.in_reply_to ?? null,
    references: [...(draft.references_ids ?? [])],
  }
}

/** What the backend is told about the answered mail (#255): the mail
 *  itself, or only where the draft of the answer was. */
export function answeredMail(
  initial: Pick<ComposeInitial, 'repliedTo' | 'threading'> | undefined,
): RepliedTo | null {
  if (initial?.repliedTo) return initial.repliedTo
  const accountId = initial?.threading?.draftAccountId
  return accountId ? { accountId } : null
}

/** The way back, for a mail that is edited again in the outbox. */
export function answerFromOutbox(
  outgoing: { in_reply_to?: string | null; references?: string[] },
  answered: Partial<NonNullable<ComposeInitial['repliedTo']>> | null,
  sendingAccountId: string,
): Pick<ComposeInitial, 'repliedTo' | 'threading'> {
  const { accountId, folder, uid, kind } = answered ?? {}
  const threading: Threading = {
    in_reply_to: outgoing.in_reply_to ?? null,
    references: outgoing.references ?? [],
  }
  if (folder === undefined || uid === undefined || !kind) {
    return { threading: accountId ? { ...threading, draftAccountId: accountId } : threading }
  }
  // Rows from an older version don't name the account.
  return { threading, repliedTo: { accountId: accountId ?? sendingAccountId, folder, uid, kind } }
}

export interface ProtectedMail {
  protection?: string | null
  /** `'pgp'` or `'smime'`, only known right after decrypting. */
  encrypted_with?: string | null
}

/** #341 — does this message carry an encrypted payload?  Both
 *  the encrypt-only and the signed-and-encrypted variants from
 *  the receive path qualify.  The third `"encrypted-cannot-decrypt"`
 *  state from the JMAP-no-raw-blob fallback is intentionally
 *  excluded — we can't decrypt those locally so the Reply/Forward
 *  flow can't carry a quoted body anyway. */
export function wasEncrypted(mail: ProtectedMail): boolean {
  return mail.protection === 'encrypted' || mail.protection === 'signed-and-encrypted'
}

/** An answer or a draft stays encrypted, with PGP or S/MIME like the
 *  mail it comes from (#700). */
export function keepEncrypted(
  mail: ProtectedMail,
): Pick<ComposeInitial, 'encryptByDefault' | 'protection'> {
  if (!wasEncrypted(mail)) return {}
  return {
    encryptByDefault: true,
    protection: mail.encrypted_with
      ? { encryption_mode: mail.encrypted_with, signing_enabled: false }
      : undefined,
  }
}

interface DecryptedMail extends ThreadedMail {
  body_text: string | null
  body_html?: string | null
  attachments: unknown[]
  encrypted_with?: string | null
}

/** `mail` with what only decrypting it brings to light.  The threading
 *  headers may be inside the encrypted part only. */
export function withDecrypted<T extends ThreadedMail>(mail: T, decrypted: DecryptedMail): T {
  return {
    ...mail,
    body_text: decrypted.body_text,
    body_html: decrypted.body_html,
    attachments: decrypted.attachments,
    encrypted_with: decrypted.encrypted_with,
    in_reply_to: decrypted.in_reply_to ?? mail.in_reply_to,
    references_ids: decrypted.references_ids?.length
      ? decrypted.references_ids
      : mail.references_ids,
  }
}

export interface DraftToReopen extends ThreadedMail, ProtectedMail {
  account_id: string
  folder: string
  uid: number
  to: string[]
  cc: string[]
  bcc?: string[]
  subject: string
  body_text: string | null
  body_html: string | null
  remote_images_shown?: boolean
}

/** A draft from the Drafts folder, back in Compose. */
export function reopenedDraft(mail: DraftToReopen, attachments: Attachment[]): ComposeInitial {
  return {
    to: joinAddressList(mail.to),
    cc: joinAddressList(mail.cc),
    bcc: joinAddressList(mail.bcc ?? []),
    subject: mail.subject,
    bodyHtml: mail.body_html || undefined,
    bodyText: mail.body_text ?? '',
    remoteImagesShown: mail.remote_images_shown,
    attachments,
    threading: { ...threadingOfDraft(mail), draftAccountId: mail.account_id },
    ...keepEncrypted(mail),
    draftSource: { accountId: mail.account_id, folder: mail.folder, uid: mail.uid },
    // The saved draft body already carries the signature Compose
    // appended on its previous save — re-stamping a fresh one
    // here would stack signatures on every edit/save round-trip
    // (#292 follow-up).  Same idiom the edit-from-outbox path
    // uses (#276): treat the persisted body as authoritative.
    skipSignatureInsert: true,
  }
}

/** The mail as the backend takes it, for saving a draft and for sending.
 *  Both use this, so that a draft can't lack what the sent mail has. */
export function outgoingMail(mail: {
  from: string
  to: string[]
  cc: string[]
  bcc: string[]
  subject: string
  bodyText: string
  bodyHtml: string
  attachments: Attachment[]
  /** `undefined` for a mail that starts a thread. */
  threading: Threading | undefined
  protection: Protection
}): OutgoingEmail {
  return {
    from: mail.from,
    to: mail.to,
    cc: mail.cc,
    bcc: mail.bcc,
    reply_to: null,
    subject: mail.subject,
    body_text: mail.bodyText,
    body_html: mail.bodyHtml || null,
    attachments: mail.attachments,
    in_reply_to: mail.threading?.in_reply_to ?? null,
    references: mail.threading?.references ?? [],
    ...mail.protection,
  }
}
