/**
 * Merge rules for the mail list's rendered envelopes (#639).
 *
 * The mail list keeps more rows than the newest page: infinite scroll
 * appends older pages (#194) and expanding a conversation backfills
 * its members (#334). A refresh therefore can't simply replace the
 * list with the newest batch, or every older page would vanish.
 *
 * But a purely additive merge has the opposite failure: a message
 * expunged server-side (deleted or moved from another device, or by a
 * server rule) is dropped from the cache by the backend's poll
 * reconcile, yet stays on screen forever because nothing ever removes
 * it. Users then see a stale list until they click one of those
 * ghosts.
 *
 * `reconcileEnvelopes` solves both: the fresh batch is authoritative
 * for the slice of the folder it covers, and rows outside that slice
 * (older pages) are left alone.
 *
 * Both batch sources the list uses for this (`get_*cached_envelopes`
 * and `fetch_*envelopes`) return the same window from the cache:
 * pinned rows first, then unpinned rows newest-first, capped at
 * `limit` (`ORDER BY is_pinned DESC, internal_date DESC LIMIT n`).
 * The coverage rules below mirror that query.
 */

/** The subset of envelope fields the merge rules read. */
export interface MergeableEnvelope {
  account_id: string
  uid: number
  /** RFC 3339 timestamp; lexically sortable (always UTC `Z` from the backend). */
  date: string
  is_pinned?: boolean
}

function envelopeKey(e: MergeableEnvelope): string {
  return `${e.account_id}:${e.uid}`
}

function newestFirst<T extends MergeableEnvelope>(list: T[]): T[] {
  return list.sort((a, b) => b.date.localeCompare(a.date))
}

/**
 * Additive merge: every row of `incoming` is added or replaces its
 * counterpart in `existing`; nothing is removed. Right for batches
 * that are NOT a complete window of the folder, such as a
 * conversation's members fetched on expand.
 */
export function mergeEnvelopes<T extends MergeableEnvelope>(existing: T[], incoming: T[]): T[] {
  if (existing.length === 0) return incoming
  const byKey = new Map<string, T>()
  for (const e of existing) byKey.set(envelopeKey(e), e)
  for (const e of incoming) byKey.set(envelopeKey(e), e) // incoming wins
  return newestFirst(Array.from(byKey.values()))
}

/**
 * Would a row with this pin state and date have been inside the
 * window that produced `fresh`? Rows that would have been, but are
 * missing from `fresh`, no longer exist in the folder.
 */
function coveredBy<T extends MergeableEnvelope>(
  fresh: T[],
  limit: number,
): (e: MergeableEnvelope) => boolean {
  // A short batch is the whole folder: everything was in range.
  if (fresh.length < limit) return () => true

  const unpinned = fresh.filter((e) => !e.is_pinned)
  // A full batch of nothing but pinned rows: the pinned set may itself
  // have been truncated, so nothing can be proven gone.
  if (unpinned.length === 0) return () => false

  // Pinned rows sort before every unpinned row, so a full batch that
  // reaches unpinned rows has listed every pinned row. Unpinned rows
  // are covered down to the oldest one the batch reached. That exact
  // date is excluded: other rows sharing it may have been cut off by
  // the LIMIT, so they're kept rather than wrongly dropped.
  const cutoff = unpinned.reduce((min, e) => (e.date < min ? e.date : min), unpinned[0].date)
  return (e) => !!e.is_pinned || e.date > cutoff
}

/**
 * Authoritative merge for a refresh: `fresh` is the folder's current
 * newest-`limit` window (see the module doc), so any existing row that
 * falls inside that window but is absent from `fresh` was expunged and
 * is dropped. Rows older than the window (paginated pages, backfilled
 * conversation members) are kept, as are all rows of `fresh`.
 */
export function reconcileEnvelopes<T extends MergeableEnvelope>(
  existing: T[],
  fresh: T[],
  limit: number,
): T[] {
  if (existing.length === 0) return fresh
  const freshKeys = new Set(fresh.map(envelopeKey))
  const covered = coveredBy(fresh, limit)
  const kept = existing.filter((e) => freshKeys.has(envelopeKey(e)) || !covered(e))
  return mergeEnvelopes(kept, fresh)
}
