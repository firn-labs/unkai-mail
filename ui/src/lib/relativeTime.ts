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
