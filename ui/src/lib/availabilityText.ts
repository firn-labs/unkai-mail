import type { PersonTimes, Verdict } from './availability'
import { m } from '../paraglide/messages'

const names = (people: PersonTimes[]) => people.map((p) => p.name).join(', ')

/** Whether a time suits everyone, in words.  "Everyone" only if that is
 *  known of everyone. */
export function verdictText({ busy, unknown, free }: Verdict): { main: string; more?: string } {
  const notKnown = unknown.length ? m.free_busy_unknown({ names: names(unknown) }) : undefined
  if (busy.length) return { main: m.free_busy_busy({ names: names(busy) }), more: notKnown }
  if (!notKnown) return { main: m.free_busy_everyone() }
  return free.length ? { main: m.free_busy_others(), more: notKnown } : { main: notKnown }
}
