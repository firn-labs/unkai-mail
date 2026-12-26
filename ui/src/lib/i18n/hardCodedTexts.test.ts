/**
 * Every text the user sees comes from `messages/*.json` (#190, #701).
 * This test fails on new texts that are written into the code.
 *
 * `untranslated.json` lists the files that still have such texts, and
 * how many.  The numbers only ever go down: no new entries.
 */

import { describe, expect, test } from 'vitest'
import { findHardCodedTexts } from './findHardCodedTexts'
import untranslated from './untranslated.json'

const sources = import.meta.glob(
  ['/src/**/*.svelte', '/src/**/*.ts', '!/src/**/*.test.ts', '!/src/paraglide/**', '!/src/lib/i18n/**'],
  { query: '?raw', import: 'default', eager: true },
) as Record<string, string>

const known: Record<string, number> = untranslated

describe('hard-coded texts', () => {
  test('all texts are in messages/*.json', () => {
    const problems: string[] = []
    for (const [path, source] of Object.entries(sources)) {
      const file = path.replace('/src/', '')
      const texts = findHardCodedTexts(file, source)
      const allowed = known[file] ?? 0
      if (texts.length > allowed) {
        problems.push(
          `${file}: ${texts.length - allowed} new hard-coded text(s). Put them into messages/en.json and de.json. All ${texts.length} in this file:`,
          ...texts.map((t) => `  src/${file}:${t.line}  ${t.text}`),
        )
      } else if (texts.length < allowed) {
        problems.push(
          texts.length === 0
            ? `${file} is translated: remove it from untranslated.json`
            : `${file} has fewer hard-coded texts: change ${allowed} to ${texts.length} in untranslated.json`,
        )
      }
    }
    for (const file of Object.keys(known))
      if (!(`/src/${file}` in sources)) problems.push(`${file} is gone: remove it from untranslated.json`)
    expect(problems.join('\n')).toBe('')
  })
})

describe('findHardCodedTexts', () => {
  const inMarkup = (source: string) => findHardCodedTexts('A.svelte', source).map((t) => t.text)
  const inCode = (source: string) => findHardCodedTexts('a.ts', source).map((t) => t.text)

  test('finds text in the markup', () => {
    expect(inMarkup('<p>\n  Loading\n  rooms…\n</p>')).toEqual(['Loading rooms…'])
    expect(inMarkup("<p>{busy ? 'saving' : m.save()}</p>")).toEqual(['saving'])
    expect(inMarkup('{#if a}<b>One</b>{:else}<b>Two</b>{/if}')).toEqual(['One', 'Two'])
    expect(inMarkup('{#each a as b}{#snippet c()}<i>Three</i>{/snippet}{/each}')).toEqual(['Three'])
  })

  test('finds attributes that are shown', () => {
    expect(inMarkup('<input title="Name" placeholder="Your name" aria-label="Name field" />')).toEqual([
      'Name',
      'Your name',
      'Name field',
    ])
    expect(inMarkup("<Box title={a ? 'Open' : 'Close'} confirmLabel=\"Delete\" />")).toEqual(['Open', 'Close', 'Delete'])
    expect(inMarkup('<img alt="Photo of {name}" />')).toEqual(['Photo of …'])
  })

  test('finds messages in code', () => {
    expect(inCode("error = formatError(e) || 'Failed to load'")).toEqual(['Failed to load'])
    expect(inCode("let status = $state('Ready')")).toEqual(['Ready'])
    expect(inCode('confirm(`Delete ${name}?`)')).toEqual(['Delete …?'])
    expect(inCode("throw new Error('Not found')")).toEqual(['Not found'])
    expect(inCode("const tabs = [{ id: 'a', label: 'General' }]")).toEqual(['General'])
    expect(inCode("show('Something went wrong')")).toEqual(['Something went wrong'])
    expect(inMarkup("<button onclick={() => (error = 'Try again')}></button>")).toEqual(['Try again'])
  })

  test('says where the text is', () => {
    expect(findHardCodedTexts('A.svelte', '<script>\n  let a\n</script>\n\n<p>\n  Hello\n</p>')).toEqual([
      { line: 6, text: 'Hello' },
    ])
    expect(findHardCodedTexts('A.svelte', "<script>\n  let error = 'Oh no'\n</script>")).toEqual([
      { line: 2, text: 'Oh no' },
    ])
  })

  test('leaves everything else alone', () => {
    expect(inMarkup('<p class="flex gap-2" id="Main">{m.hello()} · {count} <Icon name="trash" /></p>')).toEqual([])
    expect(inMarkup('<style>p { color: red }</style><code>npm test</code>')).toEqual([])
    expect(inMarkup("<p>{kind === 'draft' ? m.a() : m.b()}</p>")).toEqual([])
    expect(inCode("console.warn('Could not load', e)")).toEqual([])
    expect(inCode("import a from './Some File'; type A = 'Some text here'")).toEqual([])
    expect(inCode("const status = 'pending'; el.className = 'btn btn-sm'")).toEqual([])
    expect(inMarkup('<h1>Unkai Mail</h1><input placeholder="https://cloud.example.com" />')).toEqual([])
    expect(inMarkup('<p style:width={`${width}rem`}></p>')).toEqual([])
    expect(inCode("const tones = { warning: 'border-warning-500/40 text-xs' }")).toEqual([])
    expect(inCode(`const text = '"Segoe UI", Arial, sans-serif'`)).toEqual([])
  })

  test('respects i18n-ignore', () => {
    expect(inCode("// i18n-ignore: a header\nconst title = 'Some title'\nconst label = 'Other'")).toEqual(['Other'])
    expect(inMarkup('<!-- i18n-ignore: a name -->\n<p>Some name</p>')).toEqual([])
  })
})
