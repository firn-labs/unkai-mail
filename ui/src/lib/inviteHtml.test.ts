import { expect, test } from 'vitest'
import { formInviteHtml, meetingInviteHtml, talkInviteHtml, translateInviteSubject } from './inviteHtml'

const meeting = {
  summary: 'Q3 <Planning> & {{rows}}',
  start: '2026-05-05T14:00:00Z',
  end: '2026-05-05T15:00:00Z',
}

test('the meeting card shows what is there', () => {
  const html = meetingInviteHtml({
    ...meeting,
    location: 'Room 5 & annex',
    description: 'Agenda:\n1. <Plans>',
    talkUrl: 'https://cloud.example.com/call/xyz',
  }, 'en')
  expect(html).toMatch(/^<div data-unkai-block="meeting-invite" style="max-width:560px;/)
  expect(html).toContain('Q3 &lt;Planning&gt; &amp; {{rows}}')
  expect(html).toContain('Room 5 &amp; annex')
  expect(html).toContain('Agenda:<br />1. &lt;Plans&gt;')
  expect(html).toContain('href="https://cloud.example.com/call/xyz"')
  expect(html).toContain('Join Talk meeting →')
  // Mail programs drop these.
  expect(html).not.toMatch(/<style|<img|class=/)
  // Nothing is left to fill in but the title's own braces.
  expect(html.match(/\{\{/g)).toHaveLength(1)
})

test('the meeting card leaves out what is missing', () => {
  const html = meetingInviteHtml({ ...meeting, location: '  ', talkUrl: null }, 'en')
  expect(html).not.toMatch(/📍|📝|💬|Join Talk/)
})

test('the other cards carry their link', () => {
  for (const html of [
    talkInviteHtml({ name: 'A "b"', url: 'https://x.example/?a=1&b=2' }, 'en'),
    formInviteHtml({ title: 'A "b"', url: 'https://x.example/?a=1&b=2' }, 'de'),
  ]) {
    expect(html).toContain('A &quot;b&quot;')
    expect(html.match(/href="https:\/\/x\.example\/\?a=1&amp;b=2"/g)).toHaveLength(2)
    expect(html).not.toContain('{{')
  }
})

test('a card is in one language, with its date', () => {
  // No `Z`: local time, so the test doesn't depend on the time zone.
  const invite = {
    summary: 'Q3',
    start: '2026-05-05T14:00:00',
    end: '2026-05-05T15:00:00',
    talkUrl: 'https://cloud.example.com/call/xyz',
  }
  const de = meetingInviteHtml(invite, 'de')
  expect(de).toContain('Dienstag, 5. Mai · 14:00 – 15:00')
  expect(de).toContain('An Talk-Besprechung teilnehmen →')
  expect(de).not.toMatch(/When|Join|Accept|Tuesday/)
  const en = meetingInviteHtml(invite, 'en')
  expect(en).toContain('Tuesday')
  expect(en).not.toMatch(/Wann|Einladung|Dienstag/)
})

test('the subject changes its language only if it is ours', () => {
  const card = { kind: 'talk-invite', invite: { name: 'Plans', url: 'https://x.example' } } as const
  expect(translateInviteSubject('Join Talk: Plans', card, 'de')).toBe('Einladung zu Talk: Plans')
  expect(translateInviteSubject('Einladung zu Talk: Plans', card, 'en')).toBe('Join Talk: Plans')
  expect(translateInviteSubject('My subject', card, 'de')).toBe('My subject')
})
