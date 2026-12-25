import { afterEach, expect, test, vi } from 'vitest'
import { ThumbCache } from './thumbCache'

afterEach(() => vi.restoreAllMocks())

test('the one not used for longest goes first and is revoked', () => {
  const revoke = vi.spyOn(URL, 'revokeObjectURL').mockImplementation(() => {})
  const cache = new ThumbCache(100)
  cache.put('a', 'blob:a', 40)
  cache.put('b', 'blob:b', 40)
  cache.get('a')
  cache.put('c', 'data:c', 40)
  expect([cache.get('a'), cache.get('b'), cache.get('c')]).toEqual(['blob:a', undefined, 'data:c'])
  expect(revoke.mock.calls).toEqual([['blob:b']])
})

test('a replaced entry counts once, a huge one stays', () => {
  const revoke = vi.spyOn(URL, 'revokeObjectURL').mockImplementation(() => {})
  const cache = new ThumbCache(100)
  cache.put('a', 'blob:1', 60)
  cache.put('a', 'blob:2', 60)
  expect(revoke.mock.calls).toEqual([['blob:1']])
  cache.put('b', 'blob:3', 500)
  expect([cache.get('a'), cache.get('b')]).toEqual([undefined, 'blob:3'])
})

test('bytes are a key too', () => {
  const cache = new ThumbCache(1)
  const bytes = new Uint8Array(3)
  cache.put(bytes, 'data:x', 5)
  expect(cache.get(bytes)).toBe('data:x')
  expect(cache.get(new Uint8Array(3))).toBeUndefined()
})
