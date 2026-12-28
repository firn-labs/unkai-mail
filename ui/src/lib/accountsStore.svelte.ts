/**
 * accountsStore — single source of truth for the mail-account list
 * (#534 cleanup, modeled on `contactsStore.svelte.ts`).
 *
 * The list used to live twice: as component `$state` in App.svelte
 * *and* re-fetched privately inside AccountSettings, kept in sync
 * through an `onaccountschanged` callback. Lifting it into a
 * `.svelte.ts` module gives every consumer the same reactive array —
 * and chunk 4's profile rail switcher (#535) re-loads exactly this
 * store when a window switches profiles.
 *
 * The store owns the *data*; it does not own selection. Which
 * account is active, and what happens to the selected folder when an
 * account disappears, stays App.svelte's concern.
 */

import * as api from './api'
import type { Account } from './api'
import { m } from '../paraglide/messages'

class AccountsStore {
  /** All configured accounts, in backend (insertion) order — the
   *  IconRail and Sidebar sort by `sort_order` themselves. */
  list = $state<Account[]>([])

  /** True until the first load settles; AccountSettings renders its
   *  "Loading accounts..." placeholder off this. */
  loading = $state(true)

  /** Human-readable failure of the last load, '' when it worked. */
  error = $state('')

  /** Deliberately NOT `$state`: `load()` runs synchronously inside
   *  callers' `$effect`s, and reading reactive state there (the old
   *  `this.list.length === 0` check) silently subscribed those
   *  effects to the whole list — App's unlock effect then re-ran on
   *  every list write and yanked the user back to the inbox. A
   *  plain field carries the "first load?" bit without becoming a
   *  dependency. */
  #everLoaded = false

  /** Re-read the account list from the backend. Returns the fresh
   *  list so callers that need it synchronously (App's selection
   *  logic) don't have to re-read `this.list` after awaiting. */
  async load(): Promise<Account[]> {
    this.loading = !this.#everLoaded
    this.error = ''
    try {
      this.list = await api.accounts.getAccounts()
    } catch (e: any) {
      this.error = typeof e === 'string' ? e : (e?.message ?? m.accounts_list_failed())
      throw e
    } finally {
      this.loading = false
      this.#everLoaded = true
    }
    return this.list
  }
}

export const accountsStore = new AccountsStore()

let last: Promise<unknown> = Promise.resolve()

/** Change some fields of an account.  The backend only takes whole
 *  accounts, so this reads the account of now first: the one on screen
 *  may be older than what another window or a debounced save wrote. */
export function changeAccount(id: string, change: Partial<Account>): Promise<void> {
  const saved = last.then(async () => {
    const now = (await api.accounts.getAccounts()).find((a) => a.id === id)
    if (!now) throw new Error(m.accounts_gone())
    await api.accounts.updateAccount({ account: { ...now, ...change } })
    const shown = accountsStore.list.find((a) => a.id === id)
    if (shown) Object.assign(shown, change)
  })
  last = saved.catch(() => {})
  return saved
}
