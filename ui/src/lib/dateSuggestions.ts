/**
 * What the date picker offers with one click.  All lists are here; a field
 * only names one: `<DateField suggestions={UPCOMING_DAYS} />`.
 */

import { addDays } from './dateInput'
import { m } from '../paraglide/messages'

export interface Suggestion {
  label: () => string
  /** Asked when the user clicks, so that "in 1 hour" counts from then. */
  at: (now: Date) => Date
}

/** Those whose value isn't before `min` or after `max`. */
export function suggestionsWithin(
  suggestions: Suggestion[],
  valueOf: (at: Date) => string,
  { min = '', max = '' }: { min?: string; max?: string },
  now = new Date(),
): Suggestion[] {
  return suggestions.filter(({ at }) => {
    const value = valueOf(at(now))
    return value >= min && (!max || value <= max)
  })
}

const HOUR = 3_600_000

const today: Suggestion = { label: m.date_field_today, at: (now) => now }

export const ONLY_TODAY: Suggestion[] = [today]

/** For what is ahead: events, tasks, the end of a share. */
export const UPCOMING_DAYS: Suggestion[] = [
  today,
  { label: m.tasks_view_due_tomorrow, at: (now) => addDays(now, 1) },
  { label: m.calendar_view_next_week, at: (now) => addDays(now, 7) },
]

/** For what has been, such as mails to search for. */
export const PAST_DAYS: Suggestion[] = [
  today,
  { label: m.maillist_yesterday, at: (now) => addDays(now, -1) },
  { label: m.date_field_week_ago, at: (now) => addDays(now, -7) },
]

export const REMINDER_TIMES: Suggestion[] = [
  { label: m.mail_reminder_in_1h, at: (now) => new Date(now.getTime() + HOUR) },
  { label: m.mail_reminder_in_3h, at: (now) => new Date(now.getTime() + 3 * HOUR) },
  {
    label: m.mail_reminder_tomorrow,
    at: (now) => new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1, 9),
  },
]
