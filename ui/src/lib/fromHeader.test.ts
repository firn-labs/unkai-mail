import { describe, expect, test } from 'vitest'
import {
  bareAddress,
  formatAddress,
  joinAddressList,
  lastAddress,
  nameInitials,
  parseFromHeader,
  senderLabel,
  splitAddress,
  splitAddressList,
} from './fromHeader'

describe('parseFromHeader', () => {
  test('name + angle-bracketed email', () => {
    expect(parseFromHeader('Alice Smith <alice@example.org>')).toEqual({
      name: 'Alice Smith',
      email: 'alice@example.org',
    })
  })

  test('quoted display name (preserves embedded comma)', () => {
    expect(parseFromHeader('"Smith, Alice" <alice@example.org>')).toEqual({
      name: 'Smith, Alice',
      email: 'alice@example.org',
    })
  })

  test('bare email with no display name', () => {
    expect(parseFromHeader('alice@example.org')).toEqual({
      name: '',
      email: 'alice@example.org',
    })
  })

  test('empty / nullish input', () => {
    expect(parseFromHeader('')).toEqual({ name: '', email: '' })
    expect(parseFromHeader(null)).toEqual({ name: '', email: '' })
    expect(parseFromHeader(undefined)).toEqual({ name: '', email: '' })
  })

  test('display-name-only string (no @)', () => {
    expect(parseFromHeader('Mailer Daemon')).toEqual({
      name: 'Mailer Daemon',
      email: '',
    })
  })

  test('surrounding whitespace is trimmed', () => {
    expect(parseFromHeader('   Bob <bob@example.org>  ')).toEqual({
      name: 'Bob',
      email: 'bob@example.org',
    })
  })
})

describe('senderLabel', () => {
  test('prefers parsed name', () => {
    expect(senderLabel({ name: 'Alice', email: 'a@example.org' })).toBe('Alice')
  })

  test('falls back to local-part when name is missing', () => {
    expect(senderLabel({ name: '', email: 'alice@example.org' })).toBe('alice')
  })

  test('uses whole email when there is no @', () => {
    expect(senderLabel({ name: '', email: 'weird-token' })).toBe('weird-token')
  })

  test('empty parse → empty label', () => {
    expect(senderLabel({ name: '', email: '' })).toBe('')
  })
})

describe('nameInitials', () => {
  test('two-word name → first + last letter', () => {
    expect(nameInitials('Max Mustermann')).toBe('MM')
  })

  test('single word → single letter', () => {
    expect(nameInitials('Max')).toBe('M')
  })

  test('three words → first + last (skip middle)', () => {
    expect(nameInitials('Max von Mustermann')).toBe('MM')
  })

  test('comma-separated last-first name', () => {
    expect(nameInitials('Smith, Alice')).toBe('SA')
  })

  test('lowercase becomes uppercase', () => {
    expect(nameInitials('alice')).toBe('A')
  })

  test('empty / nullish → ?', () => {
    expect(nameInitials('')).toBe('?')
    expect(nameInitials(null)).toBe('?')
    expect(nameInitials(undefined)).toBe('?')
  })

  test('extra whitespace is collapsed', () => {
    expect(nameInitials('   Max   Mustermann  ')).toBe('MM')
  })

  test('accented Latin letters', () => {
    expect(nameInitials('Émilie Renaud')).toBe('ÉR')
  })

  test('non-letter punctuation in a token is skipped', () => {
    expect(nameInitials('Max Mustermann (Berlin)')).toBe('MB')
  })

  test('token with no letters is skipped, next word takes its slot', () => {
    expect(nameInitials('🎉 Alice Smith')).toBe('AS')
  })
})

describe('splitAddress', () => {
  test('the last bracket is the address, not one in the name', () => {
    expect(splitAddress('"<trusted@example.org>" <other@example.com>')).toEqual({
      name: '<trusted@example.org>',
      email: 'other@example.com',
    })
    expect(splitAddress('a < b <other@example.com>')).toEqual({
      name: 'a < b',
      email: 'other@example.com',
    })
  })

  test('escaped quotes in a quoted name', () => {
    expect(splitAddress('"Alex \\"Lex\\" Morgan" <alex@example.org>')?.name).toBe('Alex "Lex" Morgan')
  })

  test('null when there is no bracketed address at the end', () => {
    for (const raw of ['', 'alex@example.org', 'Alex <>', 'Alex <a@example.org> x', '<a@example.org', 'a>', '<a>>']) {
      expect(splitAddress(raw)).toBeNull()
    }
  })
})

