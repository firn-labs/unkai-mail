/**
 * Which calendar a new event starts with.  Every way to a new event asks
 * here, so that the default calendar from the settings counts everywhere.
 */

import { m } from '../paraglide/messages'
import * as api from './api'
import { formatError } from './errors'
import { isNextcloudSource } from './ncSources'
import type { CalendarSummaryPopout } from './standaloneEventEditorWindow'

interface Choice {
  id: string
  muted?: boolean
  read_only?: boolean
}

/** The default calendar if events can be written to it, also while it is
 *  muted.  Otherwise the first one that is shown, then any writable one.
 *  Empty if there is none. */
export function pickStartCalendar(calendars: Choice[], preferred: string | null | undefined): string {
  const writable = calendars.filter((c) => !c.read_only)
  const start =
    writable.find((c) => c.id === preferred) ?? writable.find((c) => !c.muted) ?? writable[0]
  return start?.id ?? ''
}

/** The same with the default from the settings.  If they can't be read, the
 *  event starts without it. */
export async function startCalendar(calendars: Choice[]): Promise<string> {
  const preferred = await api.settings
    .getAppSettings()
    .then((s) => s.default_calendar_id)
    .catch(() => null)
  return pickStartCalendar(calendars, preferred)
}

export interface NewEventTargets {
  calendars: CalendarSummaryPopout[]
  calendarId: string
}

/** The calendars of all Nextcloud accounts that a meeting can go to, and the
 *  one to start with.  Other sources are left out: a meeting needs a Talk
 *  room and a server that sends the invitations.  Fails with a text for the
 *  user. */
export async function newEventTargets(): Promise<NewEventTargets> {
  let accounts: { id: string }[]
  try {
    accounts = (await api.nextcloud.getNextcloudAccounts()).filter(isNextcloudSource)
  } catch (e) {
    throw new Error(m.mail_to_nextcloud_accounts_failed({ error: formatError(e) }))
  }
  if (accounts.length === 0) throw new Error(m.mail_to_nextcloud_no_account())

  let calendars: CalendarSummaryPopout[]
  try {
    const lists = await Promise.all(
      accounts.map((a) => api.calendar.getCachedCalendars({ ncId: a.id })),
    )
    calendars = lists.flat().filter((c) => !c.hidden && !c.read_only)
  } catch (e) {
    throw new Error(m.mail_to_event_calendars_failed({ error: formatError(e) }))
  }
  if (calendars.length === 0) throw new Error(m.mail_to_event_no_calendars())
  return { calendars, calendarId: await startCalendar(calendars) }
}
