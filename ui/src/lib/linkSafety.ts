/**
 * Pure rules of the URLhaus link check (#165): what a set of per-link
 * verdicts lets us claim about a message, and which message a refresh
 * error maps to.
 */

import type { LinkVerdict, UrlhausErrorCode } from './api'

export interface LinkSafetySummary {
  /** Links with a verdict, `'off'` excluded. */
  total: number
  unsafe: number
  /** Links that couldn't be checked: not listed, but the local list
   *  is missing or too old for that to mean anything. */
  unknown: number
}

/** `null` while nothing was checked (check off, still pending, or no
 *  checkable links). */
export function summarizeLinkVerdicts(
  verdicts: Pick<LinkVerdict, 'verdict'>[],
): LinkSafetySummary | null {
  const checked = verdicts.filter((v) => v.verdict !== 'off')
  if (checked.length === 0) return null
  // Count "not known to be safe or unsafe" rather than `'unknown'`, so
  // a verdict this build doesn't know can never read as an all-clear.
  const unsafe = checked.filter((v) => v.verdict === 'unsafe').length
  const safe = checked.filter((v) => v.verdict === 'safe').length
  return { total: checked.length, unsafe, unknown: checked.length - unsafe - safe }
}

const ERROR_CODES: readonly UrlhausErrorCode[] = [
  'no_key',
  'invalid_key',
  'key_rejected',
  'offline',
  'server_error',
  'bad_data',
  'keychain',
  'storage',
]

/** Narrow a rejected link-check command to its error code.  Anything
 *  unexpected (an IPC failure, say) becomes `'unexpected'`. */
export function urlhausErrorCode(e: unknown): UrlhausErrorCode | 'unexpected' {
  return ERROR_CODES.find((code) => code === e) ?? 'unexpected'
}
