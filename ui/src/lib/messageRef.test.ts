import { describe, expect, it } from 'vitest'
import { groupByFolder, isSameMessage, mailLink, messageKey, parseMailLink, refOf } from './messageRef'

const mail = { accountId: 'a', folder: 'INBOX', uid: 5 }

describe('isSameMessage', () => {
  it('needs account, folder and UID', () => {
    expect(isSameMessage(mail, { ...mail })).toBe(true)
    expect(isSameMessage(mail, { ...mail, accountId: 'b' })).toBe(false)
    expect(isSameMessage(mail, { ...mail, folder: 'Sent' })).toBe(false)
    expect(isSameMessage(mail, { ...mail, uid: 6 })).toBe(false)
  })
  it('is false without a mail', () => {
    expect(isSameMessage(null, null)).toBe(false)
    expect(isSameMessage(mail, null)).toBe(false)
  })
})

it('gives mails of two accounts different keys', () => {
  const row = { account_id: 'b', folder: 'INBOX', uid: 5 }
  expect(messageKey(refOf(row))).not.toBe(messageKey(mail))
})

it('groups by account and folder', () => {
  expect(
    groupByFolder([mail, { ...mail, uid: 6 }, { ...mail, accountId: 'b' }, { ...mail, folder: 'X' }]),
  ).toEqual([
    { accountId: 'a', folder: 'INBOX', uids: [5, 6] },
    { accountId: 'b', folder: 'INBOX', uids: [5] },
    { accountId: 'a', folder: 'X', uids: [5] },
  ])
})

describe('mail links', () => {
  it('come back as they were', () => {
    const odd = { accountId: 'a-1', folder: 'Arbeit/Kunden (100%)', uid: 12 }
    expect(parseMailLink(mailLink(odd))).toEqual(odd)
  })
  it('may have an unescaped folder', () => {
    expect(parseMailLink('mail://a/INBOX/Work/7')?.folder).toBe('INBOX/Work')
    expect(parseMailLink('mail://a/100% done/7')?.folder).toBe('100% done')
  })
  it('are refused when broken', () => {
    for (const link of ['', null, 'https://a/b/1', 'mail://a/1', 'mail://a/b/0', 'mail://a/b/x', 'mail://a//1']) {
      expect(parseMailLink(link)).toBeNull()
    }
  })
})
