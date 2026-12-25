/**
 * The open item of an editor that saves by itself (notes, tasks).
 *
 * One `OpenDraft` stands for one opened item and carries everything a
 * save needs, so opening the next item can't lose or mix up anything:
 * the old draft saves its rest and is forgotten.  Only fields the user
 * changed are sent, one save after the other, each with the etag of the
 * one before.
 */

import { onDestroy, untrack } from 'svelte'
import { m } from '../paraglide/messages'
import { changedFields } from './appSettings'
import { isEtagMismatch } from './errors'
import { onSaveWork } from './saveWork'

export interface DraftTarget<T> {
  /** Save the changed fields.  Returns the new etag. */
  save: (changes: Partial<T>, etag: string) => Promise<string>
  /** Someone else changed the item meanwhile.  Returns the etag to save
   *  over, or `null` to give up the user's changes. */
  onconflict: () => Promise<string | null>
}

const DELAY_MS = 800

export class OpenDraft<T extends object> {
  /** What the fields of the editor are bound to. */
  values: T
  status = $state<'' | 'saving' | 'saved' | 'error'>('')
  #saved: T
  #etag: string
  #target: DraftTarget<T>
  #timer: ReturnType<typeof setTimeout> | undefined
  #last: Promise<unknown> = Promise.resolve()
  #busy = 0

  constructor(values: T, etag: string, target: DraftTarget<T>) {
    this.values = $state(values)
    this.#saved = { ...values }
    this.#etag = etag
    this.#target = target
  }

  #changes(): Partial<T> {
    return changedFields(this.#saved, $state.snapshot(this.values) as T)
  }

  /** Is there something that is not saved yet? */
  get dirty(): boolean {
    return Object.keys(this.#changes()).length > 0
  }

  /** The user typed something. */
  touch() {
    clearTimeout(this.#timer)
    // While a save is on its way, even the old value may be a change.
    if (!this.dirty && this.#busy === 0) {
      this.status = ''
      return
    }
    this.status = 'saving'
    this.#timer = setTimeout(() => void this.flush(), DELAY_MS)
  }

  /** Save what is not saved yet.  `false` if that failed. */
  flush(): Promise<boolean> {
    clearTimeout(this.#timer)
    return this.#inTurn(() => this.#save())
  }

  /** Change the item by other means than the editor (move, star).  The
   *  user's text is saved first; `false` if that failed. */
  change(write: (etag: string) => Promise<string>): Promise<boolean> {
    clearTimeout(this.#timer)
    return this.#inTurn(async () => {
      if (!(await this.#save())) return false
      this.#etag = await write(this.#etag)
      return true
    })
  }

  #inTurn<R>(job: () => Promise<R>): Promise<R> {
    this.#busy += 1
    const done = this.#last.then(job).finally(() => (this.#busy -= 1))
    this.#last = done.catch(() => {})
    return done
  }

  /** The item is gone. */
  discard() {
    clearTimeout(this.#timer)
    this.values = { ...this.#saved }
  }

  /** The item as a sync found it.  What the user is changing stays. */
  refresh(values: T, etag: string) {
    if (etag === this.#etag || this.#busy > 0 || this.dirty) return
    this.#saved = { ...values }
    this.values = { ...values }
    this.#etag = etag
  }

  async #save(): Promise<boolean> {
    const changes = this.#changes()
    if (Object.keys(changes).length === 0) {
      this.status = ''
      return true
    }
    this.status = 'saving'
    try {
      try {
        this.#etag = await this.#target.save(changes, this.#etag)
      } catch (e) {
        if (!isEtagMismatch(e)) throw e
        const newer = await this.#target.onconflict()
        if (newer === null) {
          this.discard()
          this.status = ''
          return true
        }
        this.#etag = await this.#target.save(changes, newer)
      }
    } catch (e) {
      console.warn('saving a draft failed:', e)
      this.status = 'error'
      return false
    }
    this.#saved = { ...this.#saved, ...changes }
    // The user may have gone on typing; the next save is on its way then.
    if (!this.dirty) {
      this.status = 'saved'
      setTimeout(() => {
        if (this.status === 'saved') this.status = ''
      }, 1500)
    }
    return true
  }
}

/** For the script of a view: save the open draft while the user types,
 *  and the rest of it when the view or the window closes. */
export function autosave<T extends object>(open: () => OpenDraft<T> | null) {
  $effect(() => {
    const draft = open()
    if (!draft) return
    $state.snapshot(draft.values)
    untrack(() => draft.touch())
  })
  const done = onSaveWork(async () => (await untrack(open)?.flush()) ?? true)
  onDestroy(() => {
    void untrack(open)
      ?.flush()
      .then((saved) => {
        if (!saved) alert(m.draft_not_saved())
      })
    done()
  })
}

/** Save the open draft before another item takes its place.  `false`:
 *  that failed, and the user wants to keep it open. */
export async function mayLeave(draft: OpenDraft<object> | null): Promise<boolean> {
  return !draft || (await draft.flush()) || confirm(m.draft_discard_confirm())
}
