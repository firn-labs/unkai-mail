/**
 * Geometry and type-to-select for `Select.svelte`, kept free of the DOM
 * so it can be unit-tested.  All numbers are layout pixels — feed it
 * `anchorRect()` / `layoutViewport()` values, see `coords.ts`.
 */

/** Space between the button and its list. */
const GAP = 4
/** Space the list keeps from the window edge. */
const MARGIN = 8
/** Preferred list height (18rem). */
const IDEAL_HEIGHT = 288
/** Width the list may grow to for long labels (24rem). */
const IDEAL_WIDTH = 384

export interface DropdownPlacement {
  left: number
  /** Distance from the top edge when opening down… */
  top?: number
  /** …or from the bottom edge when opening up. */
  bottom?: number
  minWidth: number
  maxWidth: number
  maxHeight: number
}

/**
 * Open below the button, or above it when there is clearly more room
 * there.  The height shrinks to what fits, so the list always stays
 * inside the window and scrolls instead.
 */
export function placeDropdown(
  anchor: { left: number; top: number; bottom: number; width: number },
  viewport: { width: number; height: number },
): DropdownPlacement {
  const below = viewport.height - anchor.bottom - GAP - MARGIN
  const above = anchor.top - GAP - MARGIN
  const up = below < Math.min(IDEAL_HEIGHT, 160) && above > below

  const room = Math.max(0, viewport.width - 2 * MARGIN)
  const minWidth = Math.min(anchor.width, room)
  const maxWidth = Math.min(Math.max(anchor.width, IDEAL_WIDTH), room)
  // The real width is only known after rendering.  Near the right edge,
  // limit growth to the space there instead of shifting the list.
  const left = Math.max(MARGIN, Math.min(anchor.left, viewport.width - MARGIN - minWidth))
  const spaceRight = viewport.width - MARGIN - left

  return {
    left,
    ...(up ? { bottom: viewport.height - anchor.top + GAP } : { top: anchor.bottom + GAP }),
    minWidth,
    maxWidth: Math.max(minWidth, Math.min(maxWidth, spaceRight)),
    maxHeight: Math.max(0, Math.min(IDEAL_HEIGHT, up ? above : below)),
  }
}

/**
 * Index of the option the typed letters lead to, or -1.  Repeating one
 * letter walks through the options that start with it, like the native
 * element does.
 */
export function typeaheadMatch(labels: string[], typed: string, from: number): number {
  const query = typed.toLocaleLowerCase()
  const cycling = [...query].every((c) => c === query[0])
  const needle = cycling ? query.slice(0, 1) : query
  if (!needle) return -1
  const start = cycling ? from + 1 : from
  for (let i = 0; i < labels.length; i++) {
    const idx = (start + i) % labels.length
    if (labels[idx].trimStart().toLocaleLowerCase().startsWith(needle)) return idx
  }
  return -1
}

/**
 * Where a panel of a known size goes: below its field, above if it only fits
 * there, and otherwise as far inside the window as possible, even over the
 * field.
 */
export function placePanel(
  anchor: { left: number; top: number; bottom: number },
  panel: { width: number; height: number },
  viewport: { width: number; height: number },
): { left: number; top: number } {
  const inside = (at: number, size: number, room: number) =>
    Math.max(MARGIN, Math.min(at, room - MARGIN - size))
  const below = anchor.bottom + GAP
  const above = anchor.top - GAP - panel.height
  const fitsBelow = below + panel.height <= viewport.height - MARGIN
  return {
    left: inside(anchor.left, panel.width, viewport.width),
    top: inside(fitsBelow || above < MARGIN ? below : above, panel.height, viewport.height),
  }
}
