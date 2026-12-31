import { expect, it } from 'vitest'

const sources = import.meta.glob<string>(['../**/*.{svelte,ts,css}', '!../**/*.test.ts', '!../paraglide/**'], {
  query: '?raw',
  import: 'default',
  eager: true,
})

// The ban list of docs/UI_CONVENTIONS.md, so that the design can't drift
// unnoticed.  A new exception belongs in that document first.
const rules: { name: string; pattern: RegExp; except?: string }[] = [
  {
    name: 'no gradient utilities, blur or growing effects',
    pattern: /bg-gradient-|bg-linear-|bg-clip-text|transition-all|hover:scale-|backdrop-blur/,
  },
  { name: 'only the radii of the design', pattern: /\brounded-(md|3xl)\b/ },
  {
    // `first-letter:uppercase` only starts a formatted date with a capital.
    name: 'no capitals or wide spacing as a style',
    pattern: /(?<!first-letter:)\buppercase\b|\btracking-wide/,
  },
  {
    name: 'no Tailwind palette colours, use the tokens',
    pattern:
      /\b(bg|text|border|ring)-(red|blue|green|purple|violet|indigo|pink|rose|cyan|sky|slate|gray|zinc|neutral|stone|amber|lime|teal|fuchsia|emerald|orange|yellow)-\d/,
    // There the colour stands for the kind of file.
    except: 'FileTypeIcon.svelte',
  },
  {
    name: 'no theme steps or component classes of the UI library',
    pattern:
      /\b(bg|text|border|ring)-(surface|primary|secondary|tertiary|success|warning|error)-\d|\bpreset-|\bglass-/,
  },
]

const withoutComments = (code: string) => code.replace(/<!--[\s\S]*?-->|(?<=^|\s)\/\*[\s\S]*?\*\//g, '')

it.each(rules)('$name', ({ pattern, except }) => {
  expect(Object.keys(sources).length).toBeGreaterThan(100)
  const offenders = Object.entries(sources)
    .filter(([path]) => !except || !path.endsWith(except))
    .flatMap(([path, code]) => {
      const hit = withoutComments(code).match(pattern)
      return hit ? [`${path}: ${hit[0]}`] : []
    })
  expect(offenders).toEqual([])
})
