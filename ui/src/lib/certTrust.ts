/**
 * The step from "the server showed us these certificates" to "the user
 * trusts them", shared by every prompt that offers it.
 */

import type { ProbedCert, TrustedCert } from './api'

/** Whether `message` is about a certificate that isn't trusted. A guess:
 *  the wording comes from rustls or the system. */
export function looksLikeCertError(message: string): boolean {
  return /certificate|cert |unknownissuer|untrustedissuer|badcertificate|tls handshake/i.test(message)
}

/**
 * Everything the servers presented, ready to be stored on an account.
 *
 * The issuers are included on purpose: if the user's own CA renews a
 * certificate for the same name, no new prompt is needed.
 */
export function toTrustedCerts(probed: ProbedCert[]): TrustedCert[] {
  const added_at = Math.floor(Date.now() / 1000)
  return probed.flatMap(({ host, chain }) =>
    chain.map(({ der, sha256 }) => ({ der, sha256, host, added_at })),
  )
}

/** `known` plus the certificates in `added` that it doesn't contain yet. */
export function mergeTrustedCerts(
  known: TrustedCert[] | null | undefined,
  added: TrustedCert[],
): TrustedCert[] {
  const merged = new Map((known ?? []).map((cert) => [cert.sha256, cert]))
  for (const cert of added) if (!merged.has(cert.sha256)) merged.set(cert.sha256, cert)
  return [...merged.values()]
}
