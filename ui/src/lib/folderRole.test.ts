import { describe, expect, it } from 'vitest'
import { folderGlyph, folderRoles, roleRank, titledFolders } from './folderRole'
import { displayFolderName, UNIFIED_TRASH_FOLDER } from './unifiedFolders'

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

describe('the name on screen', () => {
  const name = (folders: ReturnType<typeof folder>[], shown: string) => {
    const { delimiter } = folders.find((f) => f.name === shown)!
    return displayFolderName(shown, titledFolders(folderRoles(folders)).get(shown), delimiter)
  }

  it('is the role for a standard folder, whatever the server calls it', () => {
    const folders = [folder('INBOX'), folder('Papierkorb'), folder('INBOX.Bozze', ['\\Drafts'], '.')]
    expect(folders.map((f) => name(folders, f.name))).toEqual(['Inbox', 'Trash', 'Drafts'])
    expect(displayFolderName(UNIFIED_TRASH_FOLDER)).toBe('Trash')
  })
  it("leaves the user's own folders alone, also with a name like a role", () => {
    const folders = [folder('Entwürfe', ['\\Drafts']), folder('Drafts'), folder('Projects/Archiv'), folder('A.B', [], '.')]
    expect(folders.map((f) => name(folders, f.name))).toEqual(['Drafts', 'Drafts', 'Archiv', 'B'])
    expect(titledFolders(folderRoles(folders)).has('Drafts')).toBe(false)
  })
  it('tells two folders with the same role apart', () => {
    const folders = [folder('Sent Messages', ['\\Sent']), folder('Sent', ['\\Sent'])]
    expect(folders.map((f) => name(folders, f.name))).toEqual(['Sent Messages', 'Sent'])
  })
})
