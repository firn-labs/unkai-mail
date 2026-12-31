/**
 * "Remind me" of a mail (#415): how a time is read and shown.  The quick
 * choices are `REMINDER_TIMES` in `dateSuggestions.ts`.
 */

import { getLocale } from '../paraglide/runtime'

/** Unix seconds. */
type Moment = number

export const reminderMoment = (at: Date): Moment => Math.floor(at.getTime() / 1000)

export function formatReminderTime(when: Moment): string {
  return new Date(when * 1000).toLocaleString(getLocale(), { dateStyle: 'short', timeStyle: 'short' })
}

/** The value of a `DateTimeField`, `null` if it is empty.  A time in
 *  the past is fine: the reminder comes right away. */
export function reminderFromInput(value: string): Moment | null {
  const time = value ? new Date(value).getTime() : NaN
  return Number.isFinite(time) ? Math.floor(time / 1000) : null
}
