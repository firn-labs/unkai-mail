import { beforeEach, expect, it, vi } from 'vitest'

const downloadNextcloudFile = vi.hoisted(() => vi.fn())
vi.mock('./api', () => ({ nextcloud: { downloadNextcloudFile } }))
import { NextcloudDownloads } from './nextcloudDownloads.svelte'

const entries = [{ path: '/a/one.pdf', content_type: 'application/pdf' }]

beforeEach(() => {
  downloadNextcloudFile.mockReset()
  downloadNextcloudFile.mockResolvedValue(new Uint8Array([1]))
})

it('also downloads files of a folder that is not open', async () => {
  const downloads = new NextcloudDownloads()
  const files = await downloads.run('nc', ['/a/one.pdf', '/b/two.txt'], entries)
  expect(files.map((f) => [f.filename, f.content_type])).toEqual([
    ['one.pdf', 'application/pdf'],
    ['two.txt', 'application/octet-stream'],
  ])
  expect(downloads.busy).toBe(false)
  expect(downloads.visible).toBe(false)
})

it('keeps showing which file failed', async () => {
  downloadNextcloudFile.mockImplementation(async ({ path }: { path: string }) => {
    if (path === '/b') throw new Error('gone')
    return new Uint8Array()
  })
  const downloads = new NextcloudDownloads()
  await expect(downloads.run('nc', ['/a', '/b'], [])).rejects.toThrow('gone')
  expect(downloads.files.get('/b')).toMatchObject({ kind: 'failed' })
  expect(downloads.visible).toBe(true)
})
