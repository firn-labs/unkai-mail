import { describe, expect, it } from 'vitest'
import {
  addMonths, showDateTime, showDay, localDate, moveOnSheet, parseDay, splitTime, timeFor, timeWith, typedDateTime, typedDay, typedTime,
} from './dateInput'

const now = new Date(2026, 11, 31, 14, 41)

describe('days', () => {
  it('is a day in the zone of the user, never the one before', () => {
    const day = parseDay('2026-04-28')!
    expect([day.getFullYear(), day.getMonth(), day.getDate()]).toEqual([2026, 3, 28])
    expect(localDate(day)).toBe('2026-04-28')
  })

  it('knows which days there are', () => {
    expect(parseDay('2024-02-29')).not.toBeNull()
    expect(parseDay('2026-02-29')).toBeNull()
    expect(parseDay('2026-4-28')).toBeNull()
    expect(parseDay('')).toBeNull()
  })

  it('reads the short form of contacts', () => {
    expect(showDay('19900504', 'en')).toBe('May 4, 1990')
  })

  it('leaves a birthday without a year as it is', () => {
    expect(showDay('--04-28', 'en')).toBe('--04-28')
    expect(showDay('', 'en')).toBe('')
  })

  it.each(['en', 'de'])('reads every day it shows (%s)', (locale) => {
    for (let month = 1; month <= 12; month++) {
      const day = `2026-${String(month).padStart(2, '0')}-09`
      expect(typedDay(showDay(day, locale), locale, now)).toBe(day)
    }
  })

  it.each([
    ['2026-04-28', 'en', '2026-04-28'],
    ['4/5/2026', 'en', '2026-04-05'],
    ['4/5/2026', 'de', '2026-05-04'],
    ['28/4/2026', 'en', '2026-04-28'],
    ['5.4.2026', 'en', '2026-04-05'],
    ['5. 4. 2026', 'de', '2026-04-05'],
    ['5.4.', 'de', '2026-04-05'],
    ['5.4.26', 'de', '2026-04-05'],
    ['5.4.80', 'de', '1980-04-05'],
    ['28. April', 'de', '2026-04-28'],
    ['3 mär 2027', 'de', '2027-03-03'],
    ['May 3', 'de', '2026-05-03'],
    ['31.2.2026', 'de', null],
    ['tomorrow', 'en', null],
    ['5', 'de', null],
    ['', 'de', null],
  ])('reads %s in %s', (text, locale, day) => {
    expect(typedDay(text, locale, now)).toBe(day)
  })
})

describe('times', () => {
  it.each([
    ['08:45', '08:45'], ['8:45', '08:45'], ['8.45', '08:45'], ['845', '08:45'], ['1430', '14:30'], ['8', '08:00'],
    ['8 pm', '20:00'], ['12am', '00:00'], ['12:30 p.m.', '12:30'], ['14 Uhr', '14:00'],
    ['24:00', null], ['12:60', null], ['13 pm', null], ['abc', null], ['', null],
  ])('reads %s', (text, time) => {
    expect(typedTime(text)).toBe(time)
  })
})

describe('hours and minutes', () => {
  it('change one and keep the other', () => {
    expect(timeWith('08:15', 'hour', '17', now)).toBe('17:15')
    expect(timeWith('08:15', 'minute', '40', now)).toBe('08:40')
  })

  it('start at the full hour, or in the hour of now', () => {
    expect(timeWith('', 'hour', '17', now)).toBe('17:00')
    expect(timeWith('', 'minute', '45', now)).toBe('14:45')
    expect(timeWith('', 'minute', '05', new Date(2026, 0, 1, 0, 3))).toBe('00:05')
  })

  it('are none if there is no time', () => {
    expect(splitTime('08:15')).toEqual(['08', '15'])
    expect(splitTime('')).toBeNull()
    expect(splitTime('8:15')).toBeNull()
  })
})

describe('a day with a time', () => {
  it.each(['en', 'de'])('reads what it shows (%s)', (locale) => {
    expect(typedDateTime(showDateTime('2027-01-02T08:05', locale), locale, now)).toBe('2027-01-02T08:05')
  })

  it.each([
    ['2027-01-02T08:05', '2027-01-02T08:05'],
    ['2.1.2027 8:05', '2027-01-02T08:05'],
    ['2. Januar 2027, 8 Uhr', '2027-01-02T08:00'],
    ['2.1.2027', '2027-01-02T09:00'],
    ['31.12.2026', '2026-12-31T15:00'],
    ['16:30', '2026-12-31T16:30'],
    ['2.1.2027 25:00', null],
    ['', null],
  ])('reads %s', (text, value) => {
    expect(typedDateTime(text, 'de', now)).toBe(value)
  })

  it('offers no time that is over', () => {
    expect(timeFor('2026-12-31', new Date(2026, 11, 31, 23, 10))).toBe('23:59')
  })

  it('is quick with a long text', () => {
    const start = performance.now()
    typedDateTime('1 '.repeat(100_000), 'de', now)
    typedDay('.'.repeat(100_000), 'de', now)
    typedTime('9'.repeat(100_000))
    expect(performance.now() - start).toBeLessThan(500)
  })
})

describe('moving on the sheet', () => {
  const from = (day: string, ...rest: [string, 'days' | 'months' | 'years', boolean?]) => {
    const to = moveOnSheet(parseDay(day)!, ...rest)
    return to && localDate(to)
  }

  it('goes by day, week, month and year', () => {
    expect(from('2026-12-31', 'ArrowRight', 'days')).toBe('2027-01-01')
    expect(from('2026-12-31', 'ArrowUp', 'days')).toBe('2026-12-24')
    expect(from('2026-12-31', 'Home', 'days')).toBe('2026-12-28')
    expect(from('2026-12-31', 'End', 'days')).toBe('2027-01-03')
    expect(from('2026-12-31', 'PageUp', 'days')).toBe('2026-11-30')
    expect(from('2024-02-29', 'PageDown', 'days', true)).toBe('2025-02-28')
    expect(from('2026-12-31', 'x', 'days')).toBeNull()
  })

  it('goes by three on the sheets of months and years', () => {
    expect(from('2026-12-31', 'ArrowUp', 'months')).toBe('2026-09-30')
    expect(from('2026-12-31', 'ArrowDown', 'years')).toBe('2029-12-31')
    expect(from('2026-12-31', 'PageDown', 'years')).toBe('2038-12-31')
  })

  it('stays in the month it goes to', () => {
    expect(localDate(addMonths(new Date(2026, 0, 31), 1))).toBe('2026-02-28')
  })
})
