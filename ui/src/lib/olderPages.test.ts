import { describe, expect, it } from 'vitest'
import { fetchNextOlderRows, type OlderCursor, type OlderPage } from './olderPages'

interface Row {
  account_id: string
  uid: number
}

/** A one-account folder holding UIDs 1..count, served newest-first. */
function folder(count: number, limit: number) {
  return async (cursor: OlderCursor): Promise<OlderPage<Row>> => {
    const top = Math.min(cursor.a ?? Infinity, count + 1) - 1
    const bottom = Math.max(top - limit + 1, 1)
    const envelopes: Row[] = []
    for (let uid = top; uid >= bottom; uid--) envelopes.push({ account_id: 'a', uid })
    return { envelopes, next_before_uid: { a: bottom }, has_more: bottom > 1 }
  }
}

describe('fetchNextOlderRows', () => {
  it('keeps going past the second page until the folder ends (#650)', async () => {
    // The list opens with the newest 50 of 220 messages.
    const shown = new Set(Array.from({ length: 50 }, (_, i) => 220 - i))
    let cursor: OlderCursor = {}
    const sizes: number[] = []
    let hasMore = true
    while (hasMore) {
      const next = await fetchNextOlderRows({
        cursor,
        fetchPage: folder(220, 50),
        isNew: (r) => !shown.has(r.uid),
        isStale: () => false,
      })
      next.rows.forEach((r) => shown.add(r.uid))
      sizes.push(next.rows.length)
      ;({ cursor, hasMore } = next)
    }
    expect(sizes).toEqual([50, 50, 50, 20])
    expect(shown.size).toBe(220)
  })

  it('picks up messages the opening window left out', async () => {
    // An old pinned mail (UID 3) is shown next to the newest ones; the
    // gap in between must still be fetched.
    const shown = new Set([3, 20, 19, 18])
    const next = await fetchNextOlderRows({
      cursor: {},
      fetchPage: folder(20, 5),
      isNew: (r) => !shown.has(r.uid),
      isStale: () => false,
    })
    expect(next.rows.map((r) => r.uid)).toEqual([17, 16])
  })

  it('stops instead of spinning when the cursor does not move', async () => {
    let calls = 0
    const next = await fetchNextOlderRows<Row>({
      cursor: { a: 10 },
      fetchPage: async () => {
        calls++
        return { envelopes: [], next_before_uid: { a: 10 }, has_more: true }
      },
      isNew: () => true,
      isStale: () => false,
    })
    expect(calls).toBe(1)
    expect(next).toEqual({ rows: [], cursor: { a: 10 }, hasMore: true })
  })

  it('stops after the current page when the folder was switched', async () => {
    const next = await fetchNextOlderRows({
      cursor: {},
      fetchPage: folder(200, 50),
      isNew: () => false,
      isStale: () => true,
    })
    expect(next.cursor).toEqual({ a: 151 })
  })
})
