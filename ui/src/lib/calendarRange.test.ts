import { expect, test } from 'vitest'
import { addDays, rangeAround } from './calendarRange'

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
