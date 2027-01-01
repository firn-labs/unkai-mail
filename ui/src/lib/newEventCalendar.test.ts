import { beforeEach, expect, it, vi } from 'vitest'

const calls = vi.hoisted(() => ({ settings: vi.fn(), accounts: vi.fn(), calendars: vi.fn() }))
vi.mock('./api', () => ({
  settings: { getAppSettings: calls.settings },
  nextcloud: { getNextcloudAccounts: calls.accounts },
  calendar: { getCachedCalendars: calls.calendars },
}))
import { m } from '../paraglide/messages'
import { newEventTargets, pickStartCalendar, startCalendar } from './newEventCalendar'

const calendars = [
  { id: 'holidays', read_only: true },
  { id: 'muted', muted: true },
  { id: 'private' },
  { id: 'work' },
]

beforeEach(() => {
  calls.settings.mockReset().mockResolvedValue({ default_calendar_id: null })
  calls.accounts.mockReset().mockResolvedValue([{ id: 'one' }, { id: 'two' }, { id: 'dav', kind: 'dav' }])
  calls.calendars.mockReset().mockImplementation(async ({ ncId }: { ncId: string }) => [
    { id: `${ncId}::a`, nextcloud_account_id: ncId },
    { id: `${ncId}::hidden`, nextcloud_account_id: ncId, hidden: true },
    { id: `${ncId}::shared`, nextcloud_account_id: ncId, read_only: true },
  ])
})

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
  calls.settings.mockResolvedValueOnce({ default_calendar_id: 'work' })
  expect(await startCalendar(calendars)).toBe('work')
  calls.settings.mockRejectedValueOnce(new Error('unreadable'))
  expect(await startCalendar(calendars)).toBe('private')
})

it('offers the calendars of every Nextcloud account for a meeting', async () => {
  calls.settings.mockResolvedValue({ default_calendar_id: 'two::a' })
  const targets = await newEventTargets()
  expect(targets.calendars.map((c) => c.id)).toEqual(['one::a', 'two::a'])
  expect(targets.calendarId).toBe('two::a')
})

it('says why a meeting has nowhere to go', async () => {
  calls.calendars.mockResolvedValue([])
  await expect(newEventTargets()).rejects.toThrow(m.mail_to_event_no_calendars())
  calls.accounts.mockResolvedValue([{ id: 'dav', kind: 'dav' }])
  await expect(newEventTargets()).rejects.toThrow(m.mail_to_nextcloud_no_account())
})
