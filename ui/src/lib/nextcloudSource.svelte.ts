/**
 * The Nextcloud account a view shows, and when it asks for news.
 *
 * Notes, Tasks, Talk, Forms and Shares all work the same: find the
 * accounts, show one, ask again every so often, stop when the view
 * closes.  Answers can arrive after the user has moved on to another
 * account, so every call takes `watch()` before it waits and asks it
 * afterwards.
 */

import { onMount } from 'svelte'
import * as api from './api'
import type { NextcloudAccount } from './api'
import { isNextcloudSource } from './ncSources'

interface Options {
  everyMs: number
  /** Another account comes up: drop what belongs to the last one. */
  clear: () => void
  /** Fill the view.  `background` is the timer: no spinner, no error. */
  refresh: (background: boolean) => Promise<void>
  /** The accounts could not be loaded. */
  onerror: (e: unknown) => void
}

export class NextcloudSource {
  accounts = $state.raw<NextcloudAccount[]>([])
  accountId = $state('')
  #options: Options
  #timer: ReturnType<typeof setInterval> | undefined
  #writes = 0
  #closed = false

  constructor(options: Options) {
    this.#options = options
  }

  async start(): Promise<void> {
    let found: NextcloudAccount[]
    try {
      found = (await api.nextcloud.getNextcloudAccounts()).filter(isNextcloudSource)
    } catch (e) {
      this.#options.onerror(e)
      return
    }
    if (this.#closed) return
    this.accounts = found
    if (found.length > 0) await this.select(found[0].id)
  }

  async select(accountId: string): Promise<void> {
    if (accountId === this.accountId || this.#closed) return
    this.accountId = accountId
    this.#options.clear()
    clearInterval(this.#timer)
    this.#timer = setInterval(() => void this.#options.refresh(true), this.#options.everyMs)
    await this.#options.refresh(false)
  }

  close() {
    this.#closed = true
    clearInterval(this.#timer)
  }

  /** Is the account of now still on screen when the answer is there? */
  watch(): () => boolean {
    const accountId = this.accountId
    return () => !this.#closed && this.accountId === accountId
  }

  /** The same for a whole list.  If something was written meanwhile, the
   *  list may be older than that, and the next one will do. */
  watchList(): () => boolean {
    const sameAccount = this.watch()
    const writes = this.#writes
    return () => sameAccount() && this.#writes === writes
  }

  /** Call this after every change on the server. */
  wrote() {
    this.#writes += 1
  }
}

/** For the script of a view. */
export function useNextcloudSource(options: Options): NextcloudSource {
  const source = new NextcloudSource(options)
  onMount(() => {
    void source.start()
    return () => source.close()
  })
  return source
}
