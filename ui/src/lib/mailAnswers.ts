/**
 * What Compose starts with when the user replies to a mail, forwards it, or
 * plans a meeting for it.  The shell uses this for its own Compose and for
 * the one in a separate window (#304).
 */

import { m } from '../paraglide/messages'
import * as api from './api'
import type { Attachment, ComposeInitial } from './Compose.svelte'
import type { SavedEvent } from './EventEditor.svelte'
import { bareAddress, joinAddressList } from './fromHeader'
import { forwardedMailHtml, quotedHistoryHtml } from './inviteHtml'
import { keepEncrypted, threadingForReply, wasEncrypted } from './mailDraft'
import { quotableBody } from './mailHtml'

export type OpenMail = {
  from: string
  to: string[]
  cc: string[]
  subject: string
  body_text: string | null
  body_html?: string | null
  date: string
  /** RFC 5322 threading anchors (#277).  Optional because
   *  older cached payloads predate the parser; absent values
   *  just mean the reply we send won't carry an In-Reply-To
   *  pointing here. */
  message_id?: string | null
  in_reply_to?: string | null
  references_ids?: string[]
  /** Kebab-case protection tag from the receive path (#57).  Used
   *  by the Reply / Forward path (#341) to detect that the source
   *  message is encrypted: if so, the quoted-history builder needs
   *  to decrypt the body first (or the new draft would carry an
   *  empty "On <date> X wrote:" block), and Reply pre-enables the
   *  Encryption tab toggle so the thread stays encrypted. */
  protection?: string | null
  /** `'pgp'` or `'smime'`, only known right after decrypting. */
  encrypted_with?: string | null
  /** Whether MailView shows the remote images of this mail, so that
   *  the quote in Compose does the same. */
  remote_images_shown?: boolean
}

/** Reply / reply-all / "respond with meeting" need to know
 *  (account_id, folder, uid) so the answered-tracking flow
 *  (#255) can flip `\Answered` on the original message after
 *  a successful send.  MailView passes them through via
 *  `{...email, uid}`; the standalone-window emit threads the
 *  same shape across windows. */
export type ReplyableMail = OpenMail & {
  account_id: string
  folder: string
  uid: number
}

/** Forward (#329) needs everything reply-shaping needs plus the
 *  original attachment list, so the user can opt to re-attach the
 *  source message's files to the outgoing forward.  `part_id` is
 *  the stable index into the original MIME tree the backend uses
 *  to re-fetch a single attachment's bytes via
 *  `download_email_attachment` (see `onEditDraft` for the same
 *  shape, used by the draft-rehydrate flow). */
export type ForwardableMail = ReplyableMail & {
  attachments: {
    filename: string
    content_type: string
    part_id: number
  }[]
}

/** The old mail below the answer.  It is one block that the editor leaves
 *  alone, as it would take the styles and tables apart otherwise.
 *  `quotableBody` makes it safe. */
function quoteBody(
  from: string,
  date: string,
  bodyText: string | null,
  bodyHtmlSource?: string | null,
): string {
  const bodyHtml = quotableBody(bodyText, bodyHtmlSource)
  const when = new Date(date).toLocaleString()
  return quotedHistoryHtml({
    fromHeader: from,
    whenText: when,
    bodyHtml,
  })
}

function replySubject(s: string): string {
  // i18n-ignore: the prefix that every mail program understands
  return /^re:/i.test(s) ? s : `Re: ${s}`
}

function forwardSubject(s: string): string {
  // i18n-ignore: the prefix that every mail program understands
  return /^fwd?:/i.test(s) ? s : `Fwd: ${s}`
}

export function buildReplyInitial(
  mail: ReplyableMail,
  kind: NonNullable<ComposeInitial['repliedTo']>['kind'] = 'reply',
): ComposeInitial {
  return {
    to: joinAddressList([mail.from]),
    subject: replySubject(mail.subject),
    bodyHtml: quoteBody(mail.from, mail.date, mail.body_text, mail.body_html),
    remoteImagesShown: mail.remote_images_shown,
    // #341 — Reply to an encrypted thread keeps the thread
    // encrypted by default.  The Compose layer reads this and
    // pre-flips the Encryption-tab toggle on; the user can still
    // click it back off if they want to send plaintext.  Forward
    // does *not* pre-enable encryption: the user is changing
    // recipients and the new target may not have a key.
    ...keepEncrypted(mail),
    threading: threadingForReply(mail),
    repliedTo: {
      accountId: mail.account_id,
      folder: mail.folder,
      uid: mail.uid,
      // #255 — also picks the icon in the mail list.
      kind,
    },
  }
}

/** Everyone else who got the mail.  `self` is the user's own address in
 *  lower case. */
