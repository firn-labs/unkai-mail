import { expect, test } from 'vitest'
import { answeredWith, calendarIdOf, cardOf, clock, type ShownEvent } from './calendarEvents'

const event = (more: Partial<ShownEvent> = {}): ShownEvent => ({
  id: 'nc::work::uid',
  summary: 'Review',
  start: new Date(2027, 0, 13, 9).toISOString(),
  end: new Date(2027, 0, 13, 10).toISOString(),
  ...more,
})

test('an event and its occurrences belong to the same calendar', () => {
  expect(calendarIdOf('nc::/cal/work/::uid')).toBe('nc::/cal/work/')
  expect(calendarIdOf('nc::/cal/work/::uid::occ::1799830800')).toBe('nc::/cal/work/')
})

test('only the own answer counts', () => {
  const own = new Set(['you@example.com'])
  const attendees = [
    { email: 'You@Example.com', status: 'tentative' },
    { email: 'jane@example.com', status: 'DECLINED' },
  ]
  expect(answeredWith(event({ attendees }), own, 'TENTATIVE')).toBe(true)
  expect(answeredWith(event({ attendees }), own, 'DECLINED')).toBe(false)
  expect(answeredWith(event({ attendees: [{ email: 'you@example.com' }] }), own, 'TENTATIVE')).toBe(false)
  expect(answeredWith(event(), own, 'TENTATIVE')).toBe(false)
})

test('the card shows a link as a button and not as the place', () => {
  const card = cardOf(event({ location: 'https://meet.example.com/a' }))
  expect(card.place).toBeNull()
  expect(card.url).toBe('https://meet.example.com/a')
  expect(cardOf(event({ location: 'Room 4' }))).toMatchObject({ place: 'Room 4', url: null })
})

test('the card has a title and a time in every case', () => {
  const start = new Date(2027, 0, 13, 9)
  const timed = cardOf(event({ summary: '' }))
  expect(timed.title).not.toBe('')
  expect(timed.time).toContain(clock(start))
  // As the backend stores a whole day
  const day = cardOf(event({ start: '2027-01-13T00:00:00Z', end: '2027-01-13T23:59:59Z' }))
  expect(day.time).not.toMatch(/\d/)
})
