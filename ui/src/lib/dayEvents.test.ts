import { afterEach, beforeEach, expect, test, vi } from 'vitest'

const calls = vi.hoisted(() => ({ events: vi.fn(), calendars: vi.fn(), stopped: vi.fn(), subscribe: vi.fn() }))
vi.mock('./api', () => ({
  nextcloud: { getNextcloudAccounts: async () => [{ id: 'nc' }] },
  accounts: { getAccounts: async () => [{ email: 'You@Example.com' }] },
  calendar: { getCachedCalendars: calls.calendars, getCachedEvents: calls.events },
  subscribe: calls.subscribe,
}))

import { dayRange } from './calendarRange'
import { keepFresh, readEvents } from './dayEvents'

beforeEach(() => {
  vi.useFakeTimers()
  vi.stubGlobal('window', globalThis)
  calls.subscribe.mockReturnValue(calls.stopped)
})
afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
  vi.clearAllMocks()
})

test('only the asked day and the calendars on screen are read', async () => {
  calls.calendars.mockResolvedValue([
    { id: 'nc::work', color: '#123456' },
    { id: 'nc::plain', color: null },
    { id: 'nc::muted', color: '#000000', muted: true },
    { id: 'nc::hidden', color: '#000000', hidden: true },
  ])
  const event = { id: 'nc::work::uid::occ::5' }
  calls.events.mockResolvedValue([event])
  const day = dayRange(new Date(2027, 0, 13, 15))
  const found = await readEvents(day)
  expect(calls.events).toHaveBeenCalledExactlyOnceWith({
    calendarIds: ['nc::work', 'nc::plain'],
    rangeStart: day.start.toISOString(),
    rangeEnd: day.end.toISOString(),
  })
  expect(found.events).toEqual([event])
  expect(found.colorOf(found.events[0])).toBe('#123456')
  expect(found.colorOf({ ...found.events[0], id: 'nc::plain::uid' })).toBeNull()
  expect(found.own.has('you@example.com')).toBe(true)
})

test('without a calendar nothing is asked for', async () => {
  calls.calendars.mockResolvedValue([{ id: 'nc::muted', muted: true }])
  expect((await readEvents(dayRange(new Date()))).events).toEqual([])
  expect(calls.events).not.toHaveBeenCalled()
})

test('it is read again every five minutes and on events, until it stops', () => {
  const load = vi.fn()
  const stop = keepFresh(load, ['calendars-updated'])
  expect(calls.subscribe).toHaveBeenCalledExactlyOnceWith('calendars-updated', load)
  vi.advanceTimersByTime(600_000)
  expect(load).toHaveBeenCalledTimes(2)
  stop()
  vi.advanceTimersByTime(600_000)
  expect(load).toHaveBeenCalledTimes(2)
  expect(calls.stopped).toHaveBeenCalledOnce()
})
