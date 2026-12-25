import { expect, test } from 'vitest'
import { layoutWeek } from './weekLayout'

// A Monday.  Local times, like the grid.
const at = (day: number, hour = 0, minute = 0) => new Date(2026, 5, 1 + day, hour, minute)
const days = [0, 1, 2, 3, 4, 5, 6].map((d) => at(d))
const event = (id: string, start: Date, end: Date) => ({
  id,
  start: start.toISOString(),
  end: end.toISOString(),
})
const place = (...events: ReturnType<typeof event>[]) =>
  layoutWeek(days, events, 1).map((day) =>
    day.timed.map((p) => [p.event.id, p.topPx, p.heightPx, p.lane, p.laneCount]),
  )

test('an event across midnight is on both days', () => {
  const week = place(event('night', at(0, 22), at(1, 6)))
  expect(week.slice(0, 3)).toEqual([[['night', 1320, 120, 0, 1]], [['night', 0, 360, 0, 1]], []])
})

test('an event that ends at midnight stays on its day', () => {
  const week = place(event('late', at(0, 23), at(1)))
  expect(week.slice(0, 2)).toEqual([[['late', 1380, 60, 0, 1]], []])
})

test('an event may begin before the week and last for days', () => {
  const week = place(event('trip', at(-1, 12), at(2, 3)))
  expect(week.map((d) => d.length)).toEqual([1, 1, 1, 0, 0, 0, 0])
  expect(week[1]).toEqual([['trip', 0, 1440, 0, 1]])
})

test('an event of no length can be clicked', () => {
  expect(place(event('ping', at(0, 9), at(0, 9)))[0]).toEqual([['ping', 540, 20, 0, 1]])
  expect(place(event('midnight', at(1), at(1))).slice(0, 2)).toEqual([
    [],
    [['midnight', 0, 20, 0, 1]],
  ])
})

test('only events that overlap share the width', () => {
  const week = place(
    event('a', at(0, 8), at(0, 10)),
    event('b', at(0, 9), at(0, 11)),
    event('c', at(0, 10), at(0, 12)),
    event('d', at(0, 15), at(0, 16)),
  )
  expect(week[0].map(([id, , , lane, count]) => [id, lane, count])).toEqual([
    ['a', 0, 2],
    ['b', 1, 2],
    ['c', 0, 2],
    ['d', 0, 1],
  ])
})

test('an all-day event keeps its days in every time zone', () => {
  const event = { start: '2026-06-02T00:00:00Z', end: '2026-06-04T00:00:00Z' }
  const week = layoutWeek(days, [event], 1)
  expect(week.map((d) => d.allDay.length)).toEqual([0, 1, 1, 0, 0, 0, 0])
  expect(week.every((d) => d.timed.length === 0)).toBe(true)
})
