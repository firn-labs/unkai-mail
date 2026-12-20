import { describe, expect, it } from 'vitest'
import type { MailFileFolder } from './api'
import {
  archiveNameFromPath,
  firstArchiveFolder,
  importFolderRows,
  isArchive,
  toggleFolder,
} from './archives'

const folder = (
  id: number,
  parent: number | null,
  kind: MailFileFolder['kind'] = 'mail',
): MailFileFolder => ({ id, parent, name: `F${id}`, kind, itemCount: 1 })

/** 1 ─ 2 ─ 3, then tasks 4 ─ contacts 5, and tasks 6 alone. */
const tree = [
  folder(1, null),
  folder(2, 1),
  folder(3, 2),
  folder(4, null, 'task'),
  folder(5, 4, 'contact'),
  folder(6, null, 'task'),
]

describe('archives', () => {
  it('recognises archive ids', () => {
    expect(isArchive('archive-1234')).toBe(true)
    expect(isArchive('1234')).toBe(false)
    expect(isArchive(null)).toBe(false)
  })

  it('names an archive after the file', () => {
    expect(archiveNameFromPath('C:\\Mail\\Old mail 2019.pst')).toBe('Old mail 2019')
    expect(archiveNameFromPath('/home/me/v1.2.pst')).toBe('v1.2')
    expect(archiveNameFromPath('/home/me/.pst')).toBe('.pst')
  })

  it('opens the inbox first', () => {
    const a = { name: 'A', attributes: [] }
    const inbox = { name: 'Posteingang', attributes: ['\\Inbox'] }
    expect(firstArchiveFolder([a, inbox])).toBe('Posteingang')
    expect(firstArchiveFolder([a])).toBe('A')
    expect(firstArchiveFolder([])).toBeNull()
  })

  it('lists what can be imported and the parents it needs', () => {
    const rows = importFolderRows(tree)
    expect(rows.map((r) => [r.folder.id, r.depth])).toEqual([
      [1, 0],
      [2, 1],
      [3, 2],
      [4, 0],
      [5, 1],
    ])
  })

  it('ticks a whole branch, but only what can be imported', () => {
    expect([...toggleFolder(tree, new Set(), 4, true)]).toEqual([5])
    const without2 = toggleFolder(tree, new Set([1, 2, 3, 5]), 2, false)
    expect([...without2]).toEqual([1, 5])
  })
})
