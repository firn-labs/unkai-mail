import { afterEach, describe, expect, it, vi } from 'vitest'
import { dueDate, dueFields, dueOfFields } from './taskDue'

afterEach(() => void vi.unstubAllEnvs())

const day = { due: '2026-04-20T00:00:00Z', due_is_day: true }

describe('a task due on a day', () => {
  it.each(['Europe/Berlin', 'America/New_York', 'Pacific/Auckland', 'UTC'])(
    'is due on the same day in %s',
    (tz) => {
      vi.stubEnv('TZ', tz)
      const due = dueDate(day)!
      expect([due.getMonth() + 1, due.getDate(), due.getHours()]).toEqual([4, 20, 0])
      expect(dueFields(day)).toEqual({ date: '2026-04-20', time: '' })
      // And stays the same when it is saved again.
      expect(dueOfFields(dueFields(day))).toEqual({
        dueUnix: Date.parse(day.due) / 1000,
        dueIsDay: true,
      })
    },
  )
})

describe('a task due at a time', () => {
  it('has the local time', () => {
    vi.stubEnv('TZ', 'Europe/Berlin')
    const task = { due: '2026-04-20T00:00:00Z', due_is_day: false }
    expect(dueFields(task)).toEqual({ date: '2026-04-20', time: '02:00' })
    expect(dueOfFields(dueFields(task))).toEqual({
      dueUnix: Date.parse(task.due) / 1000,
      dueIsDay: false,
    })
  })

  it('is today without a date', () => {
    const now = new Date(2026, 3, 20, 9)
    const { dueUnix } = dueOfFields({ date: '', time: '17:30' }, now)
    expect(new Date(dueUnix! * 1000)).toEqual(new Date(2026, 3, 20, 17, 30))
  })
})

it('no date and an unreadable date are no due date', () => {
  expect(dueDate({})).toBeNull()
  expect(dueDate({ due: 'soon' })).toBeNull()
  expect(dueFields({ due: null })).toEqual({ date: '', time: '' })
  expect(dueOfFields({ date: '', time: '' })).toEqual({ dueUnix: null, dueIsDay: false })
  expect(dueOfFields({ date: 'soon', time: '' })).toEqual({ dueUnix: null, dueIsDay: false })
})
