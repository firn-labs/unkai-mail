import { describe, expect, test } from 'vitest'
import type { LinkVerdict } from './api'
import { summarizeLinkVerdicts, urlhausErrorCode } from './linkSafety'

const verdicts = (...list: string[]) =>
  list.map((verdict) => ({ verdict: verdict as LinkVerdict['verdict'] }))

describe('summarizeLinkVerdicts', () => {
  test('is null when nothing was checked', () => {
    expect(summarizeLinkVerdicts([])).toBeNull()
    expect(summarizeLinkVerdicts(verdicts('off', 'off'))).toBeNull()
  })

  test('reports an all-clear only when every link is safe', () => {
    expect(summarizeLinkVerdicts(verdicts('safe', 'safe'))).toEqual({
      total: 2,
      unsafe: 0,
      unknown: 0,
    })
  })

  test('counts unknown links separately from unsafe ones', () => {
    expect(summarizeLinkVerdicts(verdicts('safe', 'unknown', 'unsafe'))).toEqual({
      total: 3,
      unsafe: 1,
      unknown: 1,
    })
  })

  test('treats an unrecognised verdict as unknown, never as safe', () => {
    expect(summarizeLinkVerdicts(verdicts('safe', 'caution'))?.unknown).toBe(1)
  })
})

describe('urlhausErrorCode', () => {
  test('passes known codes through', () => {
    expect(urlhausErrorCode('key_rejected')).toBe('key_rejected')
  })

  test('maps everything else to unexpected', () => {
    for (const e of ['nope', null, undefined, { Network: 'x' }, new Error('x')]) {
      expect(urlhausErrorCode(e)).toBe('unexpected')
    }
  })
})
