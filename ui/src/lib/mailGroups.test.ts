import { expect, test, vi } from 'vitest'

vi.mock('../paraglide/runtime', () => ({ getLocale: () => 'en-GB' }))
vi.mock('../paraglide/messages', () => ({
  m: {
    maillist_today: () => 'Today',
    maillist_yesterday: () => 'Yesterday',
    maillist_last_week: () => 'Last week',
  },
}))
import { dayHeading, rowTime } from './mailGroups'

// A Wednesday
const now = new Date(2027, 0, 13, 10, 41)
const at = (month: number, day: number, year = 2027) => new Date(year, month, day, 23, 50)

test('headings get coarser with time', () => {
  expect(dayHeading(at(0, 13), now)).toBe('Today')
  expect(dayHeading(at(0, 14), now)).toBe('Today')
  expect(dayHeading(at(0, 12), now)).toBe('Yesterday')
  expect(dayHeading(at(0, 11), now)).toBe('Monday')
  expect(dayHeading(at(0, 7), now)).toBe('Thursday')
  expect(dayHeading(at(0, 6), now)).toBe('Last week')
  expect(dayHeading(at(11, 20, 2026), now)).toBe('December 2026')
})

test('so do the times', () => {
  expect(rowTime(new Date(2027, 0, 13, 9, 5), now)).toBe('09:05')
  expect(rowTime(at(0, 11), now)).toBe('Mon')
  expect(rowTime(at(0, 2), now)).toBe('2 Jan')
  expect(rowTime(at(11, 20, 2026), now)).toBe('20 Dec 2026')
})
