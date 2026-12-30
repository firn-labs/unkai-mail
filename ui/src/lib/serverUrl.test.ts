import { describe, expect, it } from 'vitest'
import { serverHostPort, serverOrigin } from './serverUrl'

describe('serverUrl', () => {
  it('reduces what was typed to the server', () => {
    expect(serverOrigin(' jmap.example.com ')).toBe('https://jmap.example.com')
    expect(serverOrigin('https://jmap.example.com/jmap/session?x')).toBe('https://jmap.example.com')
    expect(serverOrigin('jmap.example.com:8443/')).toBe('https://jmap.example.com:8443')
    expect(serverOrigin('https://me:secret@example.com')).toBe('https://example.com')
  })

  it('refuses what is no server', () => {
    for (const bad of ['', '  ', 'https://', 'a b', 'ftp://example.com']) {
      expect(serverOrigin(bad), bad).toBeNull()
      expect(serverHostPort(bad), bad).toBeNull()
    }
  })

  it('knows the port', () => {
    expect(serverHostPort('example.com')).toEqual({ host: 'example.com', port: 443 })
    expect(serverHostPort('https://example.com:8443/x')).toEqual({ host: 'example.com', port: 8443 })
  })
})
