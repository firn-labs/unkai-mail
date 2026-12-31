import { afterEach, beforeEach, describe, expect, it, test, vi } from 'vitest'
import { addDays, dayRange, rangeAround } from './calendarRange'

const week = new Date(2027, 0, 11)
const loaded = { start: addDays(week, -120), end: addDays(week, 127) }

test('nothing to load while there is enough around the week', () => {
  expect(rangeAround(week, loaded)).toBeNull()
  expect(rangeAround(addDays(week, 70), loaded)).toBeNull()
})

test('near the edge the range grows on that side only', () => {
  const later = rangeAround(addDays(week, 98), loaded)!
  expect(later.start).toEqual(loaded.start)
  expect(later.end > loaded.end).toBe(true)
  const earlier = rangeAround(addDays(week, -98), loaded)!
  expect(earlier.end).toEqual(loaded.end)
  expect(earlier.start < loaded.start).toBe(true)
})

test('a jump over years loads the week it goes to', () => {
  for (const days of [-1400, -365, 365, 1400]) {
    const target = addDays(week, days)
    const range = rangeAround(target, loaded)!
    expect(range.start < target).toBe(true)
    expect(range.end > addDays(target, 7)).toBe(true)
  }
})

describe('dayRange', () => {
  beforeEach(() => {
    vi.stubEnv('TZ', 'Europe/Berlin')
  })
  afterEach(() => {
    vi.unstubAllEnvs()
  })
  const hours = (date: Date) => {
    const { start, end } = dayRange(date)
    return (end.getTime() - start.getTime()) / 3_600_000
  }

  it('goes from midnight to midnight, also when the clock changes', () => {
    expect(hours(new Date(2027, 2, 27, 12))).toBe(24)
    expect(hours(new Date(2027, 2, 28, 12))).toBe(23)
    expect(hours(new Date(2027, 9, 31, 12))).toBe(25)
  })

  it('counts midnight for the day that begins', () => {
    const midnight = new Date(2027, 0, 1)
    expect(dayRange(midnight).start).toEqual(midnight)
    expect(dayRange(new Date(midnight.getTime() - 1)).end).toEqual(midnight)
  })

  it('misses no day going back and forth over a clock change', () => {
    for (const [month, day] of [[2, 26], [9, 29]]) {
      const from = new Date(2027, month, day)
      let shown = from
      for (let i = 1; i <= 4; i++) {
        shown = dayRange(addDays(shown, 1)).start
        expect([shown.getDate(), shown.getHours()]).toEqual([new Date(2027, month, day + i).getDate(), 0])
      }
      for (let i = 0; i < 4; i++) shown = dayRange(addDays(shown, -1)).start
      expect(shown).toEqual(from)
    }
  })
})
