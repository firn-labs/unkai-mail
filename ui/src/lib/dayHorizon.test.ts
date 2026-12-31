import { expect, test } from 'vitest'
import { dayPlace, hoursOf, nextOf, placeEvents, positionOf, spanOf } from './dayHorizon'

const at = (h: number, m = 0, day = 13) => new Date(2027, 0, day, h, m)
const event = (from: Date, to: Date) => ({ start: from, end: to })

test('the line shows the working day', () => {
  expect(spanOf([event(at(9), at(10))], at(10, 41))).toEqual({ start: 480, end: 1200 })
})

test('it grows for early and late events, but not beyond the day', () => {
  expect(spanOf([event(at(6, 30), at(7)), event(at(20), at(21, 15))], at(12))).toEqual({ start: 360, end: 1320 })
  // Since yesterday and until tomorrow
  expect(spanOf([event(at(22, 0, 12), at(3, 0, 14))], at(12))).toEqual({ start: 0, end: 1440 })
})

test('it always contains the current time', () => {
  expect(spanOf([], at(5, 20)).start).toBe(300)
  expect(spanOf([], at(22, 10)).end).toBe(1380)
})

test('positions stay on the line', () => {
  const span = { start: 480, end: 1200 }
  expect(positionOf(840, span)).toBe(50)
  expect(positionOf(60, span)).toBe(0)
  expect(positionOf(1430, span)).toBe(100)
})

test('hours are even and not at the edge', () => {
  expect(hoursOf({ start: 480, end: 1200 })).toEqual([10, 12, 14, 16, 18])
})

test('next is what starts next, or has just started', () => {
  const running = event(at(9), at(12))
  const justStarted = event(at(10, 35), at(11))
  const later = event(at(14), at(15))
  expect(nextOf([later, running], at(10, 41))).toBe(later)
  expect(nextOf([later, justStarted], at(10, 41))).toBe(justStarted)
  expect(nextOf([running], at(10, 41))).toBeNull()
})

test('a title ends where the next event starts, the bar does not', () => {
  const span = { start: 480, end: 1200 }
  const [first, second] = placeEvents([event(at(14), at(16)), event(at(15), at(15, 30))], span, at(10))
  expect(first.x + (first.width * first.titleShare) / 100).toBeLessThan(second.x)
  expect((first.width * first.barShare) / 100).toBeCloseTo((120 / 720) * 100)
  // The last one has the rest of the line.
  expect(second.titleShare).toBe(100)
})

test('of two events at the same time only one title is shown', () => {
  const placed = placeEvents(
    [event(at(14), at(15)), event(at(14), at(15))],
    { start: 480, end: 1200 },
    at(10),
  )
  expect(placed.map((e) => e.titleShare > 0)).toEqual([false, true])
})

test('the day is at the bottom unless the user moved or hid it', () => {
  expect(dayPlace(null, true)).toBe('bottom')
  expect(dayPlace({}, true)).toBe('bottom')
  expect(dayPlace({ day_horizon_position: 'right' }, true)).toBe('right')
  expect(dayPlace({ day_horizon_position: 'left' }, true)).toBe('bottom')
})

test('hiding the day counts for both places', () => {
  for (const day_horizon_position of ['bottom', 'right']) {
    expect(dayPlace({ day_horizon_enabled: false, day_horizon_position }, true)).toBe('off')
    expect(dayPlace({ day_horizon_enabled: true, day_horizon_position }, false)).toBe('off')
  }
})