test('bareAddress falls back to the whole text', () => {
  expect(bareAddress(' Alex <alex@example.org> ')).toBe('alex@example.org')
  expect(bareAddress(' alex@example.org ')).toBe('alex@example.org')
  expect(bareAddress(' ')).toBe('')
})

// A sender can put anything into the name.  With quadratic code each of
// these takes seconds, and the mail list parses every row.
test('huge hostile names are handled quickly', () => {
  const n = 200_000
  const start = performance.now()
  for (const filler of ['<', '>', ' ', '"', '<>', '< ']) {
    const name = filler.repeat(n)
    parseFromHeader(`x${name}x`)
    expect(parseFromHeader(`x${name}x <a@example.org>`).email).toBe('a@example.org')
  }
  expect(performance.now() - start).toBeLessThan(1000)
})

describe('recipient fields', () => {
  test('commas and semicolons in quotes and brackets separate nothing', () => {
    expect(
      splitAddressList('"Morgan, Alex" <alex@example.org>; b@example.org,, <c,d@example.org> , "a\\", b" <e@example.org>'),
    ).toEqual([
      '"Morgan, Alex" <alex@example.org>',
      'b@example.org',
      '<c,d@example.org>',
      '"a\\", b" <e@example.org>',
    ])
    expect(splitAddressList(' ; ')).toEqual([])
  })

  test('an open quote or bracket does not swallow the next address', () => {
    expect(splitAddressList('"Alex, b@example.org; c@example.org')).toHaveLength(3)
    expect(splitAddressList('Alex <a@example.org, b@example.org')).toHaveLength(2)
  })

  test('a name can not add a recipient', () => {
    for (const name of [
      'eve@example.com, Alex',
      'eve@example.com; Alex',
      '<eve@example.com>, Alex',
      '", eve@example.com, "',
      '\\", eve@example.com, \\"',
      'Alex\\',
      'Alex\r\nBcc: eve@example.com',
    ]) {
      const field = joinAddressList([`${name} <alex@example.org>`, 'b@example.org'])
      const pieces = splitAddressList(field)
      expect(pieces, field).toHaveLength(2)
      expect(bareAddress(pieces[0])).toBe('alex@example.org')
      expect(field).not.toMatch(/[\r\n]/)
    }
    expect(splitAddressList(joinAddressList(['a@example.org, eve@example.com']))).toHaveLength(1)
  })

  test('quotes only where needed, and only once', () => {
    expect(formatAddress('Émilie Renaud', 'e@example.org')).toBe('Émilie Renaud <e@example.org>')
    expect(formatAddress('Morgan, Alex', 'a@example.org')).toBe('"Morgan, Alex" <a@example.org>')
    expect(formatAddress('a@example.org', 'a@example.org')).toBe('a@example.org')
    expect(formatAddress(null, 'a@example.org')).toBe('a@example.org')
    const quoted = '"Alex \\"Lex\\" Morgan" <a@example.org>'
    expect(joinAddressList([quoted])).toBe(quoted)
  })

  test('lastAddress finds what is being typed', () => {
    expect(lastAddress('"Morgan, Alex" <a@example.org>, bo')).toEqual({
      prefix: '"Morgan, Alex" <a@example.org>, ',
      token: 'bo',
    })
    expect(lastAddress('bo')).toEqual({ prefix: '', token: 'bo' })
    expect(lastAddress('"Morgan, Alex" <a@example.org>')).toEqual({
      prefix: '',
      token: '"Morgan, Alex" <a@example.org>',
    })
  })

  test('huge input takes no time', () => {
    const start = performance.now()
    for (const part of ['"', '\\"', '"\\"', '<', '<"', ',', '"a,', '<a>"', ' ']) {
      const text = part.repeat(200_000)
      splitAddressList(text)
      splitAddressList(text + '"')
      splitAddressList(text + '>')
      joinAddressList([text])
    }
    expect(performance.now() - start).toBeLessThan(5_000)
  })
})
