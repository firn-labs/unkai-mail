import { describe, expect, it } from 'vitest'
import { placeDropdown, placePanel, typeaheadMatch } from './dropdown'

const viewport = { width: 1000, height: 800 }
const at = (left: number, top: number, width = 200) => ({ left, top, bottom: top + 30, width })

describe('placeDropdown', () => {
  it('opens below the button, at least as wide', () => {
    const p = placeDropdown(at(100, 100), viewport)
    expect(p).toMatchObject({ left: 100, top: 134, minWidth: 200, maxHeight: 288 })
    expect(p.bottom).toBeUndefined()
  })

  it('opens upwards near the bottom edge', () => {
    const p = placeDropdown(at(100, 740), viewport)
    expect(p.top).toBeUndefined()
    expect(p.bottom).toBe(64)
  })

  it('never leaves a tiny window', () => {
    const small = { width: 300, height: 220 }
    const p = placeDropdown(at(20, 120, 180), small)
    expect(p.maxHeight).toBeLessThanOrEqual(120)
    expect(p.left + p.maxWidth).toBeLessThanOrEqual(small.width)
  })

  it('does not run past the right edge with long labels', () => {
    const p = placeDropdown(at(850, 100, 140), viewport)
    expect(p.left + p.maxWidth).toBeLessThanOrEqual(viewport.width)
    expect(p.minWidth).toBe(140)
  })
})

describe('typeaheadMatch', () => {
  const labels = ['Home', 'Work', 'Holidays', 'Über uns']

  it('cycles through options with a repeated letter', () => {
    expect(typeaheadMatch(labels, 'h', 0)).toBe(2)
    expect(typeaheadMatch(labels, 'hh', 2)).toBe(0)
  })

  it('narrows down with several letters and ignores case', () => {
    expect(typeaheadMatch(labels, 'HOL', 0)).toBe(2)
    expect(typeaheadMatch(labels, 'ü', 0)).toBe(3)
  })

  it('reports no match', () => {
    expect(typeaheadMatch(labels, 'x', 0)).toBe(-1)
    expect(typeaheadMatch([], 'a', 0)).toBe(-1)
  })
})

describe('placePanel', () => {
  const window = { width: 1000, height: 800 }
  const panel = { width: 280, height: 320 }
  const at = (left: number, top: number, viewport = window) =>
    placePanel({ left, top, bottom: top + 36 }, panel, viewport)

  it('goes below the field, or above it near the lower edge', () => {
    expect(at(100, 100)).toEqual({ left: 100, top: 140 })
    expect(at(100, 700)).toEqual({ left: 100, top: 376 })
  })

  it('stays inside the window', () => {
    expect(at(900, 100).left).toBe(712)
    expect(at(-50, 100).left).toBe(8)
    expect(at(100, 200, { width: 1000, height: 420 }).top).toBe(92)
    expect(at(100, 100, { width: 200, height: 200 })).toEqual({ left: 8, top: 8 })
  })
})
