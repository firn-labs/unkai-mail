/**
 * Which calendar a new event starts with.  Every way to a new event asks
 * here, so that the default calendar from the settings counts everywhere.
 */

import * as api from './api'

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
