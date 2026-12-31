/**
 * Which emojis the font of the system can draw.  New ones come out every
 * year, and a system without them shows an empty box, or the parts of a
 * combined one next to each other.
 */

import type { Emoji } from './emojis'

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

export interface EmojiProbe {
  /** Drawn in its own colours? */
  isColoured(char: string): boolean
  width(char: string): number
}

/** The emojis that `probe` can draw. */
export function drawable(emojis: Emoji[], probe: EmojiProbe): Emoji[] {
  // If not even the oldest one has colours, the test says nothing.
  if (!probe.isColoured('😀')) return emojis
  const missing = SAMPLES.find(([, char]) => !probe.isColoured(char))
  const before = missing ? missing[0] : Infinity
  const single = probe.width('😀')
  return emojis.filter(
    (e) => e.version < before && !(e.char.includes(JOINER) && probe.width(e.char) > single * 1.8),
  )
}

/** Asks the webview. */
export function canvasProbe(): EmojiProbe | null {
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
