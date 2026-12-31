/**
 * Archiving and deleting with a few seconds to take it back.
 *
 * The server gives a moved mail a new number, so it can't be fetched back
 * reliably.  Instead the mail leaves the screen at once and the server is
 * asked a moment later: until then "Undo" only has to show it again.
 *
 * Whatever still waits is done before the window, the profile or the app
 * goes away (`saveWork.ts`), and before the next removal.
 */

import { messageKey, type MessageRef } from './messageRef'
import { onSaveWork } from './saveWork'

export interface Removal {
  mails: MessageRef[]
  /** What the message at the bottom says. */
  text: string
  /** Asks the server.  Rejects if that failed. */
  run: () => Promise<unknown>
  /** Shows the mails again: the user took it back, or it failed. */
  restore: () => void
  /** The mails are gone for good.  A refresh in the meantime may have read
   *  them from the cache again, so they have to leave the list here. */
  done?: () => void
  onfailed: (error: unknown) => void
}

/** How long "Undo" is on offer. */
export const UNDO_MS = 6000

class Removals {
  /** The one that can be taken back. */
  waiting = $state<Removal | null>(null)
  /** Mails that are gone on screen but maybe not in the cache yet.  A
   *  refresh of the list would bring them back. */
  #hidden = $state<Set<string>>(new Set())
  #timer: ReturnType<typeof setTimeout> | undefined

  constructor() {
    onSaveWork(async () => {
      await this.flush()
      return true
    })
  }

  hides(mail: MessageRef): boolean {
    return this.#hidden.has(messageKey(mail))
  }

  start(removal: Removal): void {
    void this.flush()
    this.#hide(removal.mails, true)
    this.waiting = removal
    this.#timer = setTimeout(() => void this.flush(), UNDO_MS)
  }

  undo(): void {
    const removal = this.#take()
    if (!removal) return
    this.#hide(removal.mails, false)
    removal.restore()
  }

  /** Do what waits now. */
  async flush(): Promise<void> {
    const removal = this.#take()
    if (!removal) return
    try {
      await removal.run()
      removal.done?.()
    } catch (e) {
      removal.restore()
      removal.onfailed(e)
    } finally {
      this.#hide(removal.mails, false)
    }
  }

  #take(): Removal | null {
    clearTimeout(this.#timer)
    const removal = this.waiting
    this.waiting = null
    return removal
  }

  #hide(mails: MessageRef[], hidden: boolean): void {
    const next = new Set(this.#hidden)
    for (const key of mails.map(messageKey)) {
      if (hidden) next.add(key)
      else next.delete(key)
    }
    this.#hidden = next
  }
}

export const removals = new Removals()
