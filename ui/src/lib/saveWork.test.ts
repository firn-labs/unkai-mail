import { afterEach, beforeEach, expect, test, vi } from 'vitest'

const answers: string[] = []
vi.mock('./api', () => ({
  system: {
    answerFarewell: async ({ answer }: { answer: string }) => void answers.push(answer),
  },
}))

import { answerFarewell, onSaveWork, saveWork } from './saveWork'

let remove: (() => void)[] = []
const confirmMock = vi.fn(() => true)

beforeEach(() => {
  answers.length = 0
  vi.stubGlobal('confirm', confirmMock)
})
afterEach(() => {
  remove.forEach((r) => r())
  remove = []
  confirmMock.mockReset()
  vi.useRealTimers()
})

test('leaves without a question when everything is saved', async () => {
  remove = [onSaveWork(async () => true)]
  await answerFarewell()
  expect(answers).toEqual(['saving', 'leave'])
  expect(confirmMock).not.toHaveBeenCalled()
})

test('the user decides when a save failed', async () => {
  remove = [
    onSaveWork(async () => true),
    onSaveWork(async () => {
      throw new Error('offline')
    }),
  ]
  confirmMock.mockReturnValueOnce(false)
  await answerFarewell()
  expect(answers).toEqual(['saving', 'asking', 'stay'])
})

test('does not wait forever', async () => {
  vi.useFakeTimers()
  remove = [onSaveWork(() => new Promise(() => {}))]
  const saved = saveWork()
  await vi.advanceTimersByTimeAsync(5000)
  expect(await saved).toBe(false)
})

test('a removed job is not asked', async () => {
  onSaveWork(async () => false)()
  expect(await saveWork()).toBe(true)
})
