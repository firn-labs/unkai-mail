import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { ExternalOpens } from './externalOpens'

beforeEach(() => vi.useFakeTimers())
afterEach(() => vi.useRealTimers())

it('opens what comes both ways only once', async () => {
  const fetch = vi.fn().mockResolvedValue([])
  fetch.mockResolvedValueOnce(['a', 'b'])
  const opens = new ExternalOpens(fetch)
  expect(await opens.take('a')).toEqual(['a', 'b'])
  expect(await opens.take('b')).toEqual([])
})

it('opens the same one again later', async () => {
  const opens = new ExternalOpens(async () => [])
  expect(await opens.take('a')).toEqual(['a'])
  vi.advanceTimersByTime(3001)
  expect(await opens.take('a')).toEqual(['a'])
})

it('does not lose the one from the event if fetching fails', async () => {
  vi.spyOn(console, 'warn').mockImplementation(() => {})
  const opens = new ExternalOpens(async () => {
    throw new Error('no')
  })
  expect(await opens.take('a')).toEqual(['a'])
})
