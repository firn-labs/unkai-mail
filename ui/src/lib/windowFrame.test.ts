import { describe, expect, it } from 'vitest'
import css from '../design/components.css?raw'
import { drawsOwnFrame, FRAME_BUTTONS_WIDTH, frameOf } from './windowFrame'

const components = Object.entries(
  import.meta.glob<string>('./*.svelte', { query: '?raw', import: 'default', eager: true }),
)

describe('window frame', () => {
  it('is only drawn on Windows', () => {
    expect(drawsOwnFrame('Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Edg/159.0')).toBe(true)
    expect(drawsOwnFrame('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15')).toBe(false)
    expect(drawsOwnFrame('Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15')).toBe(false)
  })

  it('has a strip in popouts, none on the reminder, and the top bar elsewhere', () => {
    expect(frameOf(null, true)).toBe('main')
    expect(frameOf('reminder', true)).toBeNull()
    for (const view of ['mail', 'mailfile', 'compose', 'event-editor', 'signature-editor']) {
      expect(frameOf(view, true)).toBe('popout')
      expect(frameOf(view, false)).toBeNull()
    }
    expect(frameOf(null, false)).toBeNull()
  })

  it('leaves the room in the style sheet that the steps of the top bar count with', () => {
    expect(css).toContain(`--uk-win-w: ${FRAME_BUTTONS_WIDTH}px;`)
  })

  it('never moves a window with the drag command of Tauri', () => {
    // It can switch off moving for good, see `start_drag` in `windows.rs`.
    // The reminder is never maximised, and only that triggers it.
    const users = components.filter(([, code]) => code.includes('data-tauri-drag-region')).map(([file]) => file)
    expect(users).toEqual(['./StandaloneReminder.svelte'])
  })

  it('limits every dialog with a height of its own to the room below the buttons', () => {
    const heights = components.flatMap(([file, code]) =>
      [...code.matchAll(/uk-dlg[^'"]*?\bh-\[([^\]]*vh[^\]]*)\]/g)].map(([, height]) => `${file} ${height}`),
    )
    expect(heights.length).toBeGreaterThan(0)
    expect(heights.filter((height) => !height.includes('var(--uk-dlg-h)'))).toEqual([])
  })
})
