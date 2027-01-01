import { expect, it, vi } from 'vitest'

const settings = vi.hoisted(() => ({ get: vi.fn() }))
vi.mock('./api', () => ({ settings: { getAppSettings: settings.get } }))
import { pickStartCalendar, startCalendar } from './newEventCalendar'

const calendars = [
  { id: 'holidays', read_only: true },
  { id: 'muted', muted: true },
  { id: 'private' },
  { id: 'work' },
]

it('starts with the default calendar', () => {
  expect(pickStartCalendar(calendars, 'work')).toBe('work')
  expect(pickStartCalendar(calendars, 'muted')).toBe('muted')
})

it('takes another one if the default is missing, gone or read-only', () => {
  for (const preferred of [null, undefined, 'gone', 'holidays']) {
    expect(pickStartCalendar(calendars, preferred)).toBe('private')
  }
  expect(pickStartCalendar(calendars.slice(0, 2), null)).toBe('muted')
  expect(pickStartCalendar(calendars.slice(0, 1), 'holidays')).toBe('')
})

it('asks the settings, and does without them if they fail', async () => {
  settings.get.mockResolvedValueOnce({ default_calendar_id: 'work' })
  expect(await startCalendar(calendars)).toBe('work')
  settings.get.mockRejectedValueOnce(new Error('unreadable'))
  expect(await startCalendar(calendars)).toBe('private')
})
