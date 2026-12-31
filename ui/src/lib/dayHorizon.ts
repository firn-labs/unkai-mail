/**
 * The arithmetic behind `DayHorizon.svelte`: where something sits on the
 * line of the day and what is next.
 */

/** A window of the day in minutes since midnight. */
export interface DaySpan {
  start: number
  end: number
}

/** Where the user sees the day.  Off without a calendar to read, and at the
 *  bottom for a value this version doesn't know. */
export function dayPlace(
  settings: { day_horizon_enabled?: boolean; day_horizon_position?: string } | null,
  hasCalendars: boolean,
): 'off' | 'bottom' | 'right' {
  if (!hasCalendars || settings?.day_horizon_enabled === false) return 'off'
  return settings?.day_horizon_position === 'right' ? 'right' : 'bottom'
}

const WORKDAY: DaySpan = { start: 8 * 60, end: 20 * 60 }

export interface Timed {
  start: Date
  end: Date
}

/** Minutes since midnight of `day`; negative before it, over 1440 after it. */
export function minutesOf(date: Date, day: Date): number {
  const midnight = new Date(day.getFullYear(), day.getMonth(), day.getDate()).getTime()
  return (date.getTime() - midnight) / 60_000
}

/** The span the line shows: the working day, extended to whole hours around
 *  the events and the current time, never beyond the day. */
export function spanOf(events: Timed[], now: Date): DaySpan {
  let { start, end } = WORKDAY
  const current = minutesOf(now, now)
  const starts = [...events.map((e) => minutesOf(e.start, now)), current]
  const ends = [...events.map((e) => minutesOf(e.end, now)), current]
  start = Math.min(start, Math.floor(Math.max(0, Math.min(...starts)) / 60) * 60)
  end = Math.max(end, Math.ceil(Math.min(1440, Math.max(...ends)) / 60) * 60)
  return { start, end }
}

/** Position on the line in percent, clipped to the span. */
export function positionOf(minutes: number, span: DaySpan): number {
  const share = (minutes - span.start) / (span.end - span.start)
  return Math.min(1, Math.max(0, share)) * 100
}

/** The hours written below the line: every second one, without the edges. */
export function hoursOf(span: DaySpan): number[] {
  const hours: number[] = []
  for (let h = span.start / 60 + 1; h * 60 < span.end; h++) if (h % 2 === 0) hours.push(h)
  return hours
}

/** What comes next: the event that runs since at most ten minutes, otherwise
 *  the first one that hasn't started. */
export function nextOf<T extends Timed>(events: T[], now: Date): T | null {
  const joinable = now.getTime() - 10 * 60_000
  return (
    [...events]
      .sort((a, b) => a.start.getTime() - b.start.getTime())
      .find((e) => e.start.getTime() >= joinable && e.end > now) ?? null
  )
}

/** Shorter than this, a title is only an ellipsis. */
const SHORTEST_TITLE = 3

/** Where the events go, in percent of the line.  A title may run on until
 *  the next event starts, but never into the title of that one; `events` are
 *  sorted by their start. */
export function placeEvents<T extends Timed>(events: T[], span: DaySpan, now: Date) {
  const at = (date: Date) => positionOf(minutesOf(date, now), span)
  return events.map((e, i) => {
    const x = at(e.start)
    const bar = Math.max(at(e.end) - x, 0.4)
    const free = (events[i + 1] ? at(events[i + 1].start) : 100) - x - 0.5
    const title = free < SHORTEST_TITLE ? 0 : free
    const width = Math.max(bar, title)
    return {
      ...e,
      x,
      width,
      /** Bar and title in percent of `width`. */
      barShare: (bar / width) * 100,
      titleShare: (title / width) * 100,
      past: e.end <= now,
    }
  })
}
