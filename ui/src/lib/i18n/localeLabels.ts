import type { Locale } from '../../paraglide/runtime'

/** The languages of the app, each written in itself, so that users find
 *  theirs in a UI they can't read.  The type wants an entry for every
 *  language in `project.inlang/settings.json`. */
export const LOCALE_LABELS: Record<Locale, string> = {
  en: 'English',
  de: 'Deutsch',
}
