/**
 * What the event editor starts with for a meeting that comes from a mail
 * ("Respond with meeting") or from an `.ics` file (#254).
 *
 * A problem is shown to the user right here, and the result is `null` then.
 */

import { m } from '../paraglide/messages'
import * as api from './api'
import { formatError } from './errors'
import { bareAddress } from './fromHeader'
import type { ReplyableMail } from './mailAnswers'
import { wasEncrypted } from './mailDraft'
import { htmlToText } from './mailHtml'
import { firstNextcloudId } from './mailToNextcloud'
import type { CalendarSummaryPopout } from './standaloneEventEditorWindow'

export interface MeetingDraft {
  calendars: CalendarSummaryPopout[]
  draft: {
    calendarId: string
    start: Date
    end: Date
    summary: string
    description?: string
    location?: string
    url?: string
    requiredAttendees: string[]
    optionalAttendees: string[]
    chairAttendees?: string[]
    createTalkRoom: boolean
  }
  /** The mail that gets an answer once the event is saved (#195). */
  replyTo?: ReplyableMail
}

/** The calendars a new event can go to, and the one to start with. */
async function meetingCalendars(): Promise<{
  calendars: CalendarSummaryPopout[]
  calendarId: string
} | null> {
  const ncId = await firstNextcloudId()
  if (!ncId) return null
  let calendars: CalendarSummaryPopout[]
  try {
    calendars = (await api.calendar.getCachedCalendars({ ncId })).filter(
      (c) => !c.hidden && !c.read_only,
    )
  } catch (e) {
    alert(m.mail_to_event_calendars_failed({ error: formatError(e) }))
    return null
  }
  if (calendars.length === 0) {
    alert(m.mail_to_event_no_calendars())
    return null
  }
  const preferred = await api.settings
    .getAppSettings()
    .then((s) => s.default_calendar_id)
    .catch(() => null)
  const start = calendars.find((c) => c.id === preferred) ?? calendars[0]
  return { calendars, calendarId: start.id }
}

function meetingSubject(subject: string): string {
  const s = subject.trim()
  // i18n-ignore: the attendees read it, not the user
  if (!s) return 'Re: Meeting'
  if (/^(re|aw|sv)\s*:/i.test(s)) return s
  // i18n-ignore: the prefix that every mail program understands
  return `Re: ${s}`
}

/** 11:07 → 11:30, 11:30 → 12:00. */
export function nextHalfHour(d: Date): Date {
  const out = new Date(d)
  out.setSeconds(0, 0)
  out.setMinutes(out.getMinutes() < 30 ? 30 : 60)
  return out
}

/** The mail as plain text, so that everyone invited sees what the meeting
 *  is about (#362).  Nothing for an encrypted mail: the calendar server
 *  stores the event readable and sends it to everyone. */
export function meetingHistory(mail: ReplyableMail): string | undefined {
  if (wasEncrypted(mail)) return undefined
  const text = (mail.body_text ?? '').trim()
  const body = text || (mail.body_html ? htmlToText(mail.body_html).trim() : '')
  if (!body) return undefined

  // Room for the agenda above it.
  const lines = ['', '', m.event_editor_history_header()]
  lines.push(`${m.event_editor_history_from()} ${mail.from}`)
  if (mail.to.length) lines.push(`${m.event_editor_history_to()} ${mail.to.join(', ')}`)
  if (mail.cc.length) lines.push(`${m.event_editor_history_cc()} ${mail.cc.join(', ')}`)
  lines.push(`${m.event_editor_history_sent()} ${new Date(mail.date).toLocaleString()}`)
  if (mail.subject) lines.push(`${m.event_editor_history_subject()} ${mail.subject}`)
  lines.push('', body)
  return lines.join('\n')
}

/** From and To have to come, Cc can.  Everyone is in there once, and not
 *  the user, who is the organizer.  `self` is in lower case. */
