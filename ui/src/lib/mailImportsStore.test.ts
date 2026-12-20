import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { MailImportJob, MailImportReport } from './api'

const listMailImports = vi.hoisted(() => vi.fn<() => Promise<MailImportJob[]>>())
vi.mock('./api', () => ({ archives: { listMailImports } }))

import { canResume, hasProblem, mailImportsStore, percentDone } from './mailImportsStore.svelte'

const base = { fileName: 'old.pst', accountId: null, cancelled: false }
const progress = (importId: string, done: number) => ({
  importId,
  stage: 'read' as const,
  folder: 'Inbox',
  done,
  total: 200,
})
const running = (importId: string): MailImportJob => ({
  ...base,
  importId,
  state: 'running',
  progress: progress(importId, 0),
})
const done = (report: Partial<MailImportReport> = {}): MailImportJob => ({
  ...base,
  importId: 'a',
  state: 'done',
  report: {
    archive: null,
    upload: null,
    contacts: null,
    events: null,
    tasks: null,
    notes: null,
    imported: 1,
    skipped: 0,
    failed: 0,
    missingAttachments: 0,
    ...report,
  },
})

describe('mailImportsStore', () => {
  beforeEach(() => mailImportsStore.reset())

  it('keeps the newest answer when an older one arrives late', async () => {
    let answerOld = (_: MailImportJob[]) => {}
    listMailImports.mockReturnValueOnce(new Promise((resolve) => (answerOld = resolve)))
    listMailImports.mockResolvedValueOnce([done()])
    const old = mailImportsStore.load()
    const recent = mailImportsStore.load()
    answerOld([running('a')])
    await old
    expect(mailImportsStore.list[0].state).toBe('done')
    await recent
    expect(mailImportsStore.list[0].state).toBe('done')
  })

  it('reports the end of an import exactly once', async () => {
    const ended = vi.fn()
    mailImportsStore.onEnded = ended
    listMailImports.mockResolvedValueOnce([running('a')])
    await mailImportsStore.load()
    listMailImports.mockResolvedValue([done()])
    await Promise.all([mailImportsStore.load(), mailImportsStore.load()])
    await mailImportsStore.load()
    expect(ended).toHaveBeenCalledTimes(1)
  })

  it('drops answers that belong to the previous profile', async () => {
    listMailImports.mockResolvedValueOnce([running('a')])
    const load = mailImportsStore.load()
    mailImportsStore.reset()
    await load
    expect(mailImportsStore.list).toEqual([])
  })

  it('applies progress only to an import that runs', async () => {
    listMailImports.mockResolvedValueOnce([running('a'), { ...done(), importId: 'b' }])
    await mailImportsStore.load()
    mailImportsStore.applyProgress(progress('a', 50))
    mailImportsStore.applyProgress(progress('b', 50))
    mailImportsStore.applyProgress(progress('gone', 50))
    expect(mailImportsStore.list.map(percentDone)).toEqual([25, 0])
    expect(mailImportsStore.list[1].state).toBe('done')
  })

  it('knows when something is missing', () => {
    const upload = { uploaded: 1, alreadyThere: 0, refused: 0, error: null, complete: true }
    expect(hasProblem(done({ upload }))).toBe(false)
    expect(hasProblem(done({ upload: { ...upload, complete: false } }))).toBe(true)
    expect(hasProblem(done({ upload: { ...upload, refused: 1 } }))).toBe(true)
    expect(hasProblem(done({ failed: 1 }))).toBe(true)
    expect(hasProblem(running('a'))).toBe(false)

    const early = done({ upload: { ...upload, complete: false } })
    expect(canResume(early)).toBe(true)
    expect(canResume({ ...early, cancelled: true })).toBe(false)
    expect(canResume(done({ upload }))).toBe(false)
    for (const part of ['contacts', 'events', 'tasks', 'notes']) {
      expect(canResume(done({ upload, [part]: { ...upload, complete: false } }))).toBe(true)
    }
    expect(hasProblem(done({ events: { ...upload, refused: 1 } }))).toBe(true)
    expect(canResume(done())).toBe(false)
  })
})
