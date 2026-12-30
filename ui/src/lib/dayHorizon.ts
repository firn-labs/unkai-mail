/**
 * The arithmetic behind `DayHorizon.svelte`: where something sits on the
 * line of the day and what is next.
 */

/** A window of the day in minutes since midnight. */
export interface DaySpan {
  start: number
  end: number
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
