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
