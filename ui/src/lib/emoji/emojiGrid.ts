/**
 * Which emojis of the grid are in the page.  Setting and drawing a coloured
 * character takes the system long, so only those in sight are there, a few
 * rows around them, and the one the keyboard is on.
 */

/** As in `.uk-emo`. */
export const CELL = 36
/** Rows above and below, for the next step of the wheel. */
const SPARE = 2

export interface EmojiGrid {
  count: number
  columns: number
  /** How far it is scrolled, in rows. */
  firstRow: number
  /** Its height, in rows. */
  rows: number
  /** The emoji the keyboard is on. */
  at: number
}

export const columnsIn = (width: number) => Math.floor(width / CELL)

/** Their numbers, in order.  Nothing as long as the size isn't known. */
export function numbersInPage({ count, columns, firstRow, rows, at }: EmojiGrid): number[] {
  if (columns < 1) return []
  const from = Math.max(0, firstRow - SPARE) * columns
  const to = Math.min(count, (firstRow + rows + SPARE) * columns)
  const numbers = Array.from({ length: Math.max(0, to - from) }, (_, i) => from + i)
  if (at < from) numbers.unshift(at)
  else if (at >= Math.max(from, to) && at < count) numbers.push(at)
  return numbers
}
