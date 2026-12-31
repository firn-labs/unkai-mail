import { beforeEach, expect, test, vi } from 'vitest'

vi.mock('../paraglide/messages', () => ({ m: {} }))
vi.mock('./api', () => ({}))
import { saveWork } from './saveWork'
import { removals, UNDO_MS, type Removal } from './undo.svelte'

const mail = (uid: number) => ({ accountId: 'a', folder: 'INBOX', uid })
const removal = (uid: number, run = vi.fn(async () => {})) =>
  ({ mails: [mail(uid)], text: 'x', run, restore: vi.fn(), onfailed: vi.fn() }) satisfies Removal

beforeEach(async () => {
  vi.useFakeTimers()
  await removals.flush()
})

test('the server is asked after a few seconds', async () => {
  const r = removal(1)
  removals.start(r)
  expect(removals.hides(mail(1))).toBe(true)
  expect(r.run).not.toHaveBeenCalled()
  await vi.advanceTimersByTimeAsync(UNDO_MS)
  expect(r.run).toHaveBeenCalledOnce()
  expect(removals.waiting).toBeNull()
  expect(removals.hides(mail(1))).toBe(false)
})

test('taken back, the server never hears of it', async () => {
  const r = removal(1)
  removals.start(r)
  removals.undo()
  expect(r.restore).toHaveBeenCalledOnce()
  expect(removals.hides(mail(1))).toBe(false)
  await vi.advanceTimersByTimeAsync(UNDO_MS * 2)
  expect(r.run).not.toHaveBeenCalled()
})

test('the next removal ends the wait of the one before', async () => {
  const first = removal(1)
  const second = removal(2)
  removals.start(first)
  removals.start(second)
  await vi.advanceTimersByTimeAsync(0)
  expect(first.run).toHaveBeenCalledOnce()
  expect(second.run).not.toHaveBeenCalled()
  removals.undo()
  expect(first.restore).not.toHaveBeenCalled()
  expect(second.restore).toHaveBeenCalledOnce()
})

test('what fails comes back', async () => {
  const r = removal(1, vi.fn(async () => Promise.reject(new Error('offline'))))
  removals.start(r)
  await vi.advanceTimersByTimeAsync(UNDO_MS)
  expect(r.restore).toHaveBeenCalledOnce()
  expect(r.onfailed).toHaveBeenCalledOnce()
  expect(removals.hides(mail(1))).toBe(false)
})

test('the list hears when the mails are gone, before it may show them again', async () => {
  const r = { ...removal(1), done: vi.fn(() => expect(removals.hides(mail(1))).toBe(true)) }
  removals.start(r)
  await vi.advanceTimersByTimeAsync(UNDO_MS)
  expect(r.done).toHaveBeenCalledOnce()

  const failing = { ...removal(2, vi.fn(async () => Promise.reject(new Error('offline')))), done: vi.fn() }
  removals.start(failing)
  await vi.advanceTimersByTimeAsync(UNDO_MS)
  expect(failing.done).not.toHaveBeenCalled()
})

test('closing the window does what still waits', async () => {
  const r = removal(1)
  removals.start(r)
  expect(await saveWork()).toBe(true)
  expect(r.run).toHaveBeenCalledOnce()
})
