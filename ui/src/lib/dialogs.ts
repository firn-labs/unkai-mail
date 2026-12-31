import type { Attachment } from 'svelte/attachments'

/** Closes a dialog with Escape, wherever the focus is.  The dialog lies on
 *  top, so the key doesn't get through to the view or the editor below it. */
export function closeOnEscape(close: () => void): Attachment<HTMLElement> {
  return () => {
    const onKeydown = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return
      // An open list of a Select closes first.
      if (document.querySelector('[role="listbox"]')) return
      e.preventDefault()
      e.stopPropagation()
      close()
    }
    document.addEventListener('keydown', onKeydown, true)
    return () => document.removeEventListener('keydown', onKeydown, true)
  }
}

/** The open pickers, the last opened one at the end. */
const pickers: (() => void)[] = []

function closeLastPicker(e: KeyboardEvent) {
  if (e.key !== 'Escape') return
  e.preventDefault()
  e.stopImmediatePropagation()
  pickers.at(-1)?.()
}

/** Closes a picker with Escape, wherever the focus is, and nothing else: not
 *  the dialog, the menu or the view around it.  So it listens on the window,
 *  before all of them.  Of several pickers the last opened one closes. */
export function closePickerOnEscape(close: () => void): Attachment<HTMLElement> {
  return () => {
    // A function of its own, as the same one can be there twice.
    const entry = () => close()
    if (pickers.push(entry) === 1) window.addEventListener('keydown', closeLastPicker, true)
    return () => {
      pickers.splice(pickers.indexOf(entry), 1)
      if (!pickers.length) window.removeEventListener('keydown', closeLastPicker, true)
    }
  }
}

/** Everything Escape closes first. */
const ON_TOP =
  ':is([role="dialog"], [role="alertdialog"], [role="menu"], [role="listbox"], .uk-menu, .uk-veil, .uk-side-veil, .uk-day-veil):not(.uk-cmp)'

/** Lets go of something in the page, such as a selection, with Escape.  The
 *  key is for what lies on top first, and for a field or Compose while the
 *  focus is in there. */
export function releaseOnEscape(release: () => void): Attachment<HTMLElement> {
  return () => {
    const onKeydown = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented || document.querySelector(ON_TOP)) return
      const target = e.target as HTMLElement
      if (target.isContentEditable || target.closest('input, textarea, .uk-cmp')) return
      e.preventDefault()
      release()
    }
    // Before the others, which close and remove what is on top.
    window.addEventListener('keydown', onKeydown, true)
    return () => window.removeEventListener('keydown', onKeydown, true)
  }
}