export function meetingAttendees(
  mail: Pick<ReplyableMail, 'from' | 'to' | 'cc'>,
  self: string,
): { required: string[]; optional: string[] } {
  const seen = new Set([self])
  const isNew = (piece: string) => {
    const address = bareAddress(piece)?.toLowerCase()
    if (!address || seen.has(address)) return false
    seen.add(address)
    return true
  }
  const required = [mail.from, ...mail.to].filter(isNew)
  return { required, optional: mail.cc.filter(isNew) }
}

export async function meetingFromMail(
  mail: ReplyableMail,
  self: string,
): Promise<MeetingDraft | null> {
  try {
    const targets = await meetingCalendars()
    if (!targets) return null
    const { required, optional } = meetingAttendees(mail, self)
    const start = nextHalfHour(new Date())
    const description = meetingHistory(mail)
    return {
      calendars: targets.calendars,
      draft: {
        calendarId: targets.calendarId,
        start,
        end: new Date(start.getTime() + 30 * 60 * 1000),
        summary: meetingSubject(mail.subject),
        ...(description ? { description } : {}),
        requiredAttendees: required,
        optionalAttendees: optional,
        createTalkRoom: true,
      },
      replyTo: mail,
    }
  } catch (e) {
    alert(m.mail_to_event_failed({ error: formatError(e) }))
    return null
  }
}

/** A meeting with one person, from their contact card. */
export async function meetingWithPerson(person: string): Promise<MeetingDraft | null> {
  const targets = await meetingCalendars()
  if (!targets) return null
  const start = nextHalfHour(new Date())
  return {
    calendars: targets.calendars,
    draft: {
      calendarId: targets.calendarId,
      start,
      end: new Date(start.getTime() + 60 * 60 * 1000),
      summary: '',
      requiredAttendees: [person],
      optionalAttendees: [],
      createTalkRoom: false,
    },
  }
}

interface IcsAttendee {
  email: string
  common_name?: string | null
  role?: string | null
}

/** What is used of an event in an `.ics` file. */
interface IcsEvent {
  summary: string
  description?: string | null
  start: string
  end: string
  location?: string | null
  url?: string | null
  attendees?: IcsAttendee[]
}

/** The attendees of a file by their role, without the user. */
export function attendeesByRole(attendees: IcsAttendee[], self: string) {
  const required: string[] = []
  const optional: string[] = []
  const chair: string[] = []
  for (const a of attendees) {
    const email = (a.email || '').replace(/^mailto:/i, '').trim()
    if (!email || email.toLowerCase() === self.toLowerCase()) continue
    const piece = a.common_name ? `"${a.common_name}" <${email}>` : email
    const role = (a.role || 'REQ-PARTICIPANT').toUpperCase()
    if (role === 'OPT-PARTICIPANT') optional.push(piece)
    else if (role === 'CHAIR') chair.push(piece)
    else required.push(piece)
  }
  return { required, optional, chair }
}

/** The first event of the file.  Files that people share rarely have more. */
export async function meetingFromIcsFile(
  path: string,
  self: string,
): Promise<MeetingDraft | null> {
  let events: IcsEvent[]
  try {
    events = await api.calendar.parseIcsFile({ path })
  } catch (e) {
    alert(m.calendar_file_parse_failed({ error: formatError(e) }))
    return null
  }
  const event = events[0]
  if (!event) {
    alert(m.calendar_file_empty())
    return null
  }
  const targets = await meetingCalendars()
  if (!targets) return null

  const { required, optional, chair } = attendeesByRole(event.attendees ?? [], self)
  return {
    calendars: targets.calendars,
    draft: {
      calendarId: targets.calendarId,
      start: new Date(event.start),
      end: new Date(event.end),
      summary: event.summary || '',
      description: event.description ?? undefined,
      location: event.location ?? undefined,
      url: event.url ?? undefined,
      requiredAttendees: required,
      optionalAttendees: optional,
      chairAttendees: chair,
      // The file may have the link of its own meeting.
      createTalkRoom: false,
    },
  }
}
