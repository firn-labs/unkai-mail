// Builds the emoji lists in `src/lib/emoji/` from the npm package
// `emojibase-data` (MIT).  They are checked in, because the package is 50 MB
// of which the app needs half a megabyte, and because the picker must not
// load anything from the network.
//
// For a new Emoji version, or another language in LOCALES:
//
//   npm pack emojibase-data && tar xzf emojibase-data-*.tgz
//   node scripts/build-emoji-data.mjs <folder of the unpacked package>
//
// Then look at `SAMPLES` in `emoji/emojiSupport.ts`: a new version needs a line.

import { readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

const LOCALES = ['en', 'de']
/** The groups of Unicode in their order; 2 are only parts of emojis. */
const GROUPS = { 0: 'smileys', 1: 'people', 3: 'nature', 4: 'food', 5: 'travel', 6: 'activities', 7: 'objects', 8: 'symbols', 9: 'flags' }
const TONES = ['🏻', '🏼', '🏽', '🏾', '🏿']

const source = process.argv[2]
if (!source) throw new Error('usage: build-emoji-data.mjs <unpacked emojibase-data>')
const out = join(import.meta.dirname, '../src/lib/emoji')
const read = (path) => JSON.parse(readFileSync(join(source, path), 'utf8'))
const save = (name, data) =>
  // One entry per line, so that a diff shows what an update changed.
  writeFileSync(join(out, name), `[\n${data.map((d) => JSON.stringify(d)).join(',\n')}\n]\n`)

const list = read('en/data.json')
  .filter((e) => e.group in GROUPS)
  .sort((a, b) => a.order - b.order)

/** The emoji in each skin colour, both people in the same one. */
function inTones(emoji) {
  if (!emoji.skins) return undefined
  const found = TONES.map((_, i) => emoji.skins.find((s) => [s.tone].flat().every((t) => t === i + 1))?.emoji)
  if (found.some((e) => !e)) return undefined
  // Nearly always the colour just follows the first character.  `1` says so.
  const [first, ...rest] = [...emoji.emoji]
  const tail = rest[0] === '\uFE0F' ? rest.slice(1) : rest
  return found.every((e, i) => e === first + TONES[i] + tail.join('')) ? 1 : found
}

save(
  'list.json',
  list.map((e) => {
    const tones = inTones(e)
    const row = [e.emoji, GROUPS[e.group], e.version]
    return tones ? [...row, tones] : row
  }),
)

const shortcodes = read('en/shortcodes/emojibase.json')
for (const locale of LOCALES) {
  const names = new Map(read(`${locale}/data.json`).map((e) => [e.hexcode, e]))
  save(
    `names.${locale}.json`,
    list.map((e) => {
      const { label, tags = [] } = names.get(e.hexcode)
      // The same in every language, so they are only in the English file.
      const codes = locale === 'en' ? [shortcodes[e.hexcode], e.emoticon].flat(2).filter(Boolean) : []
      const words = new Set([...tags, ...codes].map((w) => w.toLowerCase()))
      words.delete(label.toLowerCase())
      return [label, [...words].join(' ')]
    }),
  )
}
console.log(`${list.length} emojis`)
