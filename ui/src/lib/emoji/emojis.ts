/**
 * The emojis of the picker: names, search, skin colours and which ones the
 * user picks most.  Everything comes with the app (`list.json`,
 * `names.*.json`, made by `scripts/build-emoji-data.mjs`), nothing from the
 * network.
 */

import type { Locale } from '../../paraglide/runtime'

export const EMOJI_GROUPS = [
  'smileys', 'people', 'nature', 'food', 'travel', 'activities', 'objects', 'symbols', 'flags',
] as const
export type EmojiGroup = (typeof EMOJI_GROUPS)[number]

/** 0 is the yellow one, 1 to 5 go from light to dark. */
export type SkinTone = 0 | 1 | 2 | 3 | 4 | 5
export const SKIN_TONES: SkinTone[] = [0, 1, 2, 3, 4, 5]

/** `1`: the colour follows the first character.  A list has them written out. */
type Tones = 1 | string[]
/** Emoji, group, version of Unicode Emoji, skin colours. */
export type EmojiRow = [string, string, number, Tones?]
/** Name and further search words. */
export type NameRow = [string, string]

export interface Emoji {
  char: string
  group: EmojiGroup
  version: number
  /** In the language of the app. */
  name: string
  /** Lower case, in the language of the app and in English. */
  words: string[]
  tones?: Tones
}

const lists = import.meta.glob<EmojiRow[]>('./list.json', { import: 'default' })
const names = import.meta.glob<NameRow[]>('./names.*.json', { import: 'default' })
const loaded = new Map<Locale, Promise<Emoji[]>>()

/** Loaded when the first picker opens.  A language without a file of its own
 *  gets the English names. */
export function loadEmojis(locale: Locale): Promise<Emoji[]> {
  let emojis = loaded.get(locale)
  if (!emojis) {
    const english = names['./names.en.json']
    const own = names[`./names.${locale}.json`] ?? english
    emojis = Promise.all([lists['./list.json'](), english(), own()]).then(([list, en, local]) =>
      buildEmojis(list, en, local),
    )
    loaded.set(locale, emojis)
    // The next picker tries again.
    emojis.catch(() => loaded.delete(locale))
  }
  return emojis
}

const wordsOf = (text: string) => text.toLowerCase().split(/[\s,“”„"()_]+/).filter(Boolean)

export function buildEmojis(list: EmojiRow[], en: NameRow[], local: NameRow[]): Emoji[] {
  return list.map(([char, group, version, tones], i) => ({
    char,
    group: group as EmojiGroup,
    version,
    name: local[i][0],
    words: [...new Set([...local[i], ...(local === en ? [] : en[i])].flatMap(wordsOf))],
    tones,
  }))
}

/**
 * The emojis that have every typed word, also if only its start is typed.
 * First those that have it in the name, then the others.
 */
export function searchEmojis(emojis: Emoji[], query: string, limit = 200): Emoji[] {
  const typed = query.trim()
  // Somebody can paste one to find similar ones or to pick it.
  const exact = emojis.filter((e) => e.char === typed)
  if (exact.length) return exact
  const needles = wordsOf(typed)
  if (!needles.length) return []
  const inName: Emoji[] = []
  const inWords: Emoji[] = []
  for (const e of emojis) {
    if (!needles.every((n) => e.words.some((w) => w.startsWith(n)))) continue
    const name = wordsOf(e.name)
    ;(needles.every((n) => name.some((w) => w.startsWith(n))) ? inName : inWords).push(e)
  }
  return [...inName, ...inWords].slice(0, limit)
}

const TONE_MARKS = ['🏻', '🏼', '🏽', '🏾', '🏿']

/** The emoji in a skin colour, or as it is if it has none. */
export function inTone({ char, tones }: Pick<Emoji, 'char' | 'tones'>, tone: SkinTone): string {
  if (tone === 0 || !tones) return char
  if (tones !== 1) return tones[tone - 1]
  const [first, ...rest] = [...char]
  return first + TONE_MARKS[tone - 1] + (rest[0] === '\uFE0F' ? rest.slice(1) : rest).join('')
}

/** What the picker remembers. */
export interface EmojiHabits {
  tone: SkinTone
  /** How often each emoji was picked, without its skin colour. */
  picked: Record<string, number>
}

/** So many are kept… */
const KEPT = 60
/** …and so many shown. */
const SHOWN = 32
/** Two full rows, also in the widest picker. */
const ENOUGH = 24

/** From what was saved; anything odd in it is left out. */
export function parseHabits(saved: string | null): EmojiHabits {
  const habits: EmojiHabits = { tone: 0, picked: {} }
  try {
    const data = JSON.parse(saved ?? 'null') as Partial<EmojiHabits> | null
    if (SKIN_TONES.includes(data?.tone as SkinTone)) habits.tone = data!.tone!
    for (const [char, count] of Object.entries(data?.picked ?? {})) {
      if (Number.isFinite(count) && count > 0) habits.picked[char] = count
    }
  } catch {
    /* not ours, start again */
  }
  return habits
}

/** The habits after `char` was picked once more. */
export function countPick(habits: EmojiHabits, char: string): EmojiHabits {
  // The newest goes last, and of those picked equally often it wins.
  const { [char]: before = 0, ...others } = habits.picked
  const kept = Object.entries(others)
    .map((entry, age) => ({ entry, age }))
    .sort((a, b) => b.entry[1] - a.entry[1] || b.age - a.age)
    .slice(0, KEPT - 1)
    .sort((a, b) => a.age - b.age)
    .map(({ entry }) => entry)
  return { ...habits, picked: Object.fromEntries([...kept, [char, before + 1]]) }
}

export function mostPicked(emojis: Emoji[], { picked }: EmojiHabits): Emoji[] {
  const byChar = new Map(emojis.map((e) => [e.char, e]))
  return Object.entries(picked)
    .reverse()
    .sort((a, b) => b[1] - a[1])
    .flatMap(([char]) => byChar.get(char) ?? [])
    .slice(0, SHOWN)
}

/** Does the picker open with the ones picked most?  With only a few of them
 *  it would look empty. */
export function opensWithUsed({ picked }: EmojiHabits): boolean {
  return Object.keys(picked).length >= ENOUGH
}
