import { describe, expect, it } from 'vitest'
import type { ComposeInitial } from './Compose.svelte'
import {
  answeredMail,
  answerFromOutbox,
  type DraftToReopen,
  outgoingMail,
  reopenedDraft,
  threadingForReply,
  threadingOfDraft,
  withDecrypted,
} from './mailDraft'

const thread = { in_reply_to: 'b@x', references: ['a@x', 'b@x'] }

const draft: DraftToReopen & { message_id: string } = {
  account_id: 'acc',
  folder: 'Drafts',
  uid: 7,
  to: ['you@example.com'],
  cc: [],
  subject: 'Re: Plan',
  body_text: 'yes',
  body_html: '<p>yes</p>',
  message_id: 'draft@x',
  in_reply_to: 'b@x',
  references_ids: ['a@x', 'b@x'],
}

/** What Compose hands to the backend, on every save and on sending. */
function fromCompose(initial: ComposeInitial) {
  return outgoingMail({
    from: 'me@example.com',
    to: [initial.to ?? ''],
    cc: [],
    bcc: [],
    subject: initial.subject ?? '',
    bodyText: initial.bodyText ?? '',
    bodyHtml: initial.bodyHtml ?? '',
    attachments: initial.attachments ?? [],
    threading: initial.threading,
    protection: initial.protection ?? {},
  })
}

/** What the backend reads from a stored draft.  It leaves out what is
 *  empty. */
function stored(mail: ReturnType<typeof fromCompose>, uid: number) {
  return {
    ...draft,
    uid,
    message_id: `draft${uid}@x`,
    in_reply_to: mail.in_reply_to ?? undefined,
    references_ids: mail.references.length ? mail.references : undefined,
  }
}

describe('the thread of a reply', () => {
  it('goes on from the parent', () => {
    expect(threadingForReply({ message_id: 'b@x', references_ids: ['a@x'] })).toEqual(thread)
    expect(threadingForReply({ message_id: 'a@x' })).toEqual({
      in_reply_to: 'a@x',
      references: ['a@x'],
    })
    expect(threadingForReply({ references_ids: ['a@x'] })).toEqual({
      in_reply_to: null,
      references: [],
    })
  })

  it('survives reopening, saving again and sending', () => {
    let mail = fromCompose({ threading: threadingForReply({ message_id: 'b@x', references_ids: ['a@x'] }) })
    expect(mail).toMatchObject(thread)
    for (const uid of [8, 9]) {
      mail = fromCompose(reopenedDraft(stored(mail, uid), []))
      expect(mail).toMatchObject(thread)
    }
  })

  it('is kept as it is, even if incomplete', () => {
    expect(threadingOfDraft({ in_reply_to: 'b@x' })).toEqual({ in_reply_to: 'b@x', references: [] })
    expect(threadingOfDraft({ references_ids: ['a@x'] })).toEqual({
      in_reply_to: null,
      references: ['a@x'],
    })
  })

  it('knows only the account of the draft, not the answered mail', () => {
    const initial = reopenedDraft(draft, [])
    expect(initial.repliedTo).toBeUndefined()
    expect(answeredMail(initial)).toEqual({ accountId: 'acc' })
  })

  it('survives editing in the outbox', () => {
    const repliedTo = { accountId: 'acc', folder: 'INBOX', uid: 5, kind: 'reply' as const }
    for (const initial of [reopenedDraft(draft, []), { threading: thread, repliedTo }]) {
      const row = JSON.stringify(answeredMail(initial))
      const again = answerFromOutbox(fromCompose(initial), JSON.parse(row), 'sender')
      expect(again.threading).toMatchObject(thread)
      expect(answeredMail(again)).toEqual(answeredMail(initial))
    }
    // From an older version, and without an answered mail.
    const old = { folder: 'INBOX', uid: 5, kind: 'reply' as const }
    expect(answerFromOutbox({}, old, 'sender').repliedTo).toEqual({ ...old, accountId: 'sender' })
    expect(answeredMail(answerFromOutbox({}, null, 'sender'))).toBeNull()
  })
})

it('a new mail stays without a thread', () => {
  const none = { in_reply_to: null, references: [] }
  const mail = fromCompose({})
  expect(mail).toMatchObject(none)
  expect(fromCompose(reopenedDraft(stored(mail, 8), []))).toMatchObject(none)
})

describe('an encrypted draft', () => {
  const locked = { ...draft, protection: 'encrypted', attachments: [], body_text: null, body_html: null }
  const opened = {
    body_text: 'secret',
    body_html: null,
    attachments: [],
    encrypted_with: 'smime',
  }

  it('keeps the thread its envelope shows', () => {
    const mail = fromCompose(reopenedDraft(withDecrypted(locked, opened), []))
    expect(mail).toMatchObject({ ...thread, body_text: 'secret', encryption_mode: 'smime' })
  })

  it('takes the thread that is only inside', () => {
    const bare = { ...locked, in_reply_to: undefined, references_ids: undefined }
    const inside = { ...opened, in_reply_to: 'b@x', references_ids: ['a@x', 'b@x'] }
    expect(fromCompose(reopenedDraft(withDecrypted(bare, inside), []))).toMatchObject(thread)
  })
})
