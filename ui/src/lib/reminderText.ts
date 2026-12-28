/** What the calendar reminder says, in the notification (`App.svelte`)
 *  and in the popup (`StandaloneReminder.svelte`). */

import { m } from '../paraglide/messages'

/** "now" / "in 5 min" / "in 2 hours" / "in 1h 30m" */
export function formatLeadTime(minutes: number): string {
  if (minutes <= 0) return m.reminder_now()
  if (minutes < 60) return m.reminder_in_minutes({ minutes })
  const hours = Math.floor(minutes / 60)
  const rest = minutes % 60
  if (rest === 0) return m.reminder_in_hours({ count: hours })
  return m.reminder_in_hours_minutes({ hours, minutes: rest })
}

/** The first three attendees and how many more there are.  Notifications
 *  on Linux wrap badly after three lines. */
export function formatAttendees(list: string[]): string {
  const names = list.slice(0, 3).join(', ')
  return list.length > 3 ? m.reminder_attendees_more({ names, count: list.length - 3 }) : names
}

/** "14:00" in the user's time zone. */
export function formatReminderClock(iso: string): string {
  return new Date(iso).toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' })
}
