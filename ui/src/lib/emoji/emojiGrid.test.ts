import { describe, expect, it } from 'vitest'
import { columnsIn, numbersInPage } from './emojiGrid'

describe('the emojis in the page', () => {
  const grid = { count: 400, columns: 8, firstRow: 0, rows: 7, at: 0 }

  it('are those in sight and a few rows around', () => {
    const top = numbersInPage(grid)
    expect([top[0], top.at(-1), top.length]).toEqual([0, 71, 72])
    const middle = numbersInPage({ ...grid, firstRow: 20, at: 160 })
    expect([middle[0], middle.at(-1), middle.length]).toEqual([144, 231, 88])
    expect(numbersInPage({ ...grid, firstRow: 43, at: 399 }).at(-1)).toBe(399)
    expect(numbersInPage({ ...grid, count: 3 })).toEqual([0, 1, 2])
  })

  it('always have the one of the keyboard, in order', () => {
    const below = numbersInPage({ ...grid, firstRow: 20, at: 5 })
    expect(below.slice(0, 2)).toEqual([5, 144])
    const above = numbersInPage({ ...grid, at: 300 })
    expect(above.slice(-2)).toEqual([71, 300])
  })

  it('stay in the list if it got shorter', () => {
    expect(numbersInPage({ ...grid, count: 2, firstRow: 30, at: 1 })).toEqual([1])
    expect(numbersInPage({ ...grid, count: 2, at: 90 })).toEqual([0, 1])
  })

  it('wait for the size', () => {
    expect(numbersInPage({ ...grid, columns: columnsIn(0) })).toEqual([])
    expect(columnsIn(304)).toBe(8)
  })
})
