/**
 * The headings of the mail list: "Today", "Yesterday", the days of the last
 * week, then the months.
 */

import { m } from '../paraglide/messages'
import { getLocale } from '../paraglide/runtime'

const midnight = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime()

/** Whole days between `date` and `now`; negative in the future. */
function daysAgo(date: Date, now: Date): number {
  // Rounded, because a day with a clock change has 23 or 25 hours.
  return Math.round((midnight(now) - midnight(date)) / 86_400_000)
}

export function dayHeading(date: Date, now: Date): string {
  const days = daysAgo(date, now)
  // The sender's clock can be ahead.
  if (days <= 0) return m.maillist_today()
  if (days === 1) return m.maillist_yesterday()
  if (days < 7) return date.toLocaleDateString(getLocale(), { weekday: 'long' })
  const month = date.toLocaleDateString(getLocale(), { month: 'long', year: 'numeric' })
  return days < 14 ? m.maillist_last_week() : month
}

/** The time in a row: precise for today, short for the rest. */
export function rowTime(date: Date, now: Date): string {
  const days = daysAgo(date, now)
  if (days <= 0) return date.toLocaleTimeString(getLocale(), { hour: '2-digit', minute: '2-digit' })
  if (days < 7) return date.toLocaleDateString(getLocale(), { weekday: 'short' })
  const year = date.getFullYear() === now.getFullYear() ? undefined : ('numeric' as const)
  return date.toLocaleDateString(getLocale(), { day: 'numeric', month: 'short', year })
}
