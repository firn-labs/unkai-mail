import { expect, it } from 'vitest'

const sources = import.meta.glob<string>('../**/*.svelte', {
  query: '?raw',
  import: 'default',
  eager: true,
})

// The OS draws the native option list and ignores half of the theme,
// which made dropdowns unreadable.  `Select.svelte` replaces it.
it('uses Select.svelte instead of the native <select>', () => {
  expect(Object.keys(sources).length).toBeGreaterThan(50)
  const offenders = Object.entries(sources)
    .filter(([, code]) => /<select[\s>]/.test(code.replace(/<!--[\s\S]*?-->|\/\*[\s\S]*?\*\//g, '')))
    .map(([path]) => path)
  expect(offenders).toEqual([])
})
