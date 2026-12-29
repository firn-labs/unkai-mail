import { beforeEach, describe, expect, it, vi } from 'vitest'

const api = vi.hoisted(() => ({
  crypto: { downloadDecryptedAttachment: vi.fn(async () => new Uint8Array([1])) },
  mail: { downloadEmailAttachment: vi.fn(async () => new Uint8Array([2])) },
}))
vi.mock('./api', () => api)
import {
  buildForwardInitial,
  buildMeetingReplyInitial,
  buildReplyAllInitial,
  buildReplyInitial,
  downloadForwardAttachments,
  type ForwardableMail,
} from './mailAnswers'
import { attendeesByRole, meetingAttendees, meetingHistory, nextHalfHour } from './meetingDraft'

const mail: ForwardableMail = {
  account_id: 'acc',
  folder: 'INBOX',
  uid: 7,
  from: 'Ada <ada@example.com>',
  to: ['Me <Me@example.com>', 'bob@example.com'],
  cc: ['cy@example.com'],
  subject: 'Plan',
  body_text: 'hello',
  date: '2026-01-01T10:00:00Z',
  message_id: 'a@x',
  attachments: [{ filename: 'a.pdf', content_type: 'application/pdf', part_id: 3 }],
}
const locked = { ...mail, protection: 'encrypted' }
const self = 'me@example.com'

beforeEach(() => vi.clearAllMocks())

describe('answers', () => {
  it('reply to the sender in the thread', () => {
    const reply = buildReplyInitial(mail)
    expect(reply.to).toContain('ada@example.com')
    expect(reply.cc).toBeUndefined()
    expect(reply.subject).toBe('Re: Plan')
    expect(reply.bodyHtml).toContain('hello')
    expect(reply.threading?.in_reply_to).toBe('a@x')
    expect(reply.repliedTo).toEqual({ accountId: 'acc', folder: 'INBOX', uid: 7, kind: 'reply' })
    expect(buildReplyInitial({ ...mail, subject: 'RE: Plan' }).subject).toBe('RE: Plan')
  })

  it('leave out the user when replying to all', () => {
    const { cc } = buildReplyAllInitial(mail, self)
    expect(cc).toContain('bob@example.com')
    expect(cc).toContain('cy@example.com')
    expect(cc?.toLowerCase()).not.toContain(self)
  })

  it('stay encrypted, but a forward does not', () => {
    expect(buildReplyInitial(locked).encryptByDefault).toBe(true)
    expect(buildForwardInitial(locked).encryptByDefault).toBeUndefined()
  })

  it('tell a meeting link from a place', () => {
    const saved = { summary: 's', start: 'a', end: 'b' }
    const invite = (location: string) =>
      buildMeetingReplyInitial(mail, { ...saved, location } as never, self).meetingInvite
    expect(invite('https://nc/call/x')).toMatchObject({ talkUrl: 'https://nc/call/x', location: null })
    expect(invite('Room 1')).toMatchObject({ talkUrl: null, location: 'Room 1' })
  })
})

describe('attachments of a forward', () => {
  it('come from the mail', async () => {
    const [file] = await downloadForwardAttachments(mail, null)
    expect(file).toMatchObject({ filename: 'a.pdf', data: new Uint8Array([2]) })
  })

  it('come from the decrypted part of an encrypted mail', async () => {
    // Empty if the backend has the passphrase.
    const [file] = await downloadForwardAttachments(locked, '')
    expect(file.data).toEqual(new Uint8Array([1]))
    expect(api.mail.downloadEmailAttachment).not.toHaveBeenCalled()
    await expect(downloadForwardAttachments(locked, null)).rejects.toThrow()
  })
})

describe('a meeting for a mail', () => {
  it('invites everyone once and not the user', () => {
    expect(meetingAttendees({ ...mail, cc: ['BOB@example.com', 'cy@example.com'] }, self)).toEqual({
      required: ['Ada <ada@example.com>', 'bob@example.com'],
      optional: ['cy@example.com'],
    })
  })

  it('quotes the mail unless it was encrypted', () => {
    expect(meetingHistory(mail)).toContain('hello')
    expect(meetingHistory(locked)).toBeUndefined()
  })

  it('starts at the next half hour', () => {
    expect(nextHalfHour(new Date(2026, 0, 1, 11, 7))).toEqual(new Date(2026, 0, 1, 11, 30))
    expect(nextHalfHour(new Date(2026, 0, 1, 11, 30))).toEqual(new Date(2026, 0, 1, 12, 0))
  })

  it('takes the roles from a file', () => {
    const attendees = [
      { email: 'mailto:ada@example.com', common_name: 'Ada', role: 'CHAIR' },
      { email: 'bob@example.com', role: 'opt-participant' },
      { email: 'cy@example.com' },
      { email: self },
    ]
    expect(attendeesByRole(attendees, 'Me@example.com')).toEqual({
      required: ['cy@example.com'],
      optional: ['bob@example.com'],
      chair: ['"Ada" <ada@example.com>'],
    })
  })
})
