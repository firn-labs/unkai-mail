/**
 * When a task is due, and what the date and time fields make of it.
 *
 * A task can be due on a day, without a time.  The backend sends midnight
 * UTC of that day then, which is another time here, or even the day before.
 * So nothing else reads `task.due`.
 */

export interface Due {
  /** RFC 3339. */
  due?: string | null
  due_is_day?: boolean
}

/** What `DateField` and `TimeField` hold; empty if there is none. */
export interface DueFields {
  /** `YYYY-MM-DD` */
  date: string
  /** `HH:MM` */
  time: string
}

const pad = (n: number) => String(n).padStart(2, '0')

/** `YYYY-MM-DD` of a moment, in the user's zone. */
export function localDate(d: Date): string {
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`
}

/** When the task is due.  A day is its midnight in the user's zone. */
export function dueDate(task: Due): Date | null {
  if (!task.due) return null
  const d = new Date(task.due)
  if (Number.isNaN(d.getTime())) return null
  return task.due_is_day ? new Date(d.getUTCFullYear(), d.getUTCMonth(), d.getUTCDate()) : d
}

export function dueFields(task: Due): DueFields {
  const d = dueDate(task)
  if (!d) return { date: '', time: '' }
  return {
    date: localDate(d),
    time: task.due_is_day ? '' : `${pad(d.getHours())}:${pad(d.getMinutes())}`,
  }
}

/** The fields for the server.  Without a time the task is due on the day, a
 *  time without a date means today. */
export function dueOfFields({ date, time }: DueFields, now = new Date()) {
  const day = date || (time ? localDate(now) : '')
  // Without an offset a date with a time is local.
  const ms = new Date(time ? `${day}T${time}` : `${day}T00:00Z`).getTime()
  const dueUnix = day && !Number.isNaN(ms) ? Math.round(ms / 1000) : null
  return { dueUnix, dueIsDay: dueUnix !== null && !time }
}
