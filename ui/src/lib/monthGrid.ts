/** The days of a month as rows of a calendar sheet. */

/** Midnight of the Monday of the week that `day` is in. */
export function mondayOf(day: Date): Date {
  return new Date(day.getFullYear(), day.getMonth(), day.getDate() - ((day.getDay() + 6) % 7))
}

/** Full weeks from Monday to Sunday that cover the month of `day`. */
export function monthGrid(day: Date): Date[][] {
  const next = new Date(day.getFullYear(), day.getMonth() + 1, 1)
  const weeks: Date[][] = []
  let d = mondayOf(new Date(day.getFullYear(), day.getMonth(), 1))
  while (d < next) {
    weeks.push(Array.from({ length: 7 }, (_, i) => new Date(d.getFullYear(), d.getMonth(), d.getDate() + i)))
    d = new Date(d.getFullYear(), d.getMonth(), d.getDate() + 7)
  }
  return weeks
}

/** ISO 8601: week 1 is the one with the first Thursday of the year. */
export function weekNumber(day: Date): number {
  const monday = mondayOf(day)
  const thursday = new Date(monday.getFullYear(), monday.getMonth(), monday.getDate() + 3)
  const first = mondayOf(new Date(thursday.getFullYear(), 0, 4))
  // Rounded, because a clock change makes a day an hour longer or shorter.
  return Math.round((monday.getTime() - first.getTime()) / (7 * 86_400_000)) + 1
}

export function isSameDay(a: Date, b: Date): boolean {
  return a.toDateString() === b.toDateString()
}
