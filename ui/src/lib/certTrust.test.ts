import { describe, expect, it } from 'vitest'
import { looksLikeCertError, mergeTrustedCerts, toTrustedCerts } from './certTrust'

const probed = (host: string, ...names: string[]) => ({
  host,
  chain: names.map((sha256) => ({ der: [1], sha256 })),
})

describe('certTrust', () => {
  it('recognises a certificate that is not trusted', () => {
    expect(looksLikeCertError('error sending request: invalid peer certificate: UnknownIssuer')).toBe(true)
    expect(looksLikeCertError('JMAP authentication failed')).toBe(false)
  })

  it('keeps the host of every certificate', () => {
    const certs = toTrustedCerts([probed('imap', 'a', 'ca'), probed('smtp', 'b')])
    expect(certs.map((c) => [c.host, c.sha256])).toEqual([['imap', 'a'], ['imap', 'ca'], ['smtp', 'b']])
  })

  it('stores a certificate once', () => {
    const known = toTrustedCerts([probed('imap', 'a', 'ca')])
    const added = toTrustedCerts([probed('smtp', 'b', 'ca')])
    expect(mergeTrustedCerts(known, added).map((c) => c.sha256)).toEqual(['a', 'ca', 'b'])
    expect(mergeTrustedCerts(null, added)).toHaveLength(2)
  })
})
