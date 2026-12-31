/**
 * What the calendar, the line of the day and the bar with the day all have
 * to know about an event.
 */

import { getLocale } from '../paraglide/runtime'
import { m } from '../paraglide/messages'
import { meetingUrl } from './meetingUrl'
import { isAllDay } from './weekLayout'

/** The part of the backend's `CalendarEvent` that is shown. */
export interface ShownEvent {
  id: string
  summary: string
  description?: string | null
  /** RFC 3339 */
  start: string
  end: string
  location?: string | null
  url?: string | null
  attendees?: { email: string; status?: string | null }[]
}

/** Event IDs are `{account}::{calendar}::{uid}`, for an occurrence of a
 *  series with `::occ::{epoch}` behind.  The first two are the calendar's. */
export function calendarIdOf(eventId: string): string {
  return eventId.split('::').slice(0, 2).join('::')
}

/** Whether the user answered the invitation with `status`.  It is read from
 *  their row in the attendees and not from `TRANSP`, which the next sync
 *  overwrites.  `own` are the user's addresses in lower case. */
export function answeredWith(event: ShownEvent, own: ReadonlySet<string>, status: 'DECLINED' | 'TENTATIVE'): boolean {
  return (event.attendees ?? []).some((a) => own.has(a.email.toLowerCase()) && a.status?.toUpperCase() === status)
}

export function clock(date: Date): string {
  return date.toLocaleTimeString(getLocale(), { hour: '2-digit', minute: '2-digit' })
}

/** What `EventCard` shows. */
export interface EventCardData {
  title: string
  /** When it is, as a text. */
  time: string
  place: string | null
  /** Link of the meeting. */
  url: string | null
}

export function cardOf(event: ShownEvent): EventCardData {
  const start = new Date(event.start)
  const end = new Date(event.end)
  return {
    title: event.summary || m.event_untitled(),
    time: isAllDay(start, end)
      ? m.calendar_view_all_day()
      : m.horizon_time_range({ start: clock(start), end: clock(end) }),
    place: event.location && !/^https?:/i.test(event.location) ? event.location : null,
    url: meetingUrl(event),
  }
}
