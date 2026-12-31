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
