import { m } from '../paraglide/messages'
import { getLocale } from '../paraglide/runtime'

/** "5 min. ago" for a time in the last week, else the date.  Empty for
 *  an unknown time (0). */
export function formatRelative(unixSeconds: number, now = Date.now()): string {
  if (!unixSeconds) return ''
  const minutes = Math.floor((now / 1000 - unixSeconds) / 60)
  const say = new Intl.RelativeTimeFormat(getLocale(), { numeric: 'auto', style: 'short' })
  if (minutes < 1) return say.format(0, 'second')
  if (minutes < 60) return say.format(-minutes, 'minute')
  if (minutes < 60 * 24) return say.format(-Math.floor(minutes / 60), 'hour')
  if (minutes < 60 * 24 * 7) return say.format(-Math.floor(minutes / (60 * 24)), 'day')
  return new Date(unixSeconds * 1000).toLocaleDateString(getLocale())
}

/** "in 18 minutes", "5 minutes ago" or, from an hour on, "in 3 hours": how
 *  far `date` is from now. */
export function formatDistance(date: Date, now: Date): string {
  const minutes = Math.round((date.getTime() - now.getTime()) / 60_000)
  const say = new Intl.RelativeTimeFormat(getLocale(), { numeric: 'auto' })
  if (minutes === 0) return say.format(0, 'second')
  if (Math.abs(minutes) < 60) return say.format(minutes, 'minute')
  return say.format(Math.round(minutes / 60), 'hour')
}

/** For a table column: the time for today, "Yesterday", else the date. */
export function formatDay(date: Date, now = new Date()): string {
  if (Number.isNaN(date.getTime()) || date.getTime() === 0) return ''
  const yesterday = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1)
  if (date.toDateString() === now.toDateString())
    return date.toLocaleTimeString(getLocale(), { hour: '2-digit', minute: '2-digit' })
  if (date.toDateString() === yesterday.toDateString()) return m.maillist_yesterday()
  return date.toLocaleDateString(getLocale(), { day: '2-digit', month: '2-digit', year: 'numeric' })
}
