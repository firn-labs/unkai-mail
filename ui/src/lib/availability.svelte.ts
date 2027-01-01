import * as api from './api'
import { ownBusy, timesOf, type Availability, type Person } from './availability'
import type { DateRange } from './calendarRange'
import { readEvents } from './dayEvents'
import { formatError } from './errors'
import type { Span } from './freeSlots'

interface Question {
  ncId: string
  people: Person[]
  range: DateRange
}

/**
 * Asks when people have time, again whenever the question changes.  Several
 * people are often added one after the other, so it waits a moment.
 *
 * `ask` returns null while there is nothing to ask.  `self` is the time the
 * edited event has on the server.
 */
export function useAvailability(ask: () => Question | null, self?: () => Span | undefined) {
  // As text, so that the same question isn't asked twice: the editor makes
  // new dates with every change.
  const key = $derived.by(() => {
    const q = ask()
    if (!q) return null
    return JSON.stringify({
      ncId: q.ncId,
      others: q.people.filter((p) => !p.own).map((p) => p.email),
      own: q.people.some((p) => p.own),
      from: q.range.start.toISOString(),
      to: q.range.end.toISOString(),
    })
  })

  let answer = $state.raw<{ key: string; others: Availability[]; mine: Span[] | null } | null>(null)
  let failure = $state.raw<{ key: string; text: string } | null>(null)

  $effect(() => {
    if (!key) return
    const mine = key
    const { ncId, others, own, from, to } = JSON.parse(mine)
    let over = false
    const timer = setTimeout(async () => {
      try {
        const [found, events] = await Promise.all([
          others.length
            ? api.calendar.getAttendeeAvailability({ ncId, attendeeEmails: others, rangeStart: from, rangeEnd: to })
            : [],
          own ? readEvents({ start: new Date(from), end: new Date(to) }) : null,
        ])
        if (over) return
        answer = { key: mine, others: found, mine: events && ownBusy(events.events, events.own) }
      } catch (e) {
        if (!over) failure = { key: mine, text: formatError(e) }
      }
    }, 250)
    return () => {
      over = true
      clearTimeout(timer)
    }
  })

  const current = $derived(answer && answer.key === key ? answer : null)
  const error = $derived(failure && failure.key === key ? failure.text : '')
  const times = $derived(current ? timesOf(ask()?.people ?? [], current.others, current.mine, self?.()) : [])

  return {
    get times() {
      return times
    },
    get error() {
      return error
    },
    get loading() {
      return !!key && !current && !error
    },
  }
}
