import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const api = vi.hoisted(() => ({
  system: {
    getNotificationIconPath: vi.fn(async () => ''),
    sendNativeNotification: vi.fn(async (_: object) => true),
    openUrl: vi.fn(async () => {}),
  },
  platform: {
    notificationsPermissionGranted: vi.fn(async () => true),
    requestNotificationsPermission: vi.fn(async () => 'granted'),
    showNotification: vi.fn(),
  },
  calendar: { dismissEventReminder: vi.fn(async () => {}) },
}))
const openReminder = vi.hoisted(() => vi.fn(async () => {}))
vi.mock('./api', () => api)
vi.mock('./reminderPopupWindow', () => ({ openReminderInStandaloneWindow: openReminder }))
import { DesktopNotifications } from './notifications'

const prefs = {
  notifications_enabled: true,
  meeting_reminders_enabled: true,
  calendar_reminders_enabled: true,
  auto_open_meetings: false,
}
const mail = { account_id: 'a', folder: 'INBOX', uid: 1, from: 'Ada', subject: 'Hi' }
const event = {
  eventId: 'e',
  key: 'k',
  summary: 'Call',
  start: '2026-01-01T10:00:00Z',
  end: '2026-01-01T11:00:00Z',
  location: null,
  attendees: [],
  meetingUrl: 'https://meet.example',
  minutesBefore: 0,
}
const toasts = api.system.sendNativeNotification

async function started(changed: Partial<typeof prefs> = {}) {
  const notifications = new DesktopNotifications(() => ({ ...prefs, ...changed }))
  await notifications.start(() => true)
  return notifications
}

beforeEach(() => {
  vi.useFakeTimers()
  vi.clearAllMocks()
})
afterEach(() => vi.useRealTimers())

describe('permission', () => {
  it('is not asked for during the setup', async () => {
    api.platform.notificationsPermissionGranted.mockResolvedValueOnce(false)
    const notifications = new DesktopNotifications(() => null)
    await notifications.start(() => false)
    expect(api.platform.requestNotificationsPermission).not.toHaveBeenCalled()
    expect(notifications.granted).toBe(false)
  })
})

describe('new mail', () => {
  it('opens the mail on a click', async () => {
    ;(await started()).newMail(mail)
    expect(toasts).toHaveBeenCalledWith({
      title: 'Ada',
      body: 'Hi',
      accountId: 'a',
      folder: 'INBOX',
      uid: 1,
    })
  })

  it('sums up what comes after the third at once', async () => {
    const notifications = await started()
    for (let i = 0; i < 6; i++) notifications.newMail(mail)
    expect(toasts).toHaveBeenCalledTimes(3)
    vi.advanceTimersByTime(1000)
    expect(toasts).toHaveBeenCalledTimes(4)
  })

  it('is silent if the user turned it off, unlike a reminder', async () => {
    const notifications = await started({ notifications_enabled: false })
    notifications.newMail(mail)
    expect(toasts).not.toHaveBeenCalled()
    notifications.messageReminder({ ...mail, accountId: 'a' })
    expect(toasts).toHaveBeenCalledTimes(1)
  })
})

describe('event reminder', () => {
  it('shows the popup', async () => {
    ;(await started()).eventReminder(event)
    expect(openReminder).toHaveBeenCalledWith(event)
    expect(api.system.openUrl).not.toHaveBeenCalled()
  })

  it('only opens the meeting itself if the user wants that', async () => {
    ;(await started({ auto_open_meetings: true })).eventReminder(event)
    expect(api.system.openUrl).toHaveBeenCalledWith({ url: event.meetingUrl })
    expect(openReminder).not.toHaveBeenCalled()
  })

  it('has a setting for meetings and one for the rest', async () => {
    const notifications = await started({ meeting_reminders_enabled: false })
    notifications.eventReminder(event)
    expect(openReminder).not.toHaveBeenCalled()
    notifications.eventReminder({ ...event, meetingUrl: null })
    expect(openReminder).toHaveBeenCalledTimes(1)
  })
})
