import { expect, it, vi } from 'vitest'

const locale = vi.hoisted(() => ({ now: 'en' }))
vi.mock('../paraglide/runtime', () => ({ getLocale: () => locale.now }))
import { formatRelative } from './relativeTime'

const now = Date.UTC(2026, 0, 20, 12)
const ago = (seconds: number) => formatRelative(now / 1000 - seconds, now)

it('counts in the largest unit that fits', () => {
  locale.now = 'en'
  expect(ago(5)).toBe('now')
  expect(ago(-30)).toBe('now')
  expect(ago(5 * 60)).toBe('5 min. ago')
  expect(ago(3 * 3600)).toBe('3 hr. ago')
  expect(ago(2 * 86400)).toBe('2 days ago')
  expect(ago(30 * 86400)).toContain('2025')
  expect(formatRelative(0, now)).toBe('')
})

it('speaks the language of the app', () => {
  locale.now = 'de'
  expect(ago(5 * 60)).toBe('vor 5 Min.')
})
