import { describe, expect, it } from 'vitest'
import { chosenSpan, shifted, spanAt } from './gridDrag'

const at = (day: number, hour: number, minute = 0) => new Date(2027, 0, day, hour, minute)
const HOUR = 3_600_000

describe('spanAt', () => {
  it('snaps to a quarter of an hour and keeps the length', () => {
    expect(spanAt(at(12, 9), 608, 1.5 * HOUR)).toEqual({ start: at(12, 10, 15), end: at(12, 11, 45) })
  })

  it('stays inside the day', () => {
    expect(spanAt(at(12, 9), -40, HOUR)).toEqual({ start: at(12, 0), end: at(12, 1) })
    expect(spanAt(at(12, 9), 1430, HOUR)).toEqual({ start: at(12, 23), end: at(13, 0) })
  })

  it('takes an event that is longer than the day', () => {
    expect(spanAt(at(12, 9), 600, 30 * HOUR)).toEqual({ start: at(12, 0), end: at(13, 6) })
  })
})

describe('shifted', () => {
  const span = { start: at(15, 16), end: at(15, 17) }
  it('moves by minutes and by days', () => {
    expect(shifted(span, 0, -15)).toEqual({ start: at(15, 15, 45), end: at(15, 16, 45) })
    expect(shifted(span, 1, 0)).toEqual({ start: at(16, 16), end: at(16, 17) })
  })
})

describe('chosenSpan', () => {
  const current = { start: at(12, 14), end: at(12, 14, 45) }
  it('takes the length of a sweep, and keeps the old one on a click', () => {
    expect(chosenSpan(at(13, 9), at(13, 11), true, current)).toEqual({ start: at(13, 9), end: at(13, 11) })
    expect(chosenSpan(at(13, 9), at(13, 10), false, current)).toEqual({ start: at(13, 9), end: at(13, 9, 45) })
  })
})
