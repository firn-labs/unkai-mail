import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { OpenDraft } from './openDraft.svelte'

beforeEach(() => vi.useFakeTimers())
afterEach(() => vi.useRealTimers())

function open(save = vi.fn(async (_changes: object, etag: string) => `${etag}+`)) {
  const onconflict = vi.fn(async (): Promise<string | null> => 'newer')
  const draft = new OpenDraft({ title: 'a', text: 'b' }, 'e', { save, onconflict })
  return { draft, save, onconflict }
}

it('does not save an item that was only opened', async () => {
  const { draft, save } = open()
  draft.touch()
  await vi.runAllTimersAsync()
  await draft.flush()
  expect(save).not.toHaveBeenCalled()
})

it('waits for a pause and sends only the changes', async () => {
  const { draft, save } = open()
  draft.values.text = 'b1'
  draft.touch()
  draft.values.text = 'b12'
  draft.touch()
  await vi.advanceTimersByTimeAsync(800)
  expect(save.mock.calls).toEqual([[{ text: 'b12' }, 'e']])
})

it('saves the rest at once when closed', async () => {
  const { draft, save } = open()
  draft.values.title = 'x'
  draft.touch()
  expect(await draft.flush()).toBe(true)
  await vi.runAllTimersAsync()
  expect(save).toHaveBeenCalledTimes(1)
})

it('saves one after the other with the etag of the last', async () => {
  const { draft, save } = open()
  draft.values.title = 'x'
  let answer = (_etag: string) => {}
  save.mockImplementationOnce(() => new Promise<string>((resolve) => (answer = resolve)))
  const first = draft.flush()
  await vi.advanceTimersByTimeAsync(0)
  draft.values.text = 'y'
  const second = draft.flush()
  await vi.advanceTimersByTimeAsync(0)
  expect(save).toHaveBeenCalledTimes(1)
  answer('e1')
  await Promise.all([first, second])
  expect(save).toHaveBeenLastCalledWith({ text: 'y' }, 'e1')
})

it('keeps failed changes for the next save', async () => {
  const { draft, save } = open()
  save.mockRejectedValueOnce({ Network: 'offline' })
  draft.values.title = 'x'
  expect(await draft.flush()).toBe(false)
  expect(draft.status).toBe('error')
  expect(await draft.flush()).toBe(true)
  expect(save).toHaveBeenLastCalledWith({ title: 'x' }, 'e')
})

it('asks before it saves over the change of someone else', async () => {
  const { draft, save, onconflict } = open()
  save.mockRejectedValue({ EtagMismatch: 'note' })
  save.mockRejectedValueOnce({ EtagMismatch: 'note' })
  onconflict.mockResolvedValueOnce(null)
  draft.values.title = 'x'
  expect(await draft.flush()).toBe(true)
  expect(draft.values.title).toBe('a')

  save.mockReset()
  save.mockRejectedValueOnce({ EtagMismatch: 'note' }).mockResolvedValueOnce('last')
  draft.values.title = 'y'
  expect(await draft.flush()).toBe(true)
  expect(save).toHaveBeenLastCalledWith({ title: 'y' }, 'newer')
})

it('takes a newer version only while nothing is unsaved', () => {
  const { draft } = open()
  draft.refresh({ title: 'c', text: 'd' }, 'f')
  expect(draft.values.title).toBe('c')
  draft.values.title = 'mine'
  draft.refresh({ title: 'e', text: 'f' }, 'g')
  expect(draft.values.title).toBe('mine')
})

it('saves the text before another change of the same item', async () => {
  const { draft, save } = open()
  draft.values.text = 'b1'
  draft.touch()
  const write = vi.fn(async (etag: string) => `${etag}!`)
  expect(await draft.change(write)).toBe(true)
  expect(write).toHaveBeenCalledWith('e+')
  draft.values.text = 'b2'
  await draft.flush()
  expect(save).toHaveBeenLastCalledWith({ text: 'b2' }, 'e+!')
})

it('leaves the item alone when the text could not be saved', async () => {
  const { draft, save } = open()
  save.mockRejectedValueOnce(new Error('offline'))
  draft.values.text = 'b1'
  const write = vi.fn(async (etag: string) => etag)
  expect(await draft.change(write)).toBe(false)
  expect(write).not.toHaveBeenCalled()
  expect(draft.dirty).toBe(true)
})
