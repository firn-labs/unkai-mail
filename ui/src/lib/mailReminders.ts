/**
 * "Remind me" of a mail (#415): the quick choices and how a time is shown.
 * Used by the menu of the mail list and by the reader.
 */

import { m } from '../paraglide/messages'
import { getLocale } from '../paraglide/runtime'

/** Unix seconds. */
type Moment = number

/** The quick choices.  Computed when the menu opens, so "in 1 hour" counts
 *  from then. */
export function reminderPresets(now = new Date()): { label: string; when: Moment }[] {
  const tomorrow = new Date(now)
  tomorrow.setDate(now.getDate() + 1)
  tomorrow.setHours(9, 0, 0, 0)
  const seconds = Math.floor(now.getTime() / 1000)
  return [
    { label: m.mail_reminder_in_1h(), when: seconds + 3600 },
    { label: m.mail_reminder_in_3h(), when: seconds + 3 * 3600 },
    { label: m.mail_reminder_tomorrow(), when: Math.floor(tomorrow.getTime() / 1000) },
  ]
}

export function formatReminderTime(when: Moment): string {
  return new Date(when * 1000).toLocaleString(getLocale(), { dateStyle: 'short', timeStyle: 'short' })
}

/** The value of a `datetime-local` field, `null` if it is empty.  A time in
 *  the past is fine: the reminder comes right away. */
export function reminderFromInput(value: string): Moment | null {
  const time = value ? new Date(value).getTime() : NaN
  return Number.isFinite(time) ? Math.floor(time / 1000) : null
}
