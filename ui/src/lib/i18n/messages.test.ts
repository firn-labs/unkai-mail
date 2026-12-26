/** Checks `messages/*.json` itself: every language has every text, and
 *  every plural form that the language needs (#701). */

import { describe, expect, test } from 'vitest'
import settings from '../../../project.inlang/settings.json'
import { m } from '../../paraglide/messages'

type Variants = { declarations: string[]; selectors: string[]; match: Record<string, string> }[]

const files = import.meta.glob('/messages/*.json', { import: 'default', eager: true }) as Record<
  string,
  Record<string, string | Variants>
>
const languages = settings.locales.map((locale) => [locale, files[`/messages/${locale}.json`]] as const)
const base = files[`/messages/${settings.baseLocale}.json`]

const inputs = (message: string | Variants) => {
  const texts = typeof message === 'string' ? [message] : message.flatMap((v) => Object.values(v.match))
  const local = typeof message === 'string' ? [] : message.flatMap((v) => v.declarations)
  const localNames = local.flatMap((d) => d.match(/^local (\w+)/)?.[1] ?? [])
  const names = texts.flatMap((text) => [...text.matchAll(/\{(\w+)\}/g)].map(([, name]) => name))
  const declared = local.flatMap((d) => d.match(/^input (\w+)/)?.[1] ?? [])
  return [...new Set([...names.filter((n) => !localNames.includes(n)), ...declared])].sort()
}

describe.each(languages)('messages/%s.json', (locale, messages) => {
  test('has the same keys as the base language', () => {
    expect(Object.keys(messages).sort()).toEqual(Object.keys(base).sort())
  })

  test('uses the same values as the base language', () => {
    const different = Object.keys(base).filter(
      (key) => key !== '$schema' && key !== '_comment' && String(inputs(messages[key])) !== String(inputs(base[key])),
    )
    expect(different).toEqual([])
  })

  test('has all plural forms', () => {
    // Without a matching form, paraglide shows the key instead of a text.
    const needed = new Intl.PluralRules(locale).resolvedOptions().pluralCategories
    const missing: string[] = []
    for (const [key, message] of Object.entries(messages)) {
      if (typeof message === 'string') continue
      for (const { declarations, selectors, match } of message) {
        const plurals = declarations.flatMap((d) => d.match(/^local (\w+) = \w+: plural$/)?.[1] ?? [])
        const conditions = Object.keys(match).map((k) => Object.fromEntries(k.split(', ').map((c) => c.split('='))))
        // Every combination of the plural forms, any value for the rest.
        let wanted: Record<string, string>[] = [{}]
        for (const selector of selectors) {
          const values = plurals.includes(selector) ? needed : ['*']
          wanted = wanted.flatMap((w) => values.map((value) => ({ ...w, [selector]: value })))
        }
        for (const want of wanted) {
          const found = conditions.some((c) => selectors.every((s) => c[s] === want[s] || c[s] === '*'))
          if (!found) missing.push(`${key}: ${JSON.stringify(want)}`)
        }
      }
    }
    expect(missing).toEqual([])
  })

  test('has no plural made of two keys', () => {
    expect(Object.keys(messages).filter((key) => /_(one|many|singular|plural)$/.test(key))).toEqual([])
  })
})

test('texts follow the number', () => {
  const en = { locale: 'en' } as const
  const de = { locale: 'de' } as const
  expect(m.forms_view_submissions({ count: 0 }, en)).toBe('0 responses')
  expect(m.forms_view_submissions({ count: 1 }, en)).toBe('1 response')
  expect(m.forms_view_submissions({ count: 2 }, de)).toBe('2 Antworten')
  expect(m.account_setup_cert_fingerprint({ count: 0 }, en)).toBe('SHA-256 fingerprint (leaf):')
  expect(m.account_setup_cert_fingerprint({ count: 1 }, en)).toBe('SHA-256 fingerprints (leaf + 1 intermediate):')
  expect(m.account_setup_cert_fingerprint({ count: 2 }, de)).toBe('SHA-256-Fingerabdrücke (Blatt + 2 Zwischenzertifikate):')
  expect(m.mail_import_selected({ folders: 1, items: 1200 }, en)).toBe('1 folder, 1,200 items selected')
  expect(m.contact_import_summary({ imported: 0, total: 1, skipped: 1 }, de)).toBe(
    '0 von 1 Kontakt importiert, 1 Duplikat übersprungen.',
  )
})
