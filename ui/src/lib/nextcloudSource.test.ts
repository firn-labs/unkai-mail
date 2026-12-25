import { afterEach, beforeEach, expect, it, vi } from 'vitest'

const getNextcloudAccounts = vi.hoisted(() => vi.fn())
vi.mock('./api', () => ({ nextcloud: { getNextcloudAccounts } }))
import { NextcloudSource } from './nextcloudSource.svelte'

const options = () => ({
  everyMs: 1000,
  clear: vi.fn(),
  refresh: vi.fn(async () => {}),
  onerror: vi.fn(),
})

beforeEach(() => {
  vi.useFakeTimers()
  getNextcloudAccounts.mockResolvedValue([
    { id: 'dav', kind: 'dav' },
    { id: 'a', kind: 'nextcloud' },
    { id: 'b' },
  ])
})
afterEach(() => vi.useRealTimers())

it('shows the first Nextcloud and keeps asking', async () => {
  const o = options()
  const source = new NextcloudSource(o)
  await source.start()
  expect(source.accountId).toBe('a')
  expect(source.accounts.map((a) => a.id)).toEqual(['a', 'b'])
  vi.advanceTimersByTime(2000)
  expect(o.refresh.mock.calls).toEqual([[false], [true], [true]])
  source.close()
})

it('starts nothing when closed while the accounts load', async () => {
  const o = options()
  const source = new NextcloudSource(o)
  const started = source.start()
  source.close()
  await started
  vi.advanceTimersByTime(5000)
  expect(o.refresh).not.toHaveBeenCalled()
})

it('knows an answer for another account', async () => {
  const source = new NextcloudSource(options())
  await source.start()
  const current = source.watch()
  expect(current()).toBe(true)
  await source.select('b')
  expect(current()).toBe(false)
  source.close()
})

it('knows a list older than the last change', async () => {
  const source = new NextcloudSource(options())
  await source.start()
  const [account, list] = [source.watch(), source.watchList()]
  source.wrote()
  expect(account()).toBe(true)
  expect(list()).toBe(false)
  source.close()
})

it('reports accounts that cannot be loaded', async () => {
  getNextcloudAccounts.mockRejectedValue('locked')
  const o = options()
  await new NextcloudSource(o).start()
  expect(o.onerror).toHaveBeenCalledWith('locked')
})
