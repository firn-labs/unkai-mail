/**
 * Cursor walk behind the mail list's infinite scroll (#194, #650).
 *
 * The position in the folder is an explicit per-account UID cursor that
 * the backend returns with each page. It is deliberately not derived
 * from the rendered rows: those are sorted by date and include pinned
 * mail and backfilled conversation members, so no slice of them says
 * reliably how far down the folder has been fetched.
 *
 * The walk starts at the top of the folder rather than below the rows
 * already shown. That costs one page of known rows, but guarantees that
 * nothing the cached window left out is skipped.
 */

/** `account_id` → fetch below this UID. A missing account starts at the top. */
export type OlderCursor = Record<string, number>

export interface OlderPage<T> {
  envelopes: T[]
  next_before_uid: OlderCursor
  has_more: boolean
}

export interface OlderRows<T> {
  /** Rows the list doesn't have yet. */
  rows: T[]
  cursor: OlderCursor
  /** False once the bottom of the folder was reached. */
  hasMore: boolean
}

/**
 * Fetch pages until one brings rows the list doesn't have yet, or the
 * folder ends. Also stops when a page doesn't move the cursor (an
 * account in the unified inbox is unreachable); the caller sees that as
 * no rows with `hasMore` still true.
 */
export async function fetchNextOlderRows<T>(opts: {
  cursor: OlderCursor
  fetchPage: (cursor: OlderCursor) => Promise<OlderPage<T>>
  isNew: (row: T) => boolean
  /** Checked after each page; true abandons the walk (folder switched). */
  isStale: () => boolean
}): Promise<OlderRows<T>> {
  let cursor = opts.cursor
  while (true) {
    const page = await opts.fetchPage(cursor)
    const advanced = Object.entries(page.next_before_uid).some(([id, uid]) => cursor[id] !== uid)
    cursor = { ...cursor, ...page.next_before_uid }
    const rows = page.envelopes.filter(opts.isNew)
    if (rows.length > 0 || !page.has_more || !advanced || opts.isStale()) {
      return { rows, cursor, hasMore: page.has_more }
    }
  }
}
