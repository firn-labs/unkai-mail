import { afterEach, describe, expect, test } from 'vitest'
import { overwriteGetLocale } from '../paraglide/runtime'
import { formatAttendees, formatLeadTime } from './reminderText'

afterEach(() => overwriteGetLocale(() => 'en'))

describe('reminder texts', () => {
  test('say how soon the event starts', () => {
    overwriteGetLocale(() => 'en')
    expect([0, 5, 60, 120, 90].map(formatLeadTime)).toEqual(['now', 'in 5 min', 'in 1 hour', 'in 2 hours', 'in 1h 30m'])
    overwriteGetLocale(() => 'de')
    expect([0, 60, 120].map(formatLeadTime)).toEqual(['jetzt', 'in 1 Stunde', 'in 2 Stunden'])
  })

  test('name three attendees and count the rest', () => {
    overwriteGetLocale(() => 'en')
    expect(formatAttendees([])).toBe('')
    expect(formatAttendees(['a', 'b', 'c'])).toBe('a, b, c')
    expect(formatAttendees(['a', 'b', 'c', 'd', 'e'])).toBe('a, b, c +2 more')
    overwriteGetLocale(() => 'de')
    expect(formatAttendees(['a', 'b', 'c', 'd'])).toBe('a, b, c und 1 weitere Person')
  })
})
