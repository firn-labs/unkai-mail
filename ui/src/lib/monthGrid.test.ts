import { describe, expect, it } from 'vitest'
import { mondayOf, monthGrid, weekNumber } from './monthGrid'

describe('monthGrid', () => {
  it('covers the month with full weeks from Monday', () => {
    const weeks = monthGrid(new Date(2027, 0, 13))
    expect(weeks).toHaveLength(5)
    expect(weeks[0][0]).toEqual(new Date(2026, 11, 28))
    expect(weeks[4][6]).toEqual(new Date(2027, 0, 31))
  })

  it('has four rows only for a February that starts on Monday', () => {
    expect(monthGrid(new Date(2027, 1, 1))).toHaveLength(4)
    expect(monthGrid(new Date(2026, 7, 1))).toHaveLength(6)
  })

  it('starts the week on Monday, also from a Sunday', () => {
    expect(mondayOf(new Date(2027, 0, 17, 23))).toEqual(new Date(2027, 0, 11))
    expect(mondayOf(new Date(2027, 0, 11))).toEqual(new Date(2027, 0, 11))
  })
})

describe('weekNumber', () => {
  it.each([
    [new Date(2027, 0, 13), 2],
    [new Date(2027, 0, 1), 53],
    [new Date(2026, 0, 1), 1],
    [new Date(2024, 11, 30), 1],
    [new Date(2026, 9, 26), 44],
  ])('%s is in week %i', (day, week) => {
    expect(weekNumber(day)).toBe(week)
  })
})
