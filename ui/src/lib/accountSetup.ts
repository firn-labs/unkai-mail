/**
 * What the setup wizard has to do when the user leaves the step with the
 * mail servers.  The account can exist already, because every step has a
 * way back.
 */

import { serverOrigin } from './serverUrl'

/** What was entered, without the password. */
export interface SetupEntry {
  displayName: string
  personName: string
  email: string
  imapHost: string
  imapPort: number
  smtpHost: string
  smtpPort: number
  useJmap: boolean
  jmapUrl: string
}

export type SetupSave =
  /** Nothing changed. */
  | 'nothing'
  /** Only names or the outgoing server, which no login test covers. */
  | 'details'
  /** Test the login and save it. */
  | 'login'
  /** Another mailbox.  It gets an account of its own, so that mail that
   *  was fetched from the first one doesn't stay in it. */
  | 'mailbox'

const same = (a: unknown[], b: unknown[]) => a.every((value, i) => value === b[i])

/** Which mailbox the account reads. */
function mailbox(e: SetupEntry): unknown[] {
  const server = e.useJmap ? serverOrigin(e.jmapUrl) : e.imapHost.trim().toLowerCase()
  return [e.email.trim().toLowerCase(), e.useJmap, server]
}

/** `saved` is null until the account exists. */
export function setupSave(
  saved: SetupEntry | null,
  now: SetupEntry,
  passwordTyped: boolean,
): SetupSave {
  if (!saved || !same(mailbox(saved), mailbox(now))) return 'mailbox'
  if (passwordTyped || (!now.useJmap && saved.imapPort !== now.imapPort)) return 'login'
  const keys = Object.keys(now) as (keyof SetupEntry)[]
  return keys.every((key) => saved[key] === now[key]) ? 'nothing' : 'details'
}
