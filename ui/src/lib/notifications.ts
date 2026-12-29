/**
 * The desktop notifications of the shell: new mail, reminders and results.
 * Showing them is up to the frontend, so there is one place that asks for
 * the permission and one that words them.
 */

import { m } from '../paraglide/messages'
import * as api from './api'
import { openReminderInStandaloneWindow, type EventReminderPayload } from './reminderPopupWindow'
import { formatAttendees, formatLeadTime, formatReminderClock } from './reminderText'

/** The mail that a click on the notification opens (#415). */
export interface ToastMail {
  accountId: string
  folder: string
  uid: number
}

/** The `new-mail` event. */
export interface NewMail {
  account_id: string
  folder: string
  uid: number
  from: string
  subject: string
}

/** The `message-reminder` event (#415). */
export interface MessageReminder extends ToastMail {
  from: string
  subject: string
}

interface Prefs {
  notifications_enabled: boolean
  /** Events with a meeting link (#203). */
  meeting_reminders_enabled: boolean
  /** All other events. */
  calendar_reminders_enabled: boolean
  /** Open the link of a meeting that starts now, without the popup. */
  auto_open_meetings: boolean
}

/** So many new mails in this time get their own notification.  More of them
 *  come after a long time offline, and get one together. */
const BURST_SIZE = 3
const BURST_MS = 2000
const SUMMARY_DELAY_MS = 600

export class DesktopNotifications {
  /** The system allows them. */
  granted = false
  /** So that the app's icon is shown and not a placeholder. */
  #icon = ''
  #burst: number[] = []
  #summary: ReturnType<typeof setTimeout> | null = null
  #prefs: () => Prefs | null

  constructor(prefs: () => Prefs | null) {
    this.#prefs = prefs
  }

  /** Allowed, and not turned off in the settings. */
  get wanted(): boolean {
    return this.granted && (this.#prefs()?.notifications_enabled ?? true)
  }

  async start(mayAsk: () => boolean) {
    await Promise.all([this.#loadIcon(), this.#loadPermission(mayAsk)])
  }

  stop() {
    if (this.#summary) clearTimeout(this.#summary)
    this.#summary = null
  }

  async #loadIcon() {
    try {
      this.#icon = await api.system.getNotificationIconPath()
    } catch (e) {
      console.warn('get_notification_icon_path failed', e)
    }
  }

  async #loadPermission(mayAsk: () => boolean) {
    try {
      this.granted = await api.platform.notificationsPermissionGranted()
      if (this.granted || !mayAsk()) return
      this.granted = (await api.platform.requestNotificationsPermission()) === 'granted'
    } catch (e) {
      console.warn('notification permission failed', e)
    }
  }

  async toast(title: string, body: string, mail?: ToastMail) {
    try {
      // Linux and Windows: a click opens the mail, and Linux keeps it in
      // the notification center.  `false` on macOS, where the plugin has
      // to do it, without the click.
      if (await api.system.sendNativeNotification({ title, body, ...mail })) return
    } catch (e) {
      console.warn('send_native_notification failed, falling back to plugin', e)
    }
    try {
      api.platform.showNotification({ title, body, ...(this.#icon ? { icon: this.#icon } : {}) })
    } catch (e) {
      console.warn('sendNotification failed', e)
    }
  }

  /** The result of something the user did.  Without notifications it is an
   *  alert, so that they know in any case. */
  tell(title: string, body: string, alertText: string) {
    if (this.granted) void this.toast(title, body)
    else alert(alertText)
  }

  newMail(mail: NewMail) {
    if (!this.wanted) return
    const now = Date.now()
    this.#burst = this.#burst.filter((t) => now - t < BURST_MS)
    this.#burst.push(now)

    const count = this.#burst.length
    if (count <= BURST_SIZE) {
      void this.toast(mail.from || m.mail_new(), mail.subject || m.mail_no_subject(), {
        accountId: mail.account_id,
        folder: mail.folder,
        uid: mail.uid,
      })
      return
    }
    if (this.#summary) clearTimeout(this.#summary)
    this.#summary = setTimeout(() => {
      void this.toast('Unkai Mail', m.mail_new_count({ count }))
      this.#summary = null
    }, SUMMARY_DELAY_MS)
  }

  /** Not subject to `wanted`: that setting is about new mail, and the user
   *  asked for this reminder. */
  messageReminder({ accountId, folder, uid, from, subject }: MessageReminder) {
    void this.toast(
      m.mail_reminder_toast_title({ subject: subject || m.mail_no_subject() }),
      from,
      { accountId, folder, uid },
    )
  }

  /** A notification and the popup with the actions (#123, #203). */
  eventReminder(event: EventReminderPayload) {
    // The backend checks this too, but the settings can change between its
    // scan and this event.
    const prefs = this.#prefs()
    const allowed = event.meetingUrl
      ? prefs?.meeting_reminders_enabled
      : prefs?.calendar_reminders_enabled
    if (!(allowed ?? true)) return

    if (this.wanted) {
      const lead = formatLeadTime(event.minutesBefore)
      const lines: string[] = [m.reminder_starts_at({ time: formatReminderClock(event.start) })]
      if (event.location) lines.push(`📍 ${event.location}`)
      if (event.attendees.length > 0) lines.push(`👥 ${formatAttendees(event.attendees)}`)
      void this.toast(`📅 ${event.summary || m.reminder_untitled()} — ${lead}`, lines.join('\n'))
    }

    if (event.meetingUrl && event.minutesBefore <= 1 && prefs?.auto_open_meetings) {
      void api.system
        .openUrl({ url: event.meetingUrl })
        .catch((e) => console.warn('open_url for event reminder failed', e))
      void api.calendar.dismissEventReminder({ key: event.key }).catch(() => {})
      return
    }

    // Its own window, as the shell can be hidden in the tray.
    void openReminderInStandaloneWindow(event).catch((e) =>
      console.warn('openReminderInStandaloneWindow failed', e),
    )
  }
}
