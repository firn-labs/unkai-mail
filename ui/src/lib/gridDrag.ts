/**
 * Where an event ends up that is dragged or dropped in `CalendarGrid`.
 * Steps of a quarter of an hour, and always inside the day, as the clock
 * shows it there.
 */

import type { Span } from './freeSlots'

const STEP_MINUTES = 15
const DAY_MINUTES = 24 * 60
const MINUTE = 60_000

/** An event of `length` milliseconds, as close to `minute` of `day` as the
 *  day allows.  One that is longer than a day begins at midnight. */
export function spanAt(day: Date, minute: number, length: number): Span {
  const last = Math.max(0, DAY_MINUTES - Math.ceil(length / MINUTE / STEP_MINUTES) * STEP_MINUTES)
  const begin = Math.max(0, Math.min(last, Math.round(minute / STEP_MINUTES) * STEP_MINUTES))
  const start = new Date(day.getFullYear(), day.getMonth(), day.getDate(), 0, begin)
  return { start, end: new Date(start.getTime() + length) }
}

/** `span` moved by days and minutes, for the arrow keys. */
export function shifted(span: Span, days: number, minutes: number): Span {
  const { start } = span
  const day = new Date(start.getFullYear(), start.getMonth(), start.getDate() + days)
  return spanAt(day, start.getHours() * 60 + start.getMinutes() + minutes, lengthOf(span))
}

/** The time the user chose for an event that already has a length: a sweep
 *  brings its own, a click keeps the old one. */
export function chosenSpan(from: Date, to: Date, swept: boolean, current: Span): Span {
  return swept ? { start: from, end: to } : spanAt(from, from.getHours() * 60 + from.getMinutes(), lengthOf(current))
}

export function lengthOf({ start, end }: Span): number {
  return end.getTime() - start.getTime()
}
