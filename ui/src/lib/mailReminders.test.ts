import { beforeEach, describe, expect, it, vi } from 'vitest'

const setMessageReminders = vi.hoisted(() => vi.fn())
vi.mock('./api', () => ({ mail: { setMessageReminders } }))

import { reminderState, setReminders, type ReminderRow } from './mailReminders'

const row = (uid: number, reminder_at: number | null = null, folder = 'INBOX'): ReminderRow => ({
  account_id: 'work',
  folder,
  uid,
  reminder_at,
})
const times = (rows: ReminderRow[]) => rows.map((r) => r.reminder_at)

beforeEach(() => {
  setMessageReminders.mockReset().mockResolvedValue([])
  vi.spyOn(console, 'warn').mockImplementation(() => {})
})

describe('setReminders', () => {
  it('saves all mails with one request', async () => {
    const rows = [row(1), row(2, 50), row(1, null, 'Archive')]
    expect(await setReminders(rows, 100)).toEqual({ saved: true, problem: '' })
    expect(times(rows)).toEqual([100, 100, 100])
    expect(setMessageReminders).toHaveBeenCalledTimes(1)
    expect(setMessageReminders).toHaveBeenCalledWith({
      mails: [
        { accountId: 'work', folder: 'INBOX', uid: 1 },
        { accountId: 'work', folder: 'INBOX', uid: 2 },
        { accountId: 'work', folder: 'Archive', uid: 1 },
      ],
      remindAt: 100,
    })
  })

  it('puts every mail back if nothing was saved', async () => {
    setMessageReminders.mockRejectedValue({ Other: 'locked' })
    const rows = [row(1), row(2, 50)]
    const { saved, problem } = await setReminders(rows, null)
    expect(saved).toBe(false)
    expect(problem).not.toBe('')
    expect(times(rows)).toEqual([null, 50])
  })

  it('names the mails that are gone, and only puts those back', async () => {
    setMessageReminders.mockResolvedValue([{ accountId: 'work', folder: 'INBOX', uid: 1 }])
    const rows = [row(1, 50), row(2), row(1, null, 'Archive')]
    const { saved, problem } = await setReminders(rows, 100)
    expect(saved).toBe(true)
    expect(problem).toContain('1')
    expect(times(rows)).toEqual([50, 100, 100])
  })

  it('leaves a newer change alone', async () => {
    const rows = [row(1, 50)]
    setMessageReminders.mockImplementation(async () => {
      rows[0].reminder_at = 200
      throw new Error('locked')
    })
    await setReminders(rows, 100)
    expect(times(rows)).toEqual([200])
  })
})

describe('reminderState', () => {
  it('tells one time for all from some that are set', () => {
    expect(reminderState([row(1), row(2)]).set).toBe(0)
    const same = reminderState([row(1, 100), row(2, 100)])
    const some = reminderState([row(1, 100), row(2)])
    const mixed = reminderState([row(1, 100), row(2, 200)])
    expect([same.set, some.set, mixed.set]).toEqual([2, 1, 2])
    expect(some.text).toContain('1 of 2')
    expect(mixed.text).toContain('2 of 2')
    expect(same.text).not.toContain('of 2')
  })
})
