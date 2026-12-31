/**
 * Where the events of a week go in the calendar grid.  A timed event
 * that crosses midnight gets a block on each of its days.
 */

export interface PlacedEvent<E> {
  event: E
  topPx: number
  heightPx: number
  lane: number
  laneCount: number
}

export interface DayBucket<E> {
  date: Date
  dayKey: string
  timed: PlacedEvent<E>[]
  allDay: E[]
}

/** So that an event of no length can still be clicked. */
const MIN_HEIGHT_PX = 20
const MINUTES_PER_DAY = 24 * 60

export function layoutWeek<E extends { start: string; end: string }>(
  days: Date[],
  events: E[],
  pxPerMinute: number,
): DayBucket<E>[] {
  const buckets: DayBucket<E>[] = days.map((date) => ({
    date,
    dayKey: dayKey(date),
    timed: [],
    allDay: [],
  }))
  for (const event of events) {
    const start = new Date(event.start)
    const end = new Date(event.end)
    if (isAllDay(start, end)) {
      // These live on UTC days. The end is exclusive (RFC 5545), so a
      // midnight doesn't count for the day it begins.
      const first = utcDayKey(start)
      const last = utcDayKey(new Date(end.getTime() - 1))
      for (const bucket of buckets) {
        if (bucket.dayKey >= first && bucket.dayKey <= last) bucket.allDay.push(event)
      }
      continue
    }
    for (const bucket of buckets) {
      const { date } = bucket
      const dayStart = new Date(date.getFullYear(), date.getMonth(), date.getDate())
      const dayEnd = new Date(date.getFullYear(), date.getMonth(), date.getDate() + 1)
      const startsHere = start >= dayStart && start < dayEnd
      if (!startsHere && !(start < dayStart && end > dayStart)) continue
      const from = startsHere ? minutesOfDay(start) : 0
      const to = end >= dayEnd ? MINUTES_PER_DAY : Math.max(from, minutesOfDay(end))
      bucket.timed.push({
        event,
        topPx: from * pxPerMinute,
        heightPx: Math.max(MIN_HEIGHT_PX, (to - from) * pxPerMinute),
        lane: 0,
        laneCount: 1,
      })
    }
  }
  for (const bucket of buckets) assignLanes(bucket.timed)
  return buckets
}

/** Put events that overlap next to each other.  They share the width only
 *  with those they are connected to, so an event without neighbours stays
 *  wide on a busy day. */
function assignLanes(timed: PlacedEvent<unknown>[]) {
  timed.sort((a, b) => a.topPx - b.topPx)
  let group: PlacedEvent<unknown>[] = []
  let laneEnds: number[] = []
  const close = () => {
    for (const placed of group) placed.laneCount = laneEnds.length
    group = []
    laneEnds = []
  }
  for (const placed of timed) {
    if (laneEnds.every((end) => end <= placed.topPx)) close()
    const free = laneEnds.findIndex((end) => end <= placed.topPx)
    placed.lane = free === -1 ? laneEnds.length : free
    laneEnds[placed.lane] = placed.topPx + placed.heightPx
    group.push(placed)
  }
  close()
}

/** As the clock shows it, so that a day with a change to summer time
 *  still fits the grid. */
function minutesOfDay(d: Date): number {
  return d.getHours() * 60 + d.getMinutes() + d.getSeconds() / 60
}

function dayKey(d: Date): string {
  const y = d.getFullYear()
  const m = String(d.getMonth() + 1).padStart(2, '0')
  const dd = String(d.getDate()).padStart(2, '0')
  return `${y}-${m}-${dd}`
}
export function isAllDay(s: Date, e: Date): boolean {
  // The backend (`unkai-caldav::ical`) stores `VALUE=DATE` events
  // as midnight UTC → 23:59:59 UTC of the last covered day. Detect
  // on the UTC fields, not local ones — otherwise a user east of UTC
  // sees the event start at e.g. 02:00 (CEST) and isAllDay returns
  // false, dropping the event into the timed grid as a 22-hour block.
  if (s.getUTCHours() !== 0 || s.getUTCMinutes() !== 0) return false
  const hours = (e.getTime() - s.getTime()) / 3600_000
  if (hours < 23) return false
  // All-day shapes we actually observe in unkai-caldav output:
  //   - DURATION:P1D×N  → span is exactly N×24h
  //   - DTSTART only    → span is 23h59m59s (start + 86399s fallback)
  //   - DTEND snapped   → span is N×24h - 1s (ical.rs 23:59:59 snap)
  // All three sit within a minute of a whole-day boundary, so check
  // that the remainder is close to 0 *or* close to 24.
  const remainder = hours % 24
  return remainder < 1 / 60 || remainder > 24 - 1 / 60
}

/** UTC `YYYY-MM-DD` for `d`. Use when matching all-day events (UTC
    midnight by convention) against a bucket's calendar day. */
function utcDayKey(d: Date): string {
  const y = d.getUTCFullYear()
  const m = String(d.getUTCMonth() + 1).padStart(2, '0')
  const dd = String(d.getUTCDate()).padStart(2, '0')
  return `${y}-${m}-${dd}`
}
