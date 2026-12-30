/**
 * The meeting link of an event, for the "Join" buttons of the calendar and
 * the day horizon.
 */

interface MayHaveMeeting {
  url?: string | null
  location?: string | null
  description?: string | null
}

function firstUrl(text: string | null | undefined): string | null {
  if (!text) return null
  for (const token of text.split(/\s+/)) {
    const url = token.replace(/^[<("'.,;]+/, '').replace(/[>)"'.,;]+$/, '')
    if (url.startsWith('http://') || url.startsWith('https://')) return url
  }
  return null
}

/** The first `http(s)://…` in `URL`, `LOCATION` or `DESCRIPTION`, like
 *  `extract_meeting_url` in the backend.  There is no list of conferencing
 *  services, because it would be out of date soon. */
export function meetingUrl(event: MayHaveMeeting): string | null {
  return firstUrl(event.url) ?? firstUrl(event.location) ?? firstUrl(event.description)
}
