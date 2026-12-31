import { expect, it } from 'vitest'

const sources = import.meta.glob<string>('../**/*.svelte', {
  query: '?raw',
  import: 'default',
  eager: true,
})

const offenders = (pattern: RegExp) =>
  Object.entries(sources)
    .filter(([, code]) => pattern.test(code.replace(/<!--[\s\S]*?-->|\/\*[\s\S]*?\*\//g, '')))
    .map(([path]) => path)

// The OS draws the native option list and ignores half of the theme,
// which made dropdowns unreadable.  `Select.svelte` replaces it.
it('uses Select.svelte instead of the native <select>', () => {
  expect(Object.keys(sources).length).toBeGreaterThan(50)
  expect(offenders(/<select[\s>]/)).toEqual([])
})

it('uses DateField, TimeField and DateTimeField instead of the native ones', () => {
  expect(offenders(/type=["'{]+(date|time|datetime-local|month|week)\b/)).toEqual([])
})
