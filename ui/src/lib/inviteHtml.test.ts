import { expect, test } from 'vitest'
import { formInviteHtml, meetingInviteHtml, talkInviteHtml } from './inviteHtml'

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
  })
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
  const html = meetingInviteHtml({ ...meeting, location: '  ', talkUrl: null })
  expect(html).not.toMatch(/📍|📝|💬|Join Talk/)
})

test('the other cards carry their link', () => {
  for (const html of [
    talkInviteHtml({ name: 'A "b"', url: 'https://x.example/?a=1&b=2' }),
    formInviteHtml({ title: 'A "b"', url: 'https://x.example/?a=1&b=2' }),
  ]) {
    expect(html).toContain('A &quot;b&quot;')
    expect(html.match(/href="https:\/\/x\.example\/\?a=1&amp;b=2"/g)).toHaveLength(2)
    expect(html).not.toContain('{{')
  }
})
