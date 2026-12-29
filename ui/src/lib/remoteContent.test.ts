import { describe, expect, test } from 'vitest'
import { cssLoadsRemote, isRemoteAddress, showsRemoteContent } from './remoteContent'

describe('isRemoteAddress', () => {
  test('only what is in the mail itself is local', () => {
    for (const url of ['data:image/png;base64,AA', ' CID:logo@example', 'blob:x', '#clip', '']) {
      expect(isRemoteAddress(url)).toBe(false)
    }
    for (const url of ['https://example.com/a.png', '//example.com/a.png', 'HTTP:/x', 'a.png', 'da\tta:x', 'database.png']) {
      expect(isRemoteAddress(url)).toBe(true)
    }
  })
})

describe('cssLoadsRemote', () => {
  test('plain formatting is fine', () => {
    for (const css of [
      'color: red; font-family: "Curly Sans"',
      'background: linear-gradient(red, rgba(0, 0, 0, 0.5))',
      'width: calc(100% - 2px); color: var(--x)',
      'background: url(data:image/png;base64,AA==)',
      'background: url( "data:image/svg+xml,<svg fill=\'red\'/>" ) no-repeat',
      'clip-path: url(#clip)',
    ]) {
      expect(cssLoadsRemote(css), css).toBe(false)
    }
  })

  test('every way to load a file is found', () => {
    for (const css of [
      'background: url(https://example.com/a)',
      'background: URL( "//example.com/a" )',
      'background: url(data:image/png;base64,AA==), url(https://example.com/a)',
      'background: url("data:x" url("https://example.com/a")',
      'background: u\\72l(https://example.com/a)',
      'background: -webkit-image-set("https://example.com/a" 1x)',
      'background: image("https://example.com/a")',
      'background: src("https://example.com/a")',
      '--x: url(https://example.com/a)',
    ]) {
      expect(cssLoadsRemote(css), css).toBe(true)
    }
  })

  test('huge hostile input is handled quickly', () => {
    const start = performance.now()
    for (const part of ['url(', 'url("data:', "url('data:", 'url(data:', 'url( ', ' ', '\\']) {
      cssLoadsRemote(part.repeat(20_000))
      cssLoadsRemote('url(' + part.repeat(20_000))
    }
    expect(performance.now() - start).toBeLessThan(1000)
  })
})

describe('showsRemoteContent', () => {
  test('an encrypted mail needs a valid signature', () => {
    const unasked = (mail: Parameters<typeof showsRemoteContent>[0]) =>
      showsRemoteContent(mail, { asked: false, allowed: true })
    expect(unasked({})).toBe(true)
    expect(unasked({ protection: 'signed', signature_status: 'invalid' })).toBe(true)
    expect(unasked({ protection: 'encrypted' })).toBe(false)
    for (const [status, allowed] of [['valid', true], ['signer-mismatch', false], [null, false]] as const) {
      expect(unasked({ protection: 'signed-and-encrypted', signature_status: status })).toBe(allowed)
    }
  })

  test('the user decides', () => {
    expect(showsRemoteContent({}, { asked: false, allowed: false })).toBe(false)
    expect(showsRemoteContent({ protection: 'encrypted' }, { asked: true, allowed: false })).toBe(true)
  })
})
