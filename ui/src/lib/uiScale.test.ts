import { describe, expect, it } from 'vitest'
import css from '../design/components.css?raw'
import { narrowSteps } from './uiScale'

describe('narrowSteps', () => {
  it('counts the width that is left at the scale', () => {
    expect(narrowSteps(1700, 1)).toBe('')
    expect(narrowSteps(1400, 1)).toBe('1640')
    expect(narrowSteps(1400, 1.4)).toBe('1640 1330 1120')
    expect(narrowSteps(1400, 0.7)).toBe('')
    expect(narrowSteps(600, 1)).toBe('1640 1330 1120 900 820 700')
  })

  it('includes the width itself, like max-width', () => {
    expect(narrowSteps(900, 1)).toBe('1640 1330 1120 900')
    expect(narrowSteps(901, 1)).toBe('1640 1330 1120')
  })

  it('knows every width the blocks use', () => {
    const used = new Set([...css.matchAll(/data-narrow(?:-bar)?~='(\d+)'/g)].map((found) => found[1]))
    expect([...used].sort()).toEqual(narrowSteps(1, 1).split(' ').sort())
    expect(css).not.toMatch(/@media \((max|min)-width/)
  })
})
