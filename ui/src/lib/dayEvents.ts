/**
 * The events of one day, for the line of the day and the bar at the right.
 * Everything comes from the cache, so it costs no request.
 */

import * as api from './api'
import type { AppEventPayloads } from './api/events'
import { calendarIdOf, type ShownEvent } from './calendarEvents'
import type { DateRange } from './calendarRange'

export interface DayEvents {
  events: ShownEvent[]
  /** The colour of the calendar an event is in, if it has one. */
  colorOf: (event: ShownEvent) => string | null
  /** The user's own addresses in lower case. */
  own: ReadonlySet<string>
}

export const NO_EVENTS: DayEvents = { events: [], colorOf: () => null, own: new Set() }

/** The events in `range` of every calendar the user didn't hide. */
export async function readEvents(range: DateRange): Promise<DayEvents> {
  const [accounts, mailAccounts] = await Promise.all([
    api.nextcloud.getNextcloudAccounts(),
    api.accounts.getAccounts(),
  ])
  const calendars = (
    await Promise.all(accounts.map((a) => api.calendar.getCachedCalendars({ ncId: a.id })))
  )
    .flat()
    .filter((c) => !c.hidden && !c.muted)
  const colors = new Map<string, string | null>(calendars.map((c) => [c.id, c.color]))
  const events: ShownEvent[] = calendars.length
    ? await api.calendar.getCachedEvents({
        calendarIds: [...colors.keys()],
        rangeStart: range.start.toISOString(),
        rangeEnd: range.end.toISOString(),
      })
    : []
  return {
    events,
    colorOf: (event) => colors.get(calendarIdOf(event.id)) ?? null,
    own: new Set(mailAccounts.map((a) => a.email.toLowerCase())),
  }
}

const REFRESH_MS = 300_000

/** Calls `load` every five minutes and on each of `events`, until the
 *  returned function is called. */
export function keepFresh(load: () => void, events: readonly (keyof AppEventPayloads)[]): () => void {
  const timer = window.setInterval(load, REFRESH_MS)
  const unlisten = events.map((name) => api.subscribe(name, load))
  return () => {
    window.clearInterval(timer)
    for (const fn of unlisten) fn()
  }
}
