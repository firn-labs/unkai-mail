/**
 * Who has time when (#137): what the server and the own calendars say,
 * brought together for the note in the event editor and for `SlotPlanner`.
 */

import { answeredWith, type ShownEvent } from './calendarEvents'
import type { Span } from './freeSlots'
import { isAllDay } from './weekLayout'

export interface Person {
  email: string
  name: string
  /** The user.  Their own calendars know better than the server. */
  own: boolean
}

/** What `get_attendee_availability` answers for one address. */
export interface Availability {
  email: string
  displayName: string | null
  /** `local-cache` only has the meetings the user knows about, so a gap in
   *  there doesn't mean that the person is free. */
  source: 'nc-freebusy' | 'local-cache' | 'unknown'
  busyPeriods: { start: string; end: string; kind: 'busy' | 'tentative' | 'unavailable' | 'free' }[]
}

export interface PersonTimes extends Person {
  busy: Span[]
  /** Outside of `busy` they have time.  Otherwise nobody knows. */
  complete: boolean
}

export type OwnEvent = ShownEvent & { transparency?: string | null }

/** When the user's own events keep them busy.  All-day events don't count:
 *  most of them are birthdays and holidays. */
export function ownBusy(events: OwnEvent[], own: ReadonlySet<string>): Span[] {
  return events
    .filter((e) => e.transparency !== 'TRANSPARENT' && !answeredWith(e, own, 'DECLINED'))
    .map((e) => ({ start: new Date(e.start), end: new Date(e.end) }))
    .filter((s) => !isAllDay(s.start, s.end))
}

/** One entry per person.  `self` is the time the edited event has on the
 *  server: it must not stand in its own way. */
export function timesOf(people: Person[], answers: Availability[], mine: Span[] | null, self?: Span): PersonTimes[] {
  const isSelf = (s: Span) =>
    !!self && s.start.getTime() === self.start.getTime() && s.end.getTime() === self.end.getTime()
  const found = new Map(answers.map((a) => [a.email.toLowerCase(), a]))
  return onePerAddress(people).map((p) => {
    if (p.own) return { ...p, busy: (mine ?? []).filter((s) => !isSelf(s)), complete: mine !== null }
    const answer = found.get(p.email.toLowerCase())
    const busy = (answer?.busyPeriods ?? [])
      .filter((b) => b.kind !== 'free')
      .map((b) => ({ start: new Date(b.start), end: new Date(b.end) }))
    return { ...p, busy: busy.filter((s) => !isSelf(s)), complete: answer?.source === 'nc-freebusy' }
  })
}

/** The organiser can be an attendee too. */
function onePerAddress(people: Person[]): Person[] {
  return [...new Map(people.map((p) => [p.email.toLowerCase(), p])).values()]
}

/** What keeps a person from coming to `slot`. */
export function clashOf(person: PersonTimes, slot: Span): Span | undefined {
  return person.busy.find((b) => b.start < slot.end && b.end > slot.start)
}

export interface Verdict {
  busy: PersonTimes[]
  unknown: PersonTimes[]
  free: PersonTimes[]
}

export function verdictFor(times: PersonTimes[], slot: Span): Verdict {
  const verdict: Verdict = { busy: [], unknown: [], free: [] }
  for (const person of times) {
    const group = clashOf(person, slot) ? 'busy' : person.complete ? 'free' : 'unknown'
    verdict[group].push(person)
  }
  return verdict
}

/** The busy times of all as blocks for `CalendarGrid`, each with the names of
 *  who is busy.  They are cut where that changes, so they never overlap. */
export function busyBlocks(times: PersonTimes[]): ShownEvent[] {
  const edges: { at: number; person: number; step: 1 | -1 }[] = []
  times.forEach((p, person) => {
    for (const b of p.busy) {
      if (b.end <= b.start) continue
      edges.push({ at: b.start.getTime(), person, step: 1 }, { at: b.end.getTime(), person, step: -1 })
    }
  })
  edges.sort((a, b) => a.at - b.at)
  const open = times.map(() => 0)
  const blocks: (Span & { names: string })[] = []
  edges.forEach((edge, i) => {
    open[edge.person] += edge.step
    const next = edges[i + 1]
    if (!next || next.at === edge.at) return
    const names = times.filter((_, p) => open[p] > 0).map((p) => p.name).join(', ')
    if (!names) return
    const last = blocks.at(-1)
    // Two meetings of the same people right after each other
    if (last?.names === names && last.end.getTime() === edge.at) last.end = new Date(next.at)
    else blocks.push({ names, start: new Date(edge.at), end: new Date(next.at) })
  })
  return blocks.map((b) => ({
    id: `busy-${b.start.getTime()}`,
    summary: b.names,
    start: b.start.toISOString(),
    end: b.end.toISOString(),
  }))
}
