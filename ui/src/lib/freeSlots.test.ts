import { describe, expect, it } from 'vitest'
import { freeSlots } from './freeSlots'

const at = (hour: number, minute = 0) => new Date(2027, 0, 14, hour, minute)
const span = (a: Date, b: Date) => ({ start: a, end: b })
const day = span(at(8), at(18))
const minutes = (n: number) => n * 60_000

describe('freeSlots', () => {
  it('offers times between the busy ones', () => {
    const busy = [span(at(8), at(12, 30)), span(at(14), at(17))]
    expect(freeSlots(busy, day, minutes(45))).toEqual([
      span(at(12, 30), at(13, 15)),
      span(at(13, 15), at(14)),
      span(at(17), at(17, 45)),
    ])
  })

  it('copes with overlapping and unsorted busy times', () => {
    const busy = [span(at(10), at(17, 45)), span(at(7), at(11)), span(at(9), at(9, 30))]
    expect(freeSlots(busy, day, minutes(30))).toEqual([])
    expect(freeSlots(busy, day, minutes(15))).toEqual([span(at(17, 45), at(18))])
  })

  it('starts on a quarter of an hour', () => {
    expect(freeSlots([span(at(8), at(9, 7))], day, minutes(60), 1)).toEqual([span(at(9, 15), at(10, 15))])
  })

  it('never ends for an event without a length', () => {
    expect(freeSlots([], day, 0)).toEqual([])
  })
})
