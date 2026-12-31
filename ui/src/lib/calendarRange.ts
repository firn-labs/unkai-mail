/**
 * Days, and which part of the calendar is in memory.  `CalendarView` keeps
 * more than the shown week, so that going back and forth needs no reload.
 */

export interface DateRange {
  start: Date
  end: Date
}

/** Closer than this to the edge, the range grows. */
const MARGIN_DAYS = 30
/** By how much it grows at once. */
const CHUNK_DAYS = 120

export function addDays(date: Date, days: number): Date {
  const out = new Date(date)
  out.setDate(out.getDate() + days)
  return out
}

/** From midnight to midnight, also when the clock changes in between. */
export function dayRange(date: Date): DateRange {
  return {
    start: new Date(date.getFullYear(), date.getMonth(), date.getDate()),
    end: new Date(date.getFullYear(), date.getMonth(), date.getDate() + 1),
  }
}

/** The range to load for the week from `week` on, or null if `loaded` has
 *  enough around it.  The week can be far away: the small month view jumps
 *  over years. */
export function rangeAround(week: Date, loaded: DateRange): DateRange | null {
  const weekEnd = addDays(week, 7)
  const needsPast = addDays(week, -MARGIN_DAYS) < loaded.start
  const needsFuture = addDays(weekEnd, MARGIN_DAYS) > loaded.end
  if (!needsPast && !needsFuture) return null
  return {
    start: needsPast ? addDays(week, -CHUNK_DAYS) : loaded.start,
    end: needsFuture ? addDays(weekEnd, CHUNK_DAYS) : loaded.end,
  }
}
