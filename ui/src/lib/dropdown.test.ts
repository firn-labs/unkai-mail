import { describe, expect, it } from 'vitest'
import { placeDropdown, typeaheadMatch } from './dropdown'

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
