/**
 * "Remind me" of a mail (#415): how a time is read and shown.  The quick
 * choices are `REMINDER_TIMES` in `dateSuggestions.ts`.
 */

import { m } from '../paraglide/messages'
import { getLocale } from '../paraglide/runtime'
import * as api from './api'
import { messageKey, refOf, type MessageRow } from './messageRef'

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

/** A row of the mail list, as far as reminders go. */
export type ReminderRow = MessageRow & { reminder_at?: Moment | null }

/** Sets or removes (`null`) the reminder of these rows.  They show it at
 *  once, and what they had before if it couldn't be saved.  `problem` is for
 *  the user: some mails can be gone, or nothing was `saved`. */
export async function setReminders(
  rows: ReminderRow[],
  when: Moment | null,
): Promise<{ saved: boolean; problem: string }> {
  const before = rows.map((row) => row.reminder_at ?? null)
  const undo = (failed: (row: ReminderRow) => boolean) =>
    rows.forEach((row, i) => {
      // Not if it was changed again in the meantime.
      if (failed(row) && (row.reminder_at ?? null) === when) row.reminder_at = before[i]
    })
  for (const row of rows) row.reminder_at = when
  try {
    const missing = new Set((await api.mail.setMessageReminders({ mails: rows.map(refOf), remindAt: when })).map(messageKey))
    undo((row) => missing.has(messageKey(refOf(row))))
    return { saved: true, problem: missing.size ? m.mail_reminder_gone({ count: missing.size }) : '' }
  } catch (e) {
    console.warn('set_message_reminders failed:', e)
    undo(() => true)
    return { saved: false, problem: m.mail_reminder_failed() }
  }
}

/** How many of these mails have a reminder, and what to say about it. */
export function reminderState(rows: ReminderRow[]): { set: number; text: string } {
  const times = rows.flatMap((row) => row.reminder_at ?? [])
  if (!times.length) return { set: 0, text: '' }
  const same = times.length === rows.length && new Set(times).size === 1
  return {
    set: times.length,
    text: same
      ? m.mail_reminder_set_for({ time: formatReminderTime(times[0]) })
      : m.mail_reminder_some_set({ set: times.length, count: rows.length }),
  }
}
