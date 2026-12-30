import { expect, it, vi } from 'vitest'

const locale = vi.hoisted(() => ({ now: 'en' }))
vi.mock('../paraglide/runtime', () => ({ getLocale: () => locale.now }))
import { formatDistance, formatRelative } from './relativeTime'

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

it('says how far away something is', () => {
  const to = (minutes: number) => formatDistance(new Date(now + minutes * 60_000), new Date(now))
  locale.now = 'en'
  expect(to(18)).toBe('in 18 minutes')
  expect(to(0)).toBe('now')
  expect(to(-5)).toBe('5 minutes ago')
  expect(to(170)).toBe('in 3 hours')
})
