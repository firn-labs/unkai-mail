import { describe, expect, it } from 'vitest'
import { busyBlocks, ownBusy, timesOf, verdictFor, type Availability, type PersonTimes } from './availability'

const at = (hour: number, minute = 0) => new Date(2027, 0, 12, hour, minute)
const span = (from: number, to: number) => ({ start: at(from), end: at(to) })
const person = (name: string, own = false) => ({ email: `${name.toLowerCase()}@example.com`, name, own })
const answer = (name: string, source: Availability['source'], ...busy: [number, number][]): Availability => ({
  email: `${name.toLowerCase()}@example.com`,
  displayName: null,
  source,
  busyPeriods: busy.map(([a, b]) => ({ start: at(a).toISOString(), end: at(b).toISOString(), kind: 'busy' })),
})
const names = (list: PersonTimes[]) => list.map((p) => p.name)

describe('verdictFor', () => {
  const people = [person('You', true), person('Jane'), person('Alex'), person('Kim')]
  const answers = [answer('Jane', 'nc-freebusy', [14, 15]), answer('Alex', 'local-cache', [9, 10]), answer('Kim', 'unknown')]

  it('says free only of people whose calendar it knows', () => {
    const v = verdictFor(timesOf(people, answers, []), span(10, 11))
    expect([names(v.free), names(v.unknown), names(v.busy)]).toEqual([['You', 'Jane'], ['Alex', 'Kim'], []])
  })

  it('finds who is busy, also from the own calendars', () => {
    expect(names(verdictFor(timesOf(people, answers, [span(9, 12)]), span(9, 10)).busy)).toEqual(['You', 'Alex'])
  })

  it('lets a meeting begin when the last one ends', () => {
    expect(verdictFor(timesOf(people, answers, []), span(15, 16)).busy).toEqual([])
  })

  it('ignores the edited event itself', () => {
    const times = timesOf(people, answers, [span(14, 15)], span(14, 15))
    expect(verdictFor(times, span(14, 15)).busy).toEqual([])
  })

  it('lists an address only once', () => {
    expect(timesOf([person('Jane'), { ...person('Jane'), email: 'JANE@example.com' }], answers, null)).toHaveLength(1)
  })
})

describe('ownBusy', () => {
  const event = (x = {}) => ({ id: '1', summary: '', start: at(9).toISOString(), end: at(10).toISOString(), ...x })
  it('leaves out what does not keep the user busy', () => {
    const declined = { attendees: [{ email: 'You@example.com', status: 'DECLINED' }] }
    const allDay = { start: '2027-01-12T00:00:00Z', end: '2027-01-13T00:00:00Z' }
    const events = [event(), event({ transparency: 'TRANSPARENT' }), event(declined), event(allDay)]
    expect(ownBusy(events, new Set(['you@example.com']))).toEqual([span(9, 10)])
  })
})

describe('busyBlocks', () => {
  const times = (name: string, ...busy: [number, number][]): PersonTimes => ({
    ...person(name),
    busy: busy.map(([a, b]) => span(a, b)),
    complete: true,
  })
  const shown = (list: PersonTimes[]) =>
    busyBlocks(list).map((b) => [b.summary, new Date(b.start).getHours(), new Date(b.end).getHours()])

  it('cuts where the people change', () => {
    expect(shown([times('Jane', [9, 11]), times('Alex', [10, 12])])).toEqual([
      ['Jane', 9, 10],
      ['Jane, Alex', 10, 11],
      ['Alex', 11, 12],
    ])
  })

  it('joins what follows or overlaps for the same person', () => {
    expect(shown([times('Jane', [9, 10], [10, 11], [9, 12])])).toEqual([['Jane', 9, 12]])
    expect(shown([times('Jane', [9, 10], [11, 12])])).toEqual([
      ['Jane', 9, 10],
      ['Jane', 11, 12],
    ])
  })
})
