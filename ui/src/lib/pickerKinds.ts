/** In what a day, a time and both together differ for the picker and its
 *  field.  The values are as in `dateInput.ts`. */

import type { IconName } from './Icon.svelte'
import {
  endsWithTime, hasFullYear, hasMinutes, localDate, localTime, parseDay, showDateTime, showDay,
  typedDateTime, typedDay, typedTime,
} from './dateInput'
import { m } from '../paraglide/messages'
import { getLocale } from '../paraglide/runtime'

export type PickerKind = 'date' | 'time' | 'datetime'

interface KindOfPicker {
  icon: IconName
  label: () => string
  placeholder: () => string
  /** How a value is shown. */
  format: (value: string) => string
  /** The value of a typed text, or null if it is none. */
  parse: (text: string) => string | null
  /** Whether the text is finished, so that its value counts while the user
   *  still types.  Others count when the user leaves the field. */
  isComplete: (text: string) => boolean
  valueOf: (at: Date) => string
  momentOf: (value: string) => Date | null
}

export const PICKER_KINDS: Record<PickerKind, KindOfPicker> = {
  date: {
    icon: 'calendar',
    label: m.date_field_pick,
    placeholder: m.date_field_pick,
    format: (day) => showDay(day, getLocale()),
    parse: (text) => typedDay(text, getLocale()),
    isComplete: hasFullYear,
    valueOf: localDate,
    momentOf: parseDay,
  },
  time: {
    icon: 'time',
    label: m.time_field_pick,
    placeholder: m.time_field_placeholder,
    format: (time) => time,
    parse: typedTime,
    isComplete: hasMinutes,
    valueOf: localTime,
    momentOf: (time) => validDate(`${localDate(new Date())}T${time}`),
  },
  datetime: {
    icon: 'calendar',
    label: m.date_time_field_pick,
    placeholder: m.date_time_field_pick,
    format: (at) => showDateTime(at, getLocale()),
    parse: (text) => typedDateTime(text, getLocale()),
    isComplete: endsWithTime,
    valueOf: (at) => `${localDate(at)}T${localTime(at)}`,
    // With a time it is read in the user's zone.
    momentOf: validDate,
  },
}

function validDate(text: string): Date | null {
  const at = new Date(text)
  return Number.isNaN(at.getTime()) ? null : at
}
