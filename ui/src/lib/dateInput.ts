/**
 * Dates and times as the fields hold them, and what the user types.
 *
 * A day is `YYYY-MM-DD` and a time `HH:MM`, both without a zone.  Never give
 * a day to `new Date(…)`: that reads it as midnight in UTC, which is the day
 * before in the west.
 */

const pad = (n: number) => String(n).padStart(2, '0')
/** Nobody types more, and the patterns below never see a long text. */
const MAX_TYPED = 60

/** `YYYY-MM-DD` of a moment, in the user's zone. */
export function localDate(d: Date): string {
  return `${String(d.getFullYear()).padStart(4, '0')}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`
}

/** `HH:MM` of a moment, in the user's zone. */
export function localTime(d: Date): string {
  return `${pad(d.getHours())}:${pad(d.getMinutes())}`
}

/** The day, or null if there is no such day. */
function dayOf(year: number, month: number, day: number): Date | null {
  if (year < 1000 || year > 9999) return null
  const d = new Date(year, month - 1, day)
  return d.getMonth() === month - 1 && d.getDate() === day ? d : null
}

/** The midnight of `YYYY-MM-DD` in the user's zone.  Contacts can have it
 *  without the dashes. */
export function parseDay(value: string): Date | null {
  const parts = /^(\d{4})-?(\d{2})-?(\d{2})$/.exec(value)
  return parts && dayOf(+parts[1], +parts[2], +parts[3])
}

/** "Apr 28, 2026".  What is no date stays as it is: some address books have
 *  birthdays without a year. */
export function showDay(value: string, locale: string): string {
  return (
    parseDay(value)?.toLocaleDateString(locale, { year: 'numeric', month: 'short', day: 'numeric' }) ?? value
  )
}

/** Whether the language writes the month before the day. */
function monthFirst(locale: string): boolean {
  const parts = new Intl.DateTimeFormat(locale).formatToParts(new Date(2026, 0, 2)).map((p) => p.type)
  return parts.indexOf('month') < parts.indexOf('day')
}

/** The month whose name starts with `word`, in `locale` or English. */
function monthNamed(word: string, locale: string): number | null {
  const typed = word.toLocaleLowerCase(locale)
  if (typed.length < 3) return null
  for (const language of [locale, 'en']) {
    for (const length of ['long', 'short'] as const) {
      const month = new Intl.DateTimeFormat(language, { month: length })
      for (let i = 0; i < 12; i++) {
        if (month.format(new Date(2026, i, 1)).toLocaleLowerCase(language).startsWith(typed)) return i + 1
      }
    }
  }
  return null
}

function fullYear(year: string): number {
  // Two digits: up to 20 years ahead, everything else has been.
  if (year.length > 2) return +year
  const now = new Date().getFullYear()
  const guess = now - (now % 100) + +year
  return guess > now + 20 ? guess - 100 : guess
}

/**
 * A typed day as `YYYY-MM-DD`, or null.  Understands `2026-04-28`,
 * `28.4.2026`, `4/28/26` in the order of the language, `28. April`, and
 * takes this year if there is none.
 */
export function typedDay(text: string, locale: string, now = new Date()): string | null {
  const typed = text.trim().slice(0, MAX_TYPED)
  const valid = (year: number, month: number, day: number) => {
    const d = dayOf(year, month, day)
    return d && localDate(d)
  }

  const iso = /^(\d{4})[-/.](\d{1,2})[-/.](\d{1,2})$/.exec(typed)
  if (iso) return valid(+iso[1], +iso[2], +iso[3])

  const digits = /^(\d{1,2})([-/.]) ?(\d{1,2})(?:[-/.] ?(\d{4}|\d{2})?)?$/.exec(typed)
  if (digits) {
    const [, a, separator, b, y] = digits
    const year = y ? fullYear(y) : now.getFullYear()
    // With dots the day always comes first.
    const dayFirst = separator === '.' || !monthFirst(locale)
    return dayFirst
      ? (valid(year, +b, +a) ?? valid(year, +a, +b))
      : (valid(year, +a, +b) ?? valid(year, +b, +a))
  }

  const words = typed.split(/[\s.,/-]+/).filter(Boolean)
  const numbers = words.filter((w) => /^\d+$/.test(w))
  const names = words.filter((w) => !/\d/.test(w))
  if (names.length !== 1 || numbers.length < 1 || numbers.length > 2 || numbers.length + 1 !== words.length) return null
  const month = monthNamed(names[0], locale)
  if (!month) return null
  if (numbers[0].length > 2) numbers.reverse()
  const [day, year] = numbers
  return valid(year ? fullYear(year) : now.getFullYear(), month, +day)
}