function otherRecipients(mail: ReplyableMail, self: string): string {
  // Bare-address compare: To/Cc pieces may carry display names,
  // so a raw compare would fail to drop the user's own address
  // and reply-all would CC them on their own reply.
  return joinAddressList(
    [...mail.to, ...mail.cc].filter((a) => {
      const addr = bareAddress(a)
      return addr && addr.toLowerCase() !== self
    }),
  )
}

export function buildReplyAllInitial(mail: ReplyableMail, self: string): ComposeInitial {
  return { ...buildReplyInitial(mail, 'reply-all'), cc: otherRecipients(mail, self) }
}

/** The answer to a thread the user planned a meeting for (#195). */
export function buildMeetingReplyInitial(
  mail: ReplyableMail,
  saved: SavedEvent,
  self: string,
): ComposeInitial {
  // "Make it a Talk conversation" writes the link into LOCATION, like
  // NC's Calendar app does.  Anything else there is a real place.
  const loc = (saved.location ?? '').trim()
  const isUrl = /^https?:\/\//i.test(loc)
  return {
    ...buildReplyInitial(mail, 'meeting'),
    cc: otherRecipients(mail, self) || undefined,
    meetingInvite: {
      summary: saved.summary,
      start: saved.start,
      end: saved.end,
      location: isUrl ? null : loc || null,
      description: saved.description ?? null,
      talkUrl: isUrl ? loc : null,
    },
  }
}

export type DraftMail = ForwardableMail & {
  bcc?: string[]
  body_html: string | null
}

export function buildForwardInitial(mail: OpenMail): ComposeInitial {
  // Forwards preserve the original message verbatim inside an
  // UnkaiBlock atom (#319) so the editor doesn't reflow the
  // sender's table layout, strip their inline styles, or
  // duplicate <img> nodes while reconciling the HTML against
  // Tiptap's block schema.  The header bar marks the chunk as a
  // forward; the body below renders with the original CSS
  // intact.  `quotableBody` applies the same rules as
  // MailView, so scripts / iframes / style blocks from the
  // sender don't ride along into our editor (and from there
  // into the outgoing message).
  const bodyHtml = quotableBody(mail.body_text, mail.body_html)
  const block = forwardedMailHtml({
    fromHeader: mail.from,
    whenText: new Date(mail.date).toLocaleString(),
    subjectText: mail.subject,
    toHeader: mail.to.join(', '),
    bodyHtml,
  })
  return {
    subject: forwardSubject(mail.subject),
    bodyHtml: `<p></p><p></p>${block}`,
    remoteImagesShown: mail.remote_images_shown,
  }
}

/** #329 — download every attachment on `mail` in parallel and
 *  reshape into Compose's `Attachment` form.  Each gets a fresh
 *  `content_id` so the `/` editor shortcut can still anchor
 *  cid: links into the body after the bytes arrive — same
 *  shape `onEditDraft` builds for the draft-edit flow.
 *
 *  #341 — for a forward of an encrypted source, route through
 *  `download_decrypted_attachment` so the bytes come from the
 *  *inner* MIME tree (the real Excel / PDF / image).  The
 *  plain `download_email_attachment` would walk the outer
 *  `multipart/encrypted` envelope with the inner part_id and
 *  return the `application/pgp-encrypted` "Version: 1" header
 *  for part_id 0 — that's the bug behind the user reports of
 *  "forwarded a 4 MB attachment, recipient got 9 bytes."  The
 *  dispatch is keyed on `mail.protection` rather than just
 *  "did the caller supply a passphrase?" so a missing-passphrase
 *  case throws a typed error here (caught by `onForward`)
 *  instead of silently regressing to the buggy path. */
export function downloadForwardAttachments(
  mail: ForwardableMail,
  passphrase: string | null,
): Promise<Attachment[]> {
  const useDecrypted = wasEncrypted(mail)
  // `passphrase == null` (not `!passphrase`) so an empty string
  // is allowed through — #341's auto-unlock path returns ''
  // instead of the typed value when the backend used the OS
  // keychain entry to decrypt, and `download_decrypted_attachment`
  // resolves the same keychain entry via `resolve_pgp_passphrase`.
  if (useDecrypted && passphrase == null) {
    return Promise.reject(
      new Error(
        m.mail_forward_needs_passphrase(),
      ),
    )
  }
  return Promise.all(
    mail.attachments.map(async (att) => ({
      filename: att.filename,
      content_type: att.content_type,
      data: await (useDecrypted
        ? api.crypto.downloadDecryptedAttachment({
            accountId: mail.account_id,
            folder: mail.folder,
            uid: mail.uid,
            partId: att.part_id,
            // Non-null: the `useDecrypted && passphrase == null`
            // guard above already rejected that combination.
            pgpPassphrase: passphrase!,
          })
        : api.mail.downloadEmailAttachment({
            accountId: mail.account_id,
            folder: mail.folder,
            uid: mail.uid,
            partId: att.part_id,
          })),
      content_id: crypto.randomUUID().replaceAll('-', ''),
    })),
  )
}
