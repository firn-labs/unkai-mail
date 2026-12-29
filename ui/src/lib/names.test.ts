import { describe, expect, it } from 'vitest'
import { basename, initials } from './names'

describe('initials', () => {
  it('takes the first and the last name', () => {
    expect(initials('Ada Lovelace')).toBe('AL')
    expect(initials('  ada  king   lovelace ')).toBe('AL')
    expect(initials('ada')).toBe('A')
    expect(initials('  ')).toBe('?')
  })

  it('keeps an emoji whole', () => {
    expect(initials('🦊 Fox')).toBe('🦊F')
  })
})

describe('basename', () => {
  it('works for files, folders and the root', () => {
    expect(basename('/Documents/a.pdf')).toBe('a.pdf')
    expect(basename('/Documents/Photos/')).toBe('Photos')
    expect(basename('/')).toBe('/')
  })
})
