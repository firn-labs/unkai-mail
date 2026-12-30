<script lang="ts">
  /**
   * OutboxList — the page of the outbox (#276), with a card for every mail
   * that still has to be sent.
   *
   * The rows are not mails on a server but the local table
   * `outbox_messages`.  With a network a mail leaves it at once and nobody
   * sees it here; else the outbox loop tries again until it works.
   */

  import type { UnlistenFn } from '@tauri-apps/api/event'
  import * as api from './api'
  import { displayFolderName } from './unifiedFolders'
  import OutboxCard from './OutboxCard.svelte'
  import { m } from '../paraglide/messages'

  /** Mirror of the Rust `OutboxRowDto` — fields are camelCase
   *  on the wire (the backend uses
   *  `#[serde(rename_all = "camelCase")]`).  `outgoingJson` and
   *  `repliedToJson` are opaque on the list view; only the
   *  edit-flow consumer parses them. */
  export interface OutboxRowDto {
    id: number
    accountId: string
    fromHeader: string
    toDisplay: string
    subject: string
    queuedAt: number
    attemptCount: number
    lastAttemptAt: number | null
    lastError: string | null
    skipSentCopy: boolean
    outgoingJson: string
    repliedToJson: string | null
  }

  interface Account {
    id: string
    display_name: string
    email: string
  }

  interface Props {
    /** Active account id.  When `unified` is false, the list is
     *  filtered to this account; otherwise every account's
     *  queued rows are shown. */
    accountId: string
    /** Unified-inbox mode — list rows across every account. */
    unified?: boolean
    /** All configured accounts.  Used to render an account-label
     *  chip on each row in unified mode. */
    accounts?: Account[]
    /** Bumped by the parent (App.svelte) on `outbox-updated`
     *  events so the list re-fetches without losing its scroll
     *  position. */
    refreshToken?: number
    onedit: (row: OutboxRowDto) => void
    /** The settings of the same name. */
    autoLoadRemoteImages?: boolean
    linkCheckEnabled?: boolean
  }
  let {
    accountId,
    unified = false,
    accounts = [],
    refreshToken = 0,
    onedit,
    autoLoadRemoteImages = false,
    linkCheckEnabled = true,
  }: Props = $props()

  let rows = $state<OutboxRowDto[]>([])
  let loading = $state(true)
  let error = $state('')
  let unlistenOutbox: UnlistenFn | null = null

  async function load() {
    loading = true
    error = ''
    try {
      const fresh = await (unified
        ? api.compose.listAllOutbox()
        : api.compose.listOutbox({ accountId }))
      rows = fresh
    } catch (e) {
      error = `${e}`
    } finally {
      loading = false
    }
  }

  // Re-fetch when account / unified-mode / explicit refresh
  // signal changes.  `refreshToken` covers the parent-driven
  // bump path; the `outbox-updated` listener below covers the
  // backend-driven case.
  $effect(() => {
    refreshToken
    accountId
    unified
    void load()
  })

  $effect(() => {
    let alive = true
    void (async () => {
      try {
        const u = await api.onAppEvent('outbox-updated', () => {
          if (alive) void load()
        })
        unlistenOutbox = u
      } catch (e) {
        console.warn('listen outbox-updated failed', e)
      }
    })()
    return () => {
      alive = false
      unlistenOutbox?.()
      unlistenOutbox = null
    }
  })

  function accountLabel(id: string): string {
    const a = accounts.find((x) => x.id === id)
    return a?.display_name || a?.email || id
  }

  function rowsHaveErrors(): boolean {
    return rows.some((r) => r.lastError)
  }
</script>

<section class="uk-grow uk-col">
  <div class="uk-lh"><h2>{displayFolderName('Outbox')}</h2></div>
  <div class="uk-scr">
    <div class="mx-auto flex max-w-[808px] flex-col gap-4 px-6 pb-12 pt-1.5">
      {#if error}
        <div class="uk-note err" role="alert"><span class="uk-tx">{error}</span></div>
      {/if}
      {#if loading && rows.length === 0}
        <p class="uk-m">{m.outbox_loading()}</p>
      {:else}
        <p class="uk-s2">
          {rows.length === 0
            ? m.outbox_banner_empty()
            : rowsHaveErrors()
              ? m.outbox_banner_failed({ count: rows.length })
              : m.outbox_banner_in_flight({ count: rows.length })}
        </p>
        {#each rows as row (row.id)}
          <OutboxCard {row} {onedit} {autoLoadRemoteImages} {linkCheckEnabled} accountName={unified ? accountLabel(row.accountId) : ''} />
        {/each}
      {/if}
    </div>
  </div>
</section>
