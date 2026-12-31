import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { ONLY_TODAY, PAST_DAYS, suggestionsWithin, REMINDER_TIMES, UPCOMING_DAYS, type Suggestion } from './dateSuggestions'
import { PICKER_KINDS, type PickerKind } from './pickerKinds'

beforeEach(() => void vi.stubEnv('TZ', 'Europe/Berlin'))
afterEach(() => void vi.unstubAllEnvs())

const all = (list: Suggestion[], kind: PickerKind, now: Date) =>
  list.map(({ at }) => PICKER_KINDS[kind].valueOf(at(now)))

describe('the suggestions', () => {
  it('go over the end of a month and a year', () => {
    expect(all(UPCOMING_DAYS, 'date', new Date(2026, 11, 31, 17))).toEqual(['2026-12-31', '2027-01-01', '2027-01-07'])
    expect(all(PAST_DAYS, 'date', new Date(2028, 2, 1, 8))).toEqual(['2028-03-01', '2028-02-29', '2028-02-23'])
    expect(all(REMINDER_TIMES, 'datetime', new Date(2026, 11, 31, 22, 30))).toEqual([
      '2026-12-31T23:30', '2027-01-01T01:30', '2027-01-01T09:00',
    ])
  })

  it('know what tomorrow is around midnight', () => {
    expect(REMINDER_TIMES[2].at(new Date(2026, 5, 10, 0, 0))).toEqual(new Date(2026, 5, 11, 9))
    expect(REMINDER_TIMES[2].at(new Date(2026, 5, 10, 23, 59))).toEqual(new Date(2026, 5, 11, 9))
  })

  it('are right when the clocks change', () => {
    // At 2:00 it is 3:00 in March, and in October 2:30 comes twice.
    const march = new Date('2026-03-29T01:30:00+01:00')
    expect(all(REMINDER_TIMES, 'datetime', march)).toEqual(['2026-03-29T03:30', '2026-03-29T05:30', '2026-03-30T09:00'])
    const october = new Date('2026-10-25T02:30:00+02:00')
    expect(REMINDER_TIMES[0].at(october).toISOString()).toBe('2026-10-25T01:30:00.000Z')
    // A day of 25 hours is still one day, also at its end.
    expect(all(UPCOMING_DAYS, 'date', new Date(2026, 9, 25, 23, 30))[1]).toBe('2026-10-26')
    expect(all(PAST_DAYS, 'date', new Date(2026, 9, 26, 0, 10))[1]).toBe('2026-10-25')
  })

  it('are left out before the first and after the last possible value', () => {
    const { valueOf } = PICKER_KINDS.date
    const within = (min?: string, max?: string) =>
      all(suggestionsWithin(UPCOMING_DAYS, valueOf, { min, max }, new Date(2026, 11, 31)), 'date', new Date(2026, 11, 31))
    expect(within()).toHaveLength(3)
    expect(within('2027-01-01')).toEqual(['2027-01-01', '2027-01-07'])
    expect(within('', '2027-01-01')).toEqual(['2026-12-31', '2027-01-01'])
    expect(within('2027-02-01')).toEqual([])
    expect(suggestionsWithin(ONLY_TODAY, valueOf, {})).toEqual(ONLY_TODAY)
  })

  it('come back from the field as the same moment', () => {
    const at = new Date(2026, 3, 28, 14, 5)
    for (const kind of ['date', 'datetime'] as const) {
      const { valueOf, momentOf } = PICKER_KINDS[kind]
      expect(valueOf(momentOf(valueOf(at))!)).toBe(valueOf(at))
    }
    expect(PICKER_KINDS.datetime.momentOf('')).toBeNull()
    expect(PICKER_KINDS.date.momentOf('')).toBeNull()
    expect(PICKER_KINDS.time.momentOf('')).toBeNull()
  })
})
