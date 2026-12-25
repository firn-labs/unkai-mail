import { describe, expect, test } from 'vitest'
import { followsLink, hasScheme, webAddress } from './links'

describe('webAddress', () => {
  test('all spellings of an address are the same address', () => {
    for (const href of [
      'https://example.org/',
      'HTTPS://Example.org',
      'https:/example.org',
      'https:example.org',
      'https:\\\\example.org',
      '//example.org',
      '/\\example.org',
      '\\\\example.org',
      ' https://example.org ',
      'https://exa\nmple.org',
      'https://example.org:443/',
    ]) {
      expect(webAddress(href), href).toBe('https://example.org/')
    }
    expect(webAddress('http:/example.org/a?b#c')).toBe('http://example.org/a?b#c')
  })

  test('a lookalike domain shows its real name', () => {
    expect(webAddress('https://ex\u0430mple.org/')).toBe('https://xn--exmple-4nf.org/')
  })

  test('null for everything else', () => {
    for (const href of [
      '',
      '#top',
      '/page',
      'page.html',
      '?q=1',
      'mailto:alex@example.org',
      'tel:+491234',
      'cid:logo@example.org',
      'javascript:alert(1)',
      'file:///etc/passwd',
      'https://',
      'https://unkai.invalid:99999/',
    ]) {
      expect(webAddress(href), href).toBeNull()
    }
  })
})

test('hasScheme ignores case and spaces', () => {
  expect(hasScheme(' MailTo:alex@example.org', 'mailto:')).toBe(true)
  expect(hasScheme('https://example.org/mailto:', 'mailto:')).toBe(false)
})

test('only the left and the middle button follow a link', () => {
  const event = (type: string, button: number) => ({ type, button }) as MouseEvent
  expect(followsLink(event('click', 0))).toBe(true)
  expect(followsLink(event('auxclick', 1))).toBe(true)
  expect(followsLink(event('auxclick', 2))).toBe(false)
})