/** A typed time as `HH:MM`, or null: `8:05`, `8.05`, `805`, `8`, `8 pm`. */
export function typedTime(text: string): string | null {
  const parts = /^(\d{1,2})(?:[:.h]?(\d{2}))? ?(?:([ap])\.?m\.?|uhr)?$/i.exec(text.trim().slice(0, MAX_TYPED))
  if (!parts) return null
  const [, h, min = '00', half] = parts
  let hour = +h
  if (half) {
    if (hour < 1 || hour > 12) return null
    hour = (hour % 12) + (half.toLowerCase() === 'p' ? 12 : 0)
  }
  return hour < 24 && +min < 60 ? `${pad(hour)}:${min}` : null
}

/** Date and time of `YYYY-MM-DDTHH:MM`, both empty if there is none. */
export function splitDateTime(value: string): { date: string; time: string } {
  const [date = '', time = ''] = value.split('T')
  return { date, time }
}

export function showDateTime(value: string, locale: string): string {
  const { date, time } = splitDateTime(value)
  return date && time ? `${showDay(date, locale)}, ${time}` : value
}

/** The time for a day that was picked without one: 9:00, or for today the
 *  next full hour. */
export function timeFor(date: string, now = new Date()): string {
  if (date !== localDate(now)) return '09:00'
  return now.getHours() === 23 ? '23:59' : `${pad(now.getHours() + 1)}:00`
}

/** The hour and the minute of `HH:MM`, or null if there is no time. */
export function splitTime(time: string): [hour: string, minute: string] | null {
  const parts = /^(\d{2}):(\d{2})$/.exec(time)
  return parts && [parts[1], parts[2]]
}

/** `time` with another hour or minute.  Without a time, an hour starts at
 *  its first minute, and a minute belongs to the hour of now. */
export function timeWith(time: string, part: 'hour' | 'minute', number: string, now = new Date()): string {
  const [hour, minute] = splitTime(time) ?? [pad(now.getHours()), '00']
  return part === 'hour' ? `${number}:${minute}` : `${hour}:${number}`
}

/** A typed day with a time after it as `YYYY-MM-DDTHH:MM`, or null.  Only a
 *  time means today, only a day gets the one of `timeFor`. */
export function typedDateTime(text: string, locale: string, now = new Date()): string | null {
  const typed = text.trim().slice(0, MAX_TYPED)
  const day = typedDay(typed, locale, now)
  if (day) return `${day}T${timeFor(day, now)}`
  const onlyTime = /[:apu]/i.test(typed) ? typedTime(typed) : null
  if (onlyTime) return `${localDate(now)}T${onlyTime}`
  // The time is the end that makes the rest a day.
  for (let at = typed.search(/[\s,T]/); at > 0 && at < typed.length; at++) {
    if (!/[\s,T]/.test(typed[at])) continue
    const date = typedDay(typed.slice(0, at).replace(/,$/, ''), locale, now)
    const time = date && typedTime(typed.slice(at + 1))
    if (time) return `${date}T${time}`
  }
  return null
}

/** Whether a typed day already has its year, so that `1.2.20` on the way to
 *  `1.2.2026` is not taken for 2020. */
export const hasFullYear = (text: string) => /\d{4}/.test(text)
/** Whether a typed time already has its minutes. */
export const hasMinutes = (text: string) => /\d[:.]\d{2}$/.test(text.trim())
/** The same behind a day, where a dot could still belong to the day. */
export const endsWithTime = (text: string) => /\d:\d{2}$/.test(text.trim())

/** The midnight so many days later; over a clock change too. */
export function addDays(day: Date, days: number): Date {
  return new Date(day.getFullYear(), day.getMonth(), day.getDate() + days)
}

export function addMonths(day: Date, months: number): Date {
  const first = new Date(day.getFullYear(), day.getMonth() + months, 1)
  const last = new Date(first.getFullYear(), first.getMonth() + 1, 0).getDate()
  // From the 31st to a shorter month: its last day.
  return new Date(first.getFullYear(), first.getMonth(), Math.min(day.getDate(), last))
}

/** What a calendar sheet shows: the days of a month, the months of a year or
 *  a block of years. */
export type SheetMode = 'days' | 'months' | 'years'

/** Where a key leads from `day`, or null if it isn't one for moving. */
export function moveOnSheet(day: Date, key: string, mode: SheetMode, shift = false): Date | null {
  const days = (n: number) => addDays(day, n)
  const page = key === 'PageUp' ? -1 : key === 'PageDown' ? 1 : 0
  if (mode === 'days') {
    const weekday = (day.getDay() + 6) % 7
    switch (key) {
      case 'ArrowLeft': return days(-1)
      case 'ArrowRight': return days(1)
      case 'ArrowUp': return days(-7)
      case 'ArrowDown': return days(7)
      case 'Home': return days(-weekday)
      case 'End': return days(6 - weekday)
    }
    return page ? addMonths(day, page * (shift ? 12 : 1)) : null
  }
  // Both sheets have three columns and twelve cells.
  const step = { ArrowLeft: -1, ArrowRight: 1, ArrowUp: -3, ArrowDown: 3 }[key] ?? page * 12
  return step ? addMonths(day, step * (mode === 'years' ? 12 : 1)) : null
}
