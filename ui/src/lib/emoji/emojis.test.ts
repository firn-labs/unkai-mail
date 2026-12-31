import { describe, expect, it } from 'vitest'
import list from './list.json'
import de from './names.de.json'
import en from './names.en.json'
import { drawableBy, type EmojiProbe } from './emojiSupport'
import {
  buildEmojis, countPick, EMOJI_GROUPS, inTone, mostPicked, opensWithUsed, parseHabits, searchEmojis,
  type EmojiHabits, type EmojiRow, type NameRow,
} from './emojis'

const german = buildEmojis(list as EmojiRow[], en as NameRow[], de as NameRow[])
const english = buildEmojis(list as EmojiRow[], en as NameRow[], en as NameRow[])
const find = (char: string) => german.find((e) => e.char === char)!
const chars = (query: string, emojis = german) => searchEmojis(emojis, query).map((e) => e.char)

describe('the lists', () => {
  it('belong together', () => {
    expect(de.length).toBe(list.length)
    expect(en.length).toBe(list.length)
    expect(new Set(german.map((e) => e.char)).size).toBe(list.length)
    expect(new Set(german.map((e) => e.group))).toEqual(new Set(EMOJI_GROUPS))
    expect(german.every((e) => e.name)).toBe(true)
  })
})

describe('searching', () => {
  it('finds words in the language of the app and in English', () => {
    expect(chars('winken')).toContain('👋')
    expect(chars('waving')).toContain('👋')
    expect(chars('tada')).toContain('🎉')
    expect(chars('winken', english)).toEqual([])
  })

  it('needs every word and takes the start of one', () => {
    expect(chars('red hea', english)).toContain('❤️')
    expect(chars('red xyz', english)).toEqual([])
  })

  it('puts matches in the name first', () => {
    const found = searchEmojis(english, 'cat')
    const others = found.findIndex((e) => !/\bcat/i.test(e.name))
    expect(others).toBeGreaterThan(0)
    expect(found.slice(others).every((e) => !/\bcat/i.test(e.name))).toBe(true)
  })

  it('finds a pasted emoji and nothing for nothing', () => {
    expect(chars('🎉')).toEqual(['🎉'])
    expect(chars('  ')).toEqual([])
  })
})

describe('skin colours', () => {
  it('go behind the first character or come from the list', () => {
    expect(inTone(find('👋'), 1)).toBe('👋🏻')
    expect(inTone(find('🕵️'), 5)).toBe('🕵🏿')
    expect(inTone(find('🧑‍🤝‍🧑'), 3)).toBe('🧑🏽‍🤝‍🧑🏽')
    expect(inTone(find('🎉'), 3)).toBe('🎉')
    expect(inTone(find('👋'), 0)).toBe('👋')
  })
})

describe('habits', () => {
  const none: EmojiHabits = { tone: 0, picked: {} }
  const pickAll = (all: string[]) => all.reduce(countPick, none)

  it('shows the ones picked most, then the latest', () => {
    const habits = pickAll(['👋', '🎉', '🎉', '😀'])
    expect(mostPicked(german, habits).map((e) => e.char)).toEqual(['🎉', '😀', '👋'])
  })

  it('stays small and always has the newest', () => {
    const habits = pickAll(german.slice(0, 200).map((e) => e.char))
    expect(Object.keys(habits.picked).length).toBe(60)
    expect(habits.picked[german[199].char]).toBe(1)
  })

  it('opens the picker with them once they fill it', () => {
    const some = german.slice(0, 24).map((e) => e.char)
    expect(opensWithUsed(none)).toBe(false)
    expect(opensWithUsed(pickAll(['🎉', '🎉', '🎉']))).toBe(false)
    expect(opensWithUsed(pickAll(some.slice(1)))).toBe(false)
    expect(opensWithUsed(pickAll(some))).toBe(true)
  })

  it('survives what is not its own', () => {
    expect(parseHabits(null)).toEqual(none)
    expect(parseHabits('{')).toEqual(none)
    expect(parseHabits('{"tone":9,"picked":{"😀":"x","🎉":2}}')).toEqual({ tone: 0, picked: { '🎉': 2 } })
    // A key like this must not change every object.
    expect(mostPicked(german, parseHabits('{"picked":{"__proto__":3,"🎉":1}}')).map((e) => e.char)).toEqual(['🎉'])
  })
})

describe('what the system can draw', () => {
  const drawable = (emojis: typeof german, by: EmojiProbe) => emojis.filter(drawableBy(by))
  const probe = (missing: string[], wide: string[] = []): EmojiProbe => ({
    isColoured: (char) => !missing.includes(char),
    width: (char) => (wide.includes(char) ? 200 : 100),
  })

  it('leaves out versions the font does not have, and combined ones that fall apart', () => {
    expect(drawable(german, probe([]))).toHaveLength(german.length)
    expect(drawable(german, probe(['🫩', '🫪', '🫫'])).every((e) => e.version < 16)).toBe(true)
    expect(drawable(german, probe([], ['🙂‍↔️'])).some((e) => e.char === '🙂‍↔️')).toBe(false)
  })

  it('measures only what is asked for, and once', () => {
    const measured: string[] = []
    const canDraw = drawableBy({ isColoured: () => true, width: (char) => (measured.push(char), 100) })
    const [plain, combined] = [find('🎉'), find('🙂‍↔️')]
    for (const emoji of [plain, combined, combined]) expect(canDraw(emoji)).toBe(true)
    expect(measured).toEqual(['😀', combined.char])
  })

  it('shows all if there is nothing to go by', () => {
    expect(german.filter(drawableBy(null))).toHaveLength(german.length)
    expect(drawable(german, probe(german.map((e) => e.char)))).toHaveLength(german.length)
  })
})
