/** Finds times that suit everyone (#137), for `SlotPlanner.svelte`. */

export interface Span {
  start: Date
  end: Date
}

const STEP = 15 * 60_000

/**
 * The first `count` times of `length` milliseconds within `window` that no
 * one is busy in.  They start on a quarter of an hour, don't overlap, and
 * at most two come from the same gap, so that there is a real choice.
 */
export function freeSlots(busy: Span[], window: Span, length: number, count = 3): Span[] {
  const found: Span[] = []
  if (length <= 0) return found
  const sorted = [...busy].sort((a, b) => a.start.getTime() - b.start.getTime())
  let from = window.start.getTime()
  const until = window.end.getTime()

  const fill = (to: number) => {
    let start = Math.ceil(from / STEP) * STEP
    for (let n = 0; n < 2 && found.length < count && start + length <= to; n++) {
      found.push({ start: new Date(start), end: new Date(start + length) })
      start = Math.ceil((start + length) / STEP) * STEP
    }
  }
  for (const span of sorted) {
    if (span.end.getTime() <= from) continue
    if (span.start.getTime() >= until) break
    fill(span.start.getTime())
    from = Math.max(from, span.end.getTime())
  }
  fill(until)
  return found
}
