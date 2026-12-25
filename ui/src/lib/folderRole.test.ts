import { describe, expect, it } from 'vitest'
import { folderGlyph, folderRoles, roleRank } from './folderRole'

const folder = (name: string, attributes: string[] = [], delimiter = '/') => ({
  name,
  attributes,
  delimiter,
})

describe('folderRoles', () => {
  it('goes by the attributes of the server', () => {
    const roles = folderRoles([folder('INBOX'), folder('Bozze', ['\\Drafts']), folder('Drafts')])
    expect(roles.get('Bozze')).toBe('drafts')
    expect(roles.has('Drafts')).toBe(false)
  })
  it('falls back to usual names', () => {
    const roles = folderRoles([
      folder('Papierkorb'),
      folder('INBOX.Sent', [], '.'),
      folder('[Gmail]/Drafts'),
    ])
    expect([...roles]).toEqual([
      ['[Gmail]/Drafts', 'drafts'],
      ['INBOX.Sent', 'sent'],
      ['Papierkorb', 'trash'],
    ])
  })
  it('needs the whole name', () => {
    const own = ['Presentations', 'Projects/Archive', 'Binders', 'My drafts'].map((n) => folder(n))
    expect(folderRoles(own).size).toBe(0)
  })
  it('gives a name to one folder only', () => {
    expect(folderRoles([folder('Trash'), folder('Deleted Items')]).size).toBe(1)
  })
})

it('sorts the Inbox first and the trash last', () => {
  expect(roleRank('inbox')).toBeLessThan(roleRank('sent'))
  expect(roleRank('junk')).toBeLessThan(roleRank('trash'))
})

describe('folderGlyph', () => {
  const account = {
    folder_icons: [{ keyword: 'bank', icon: '🏦' }],
    folder_icon_overrides: { INBOX: '📮' },
  }
  it('prefers the pick of the user, then the role, then the rules', () => {
    expect(folderGlyph('INBOX', 'inbox', account)).toEqual({ kind: 'emoji', value: '📮' })
    expect(folderGlyph('Banksent', 'sent', account)).toEqual({ kind: 'icon', name: 'sent' })
    expect(folderGlyph('My bank', undefined, account)).toEqual({ kind: 'emoji', value: '🏦' })
    expect(folderGlyph('Other', undefined, account)).toEqual({ kind: 'icon', name: 'files' })
  })
})
