import { describe, expect, it } from 'vitest'
import { mergeEnvelopes, reconcileEnvelopes, type MergeableEnvelope } from './envelopeMerge'

/** Envelope on account `a`; `day` picks a distinct date (higher = newer). */
function env(uid: number, day: number, extra: Partial<MergeableEnvelope> = {}): MergeableEnvelope {
  const dd = String(day).padStart(2, '0')
  return { account_id: 'a', uid, date: `2026-12-${dd}T10:00:00Z`, ...extra }
}

const uids = (list: MergeableEnvelope[]) => list.map((e) => e.uid)

describe('mergeEnvelopes', () => {
  it('adds and replaces but never removes', () => {
    const out = mergeEnvelopes([env(1, 1), env(2, 2)], [env(3, 3)])
    expect(uids(out)).toEqual([3, 2, 1])
  })
})

describe('reconcileEnvelopes', () => {
  it('drops a row expunged from a short (whole-folder) batch', () => {
    // Cached at startup: 3 messages. Server now has only 1 and 3.
    const out = reconcileEnvelopes([env(1, 1), env(2, 2), env(3, 3)], [env(1, 1), env(3, 3)], 50)
    expect(uids(out)).toEqual([3, 1])
  })

  it('adds new mail and drops expunged mail in the same pass', () => {
    const out = reconcileEnvelopes([env(1, 1), env(2, 2)], [env(1, 1), env(4, 4)], 50)
    expect(uids(out)).toEqual([4, 1])
  })

  it('keeps rows older than a full batch (paginated pages)', () => {
    // limit 2: fresh covers days 5..6, row from day 1 was loaded by scrolling.
    const out = reconcileEnvelopes([env(1, 1), env(5, 5), env(6, 6)], [env(5, 5), env(6, 6)], 2)
    expect(uids(out)).toEqual([6, 5, 1])
  })

  it('drops a row inside a full batch window that the batch no longer has', () => {
    // limit 2: window reaches back to day 4; the day-5 row is gone.
    const out = reconcileEnvelopes([env(5, 5), env(6, 6)], [env(4, 4), env(6, 6)], 2)
    expect(uids(out)).toEqual([6, 4])
  })

  it('keeps rows sharing the cutoff date, which the LIMIT may have cut', () => {
    const tie = env(7, 4)
    const out = reconcileEnvelopes([tie, env(6, 6)], [env(4, 4), env(6, 6)], 2)
    expect(uids(out)).toContain(7)
  })

  it('drops a vanished pinned row once the batch reaches unpinned rows', () => {
    const out = reconcileEnvelopes(
      [env(9, 1, { is_pinned: true }), env(6, 6)],
      [env(5, 5), env(6, 6)],
      2,
    )
    expect(uids(out)).toEqual([6, 5])
  })

  it('proves nothing gone when a full batch is all pinned', () => {
    const out = reconcileEnvelopes(
      [env(1, 1), env(9, 9, { is_pinned: true })],
      [env(7, 7, { is_pinned: true }), env(8, 8, { is_pinned: true })],
      2,
    )
    expect(uids(out)).toEqual([9, 8, 7, 1])
  })

  it('takes fresh flags over the existing copy', () => {
    const out = reconcileEnvelopes([env(1, 1, { is_pinned: false })], [env(1, 1, { is_pinned: true })], 50)
    expect(out[0].is_pinned).toBe(true)
  })

  it('treats the same uid on different accounts as different rows', () => {
    const other = { ...env(1, 1), account_id: 'b' }
    const out = reconcileEnvelopes([other], [env(1, 1)], 50)
    // Short batch covers everything, and b:1 is not in it.
    expect(out).toEqual([env(1, 1)])
  })
})
