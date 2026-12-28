import { m } from '../paraglide/messages'

/** What an attendee answered, for display: `ACCEPTED` → "Accepted". */
export function partstatLabel(partstat: string | null | undefined): string {
  switch ((partstat ?? '').toUpperCase()) {
    case 'ACCEPTED':
      return m.partstat_accepted()
    case 'TENTATIVE':
      return m.partstat_tentative()
    case 'DECLINED':
      return m.partstat_declined()
    case 'DELEGATED':
      return m.partstat_delegated()
    default:
      return m.partstat_none()
  }
}
