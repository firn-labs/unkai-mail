/**
 * Which emojis the font of the system can draw.  New ones come out every
 * year, and a system without them shows an empty box, or the parts of a
 * combined one next to each other.
 */

import type { Locale } from '../../paraglide/runtime'
import { loadEmojis, type Emoji } from './emojis'

/** One new character of each version that has any.  The versions between
 *  them only combine older characters. */
const SAMPLES: [version: number, char: string][] = [
  [11, '🥰'],
  [12, '🥱'],
  [13, '🥲'],
  [14, '🫠'],
  [15, '🫨'],
  [16, '🫩'],
  [17, '🫪'],
  [18, '🫫'],
]

const JOINER = '\u200D'
/** Short enough for a frame. */
const STEP_MS = 5

export interface EmojiProbe {
  /** Drawn in its own colours? */
  isColoured(char: string): boolean
  width(char: string): number
}

/**
 * Says whether `probe` can draw an emoji.  Measuring all the combined ones
 * takes the system more than 100 ms, so each is only measured when somebody
 * asks for it, and once.
 */
export function drawableBy(probe: EmojiProbe | null): (emoji: Emoji) => boolean {
  // If not even the oldest one has colours, the test says nothing.
  if (!probe?.isColoured('😀')) return () => true
  const missing = SAMPLES.find(([, char]) => !probe.isColoured(char))
  const before = missing ? missing[0] : Infinity
  const single = probe.width('😀')
  const measured = new Map<string, boolean>()
  return ({ char, version }) => {
    if (version >= before) return false
    if (!char.includes(JOINER)) return true
    let fits = measured.get(char)
    if (fits === undefined) measured.set(char, (fits = probe.width(char) <= single * 1.8))
    return fits
  }
}

let byWebview: ((emoji: Emoji) => boolean) | undefined

/** Can this system draw it? */
export function canDraw(emoji: Emoji): boolean {
  byWebview ??= drawableBy(canvasProbe())
  return byWebview(emoji)
}

const nextIdle = () =>
  new Promise<void>((done) =>
    'requestIdleCallback' in window ? requestIdleCallback(() => done()) : setTimeout(done, 50),
  )

/** Does what a picker needs before somebody opens it, in short steps while
 *  the app has nothing else to do. */
export async function prepareEmojis(locale: Locale): Promise<void> {
  await nextIdle()
  const emojis = await loadEmojis(locale).catch(() => [])
  await nextIdle()
  let stepEnds = performance.now() + STEP_MS
  for (const emoji of emojis) {
    canDraw(emoji)
    if (performance.now() < stepEnds) continue
    await nextIdle()
    stepEnds = performance.now() + STEP_MS
  }
}

/** Asks the webview. */
function canvasProbe(): EmojiProbe | null {
  const ctx = new OffscreenCanvas(1, 1).getContext('2d', { willReadFrequently: true })
  if (!ctx) return null
  const font = '"Apple Color Emoji", "Segoe UI Emoji", "Noto Color Emoji", "Twemoji Mozilla", sans-serif'
  const pixel = (char: string, colour: string) => {
    ctx.reset()
    ctx.font = `100px ${font}`
    ctx.textBaseline = 'top'
    ctx.scale(0.01, 0.01)
    ctx.fillStyle = colour
    ctx.fillText(char, 0, 0)
    return ctx.getImageData(0, 0, 1, 1).data.join()
  }
  return {
    // The box for a missing character takes the colour of the text.
    isColoured(char) {
      const black = pixel(char, '#000')
      return black === pixel(char, '#fff') && !black.startsWith('0,0,0,')
    },
    width(char) {
      ctx.font = `100px ${font}`
      return ctx.measureText(char).width
    },
  }
}
