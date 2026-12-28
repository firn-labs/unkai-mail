<script lang="ts">
  /**
   * SearchResults — replaces MailList when a search is active.
   *
   * Runs `search_emails` against the local FTS5 index, then offers
   * a "Search server too" button for when the user suspects the mail
   * they want isn't cached (e.g. old archive messages they've never
   * opened on this machine).
   *
   * Hit rows look like mail-list rows plus a highlighted snippet
   * rendered from `<mark>` the backend inserted around matches.
   */

  import { escapeHtml } from './mailHtml'
  import * as api from './api'
  import type { SearchScope, SearchFilters } from './SearchBar.svelte'
  import { formatError } from './errors'
  import { isSameMessage, messageKey, type MessageRef } from './messageRef'
  import { isArchive } from './archives'
  import Icon from './Icon.svelte'
  import { m } from '../paraglide/messages'

  interface SearchHit {
    accountId: string
    folder: string
    uid: number
    from: string
    subject: string
    date: string
    isRead: boolean
    isStarred: boolean
    hasAttachments: boolean
    snippet: string
  }

  interface Props {
    accountId: string
    /** The open folder.  Hits from others show theirs. */
    currentFolder: string
    query: string
    scope: SearchScope
    filters: SearchFilters
    selected: MessageRef | null
    onselect: (mail: MessageRef) => void
  }
  let {
    accountId,
    currentFolder,
    query,
    scope,
    filters,
    selected,
    onselect,
  }: Props = $props()

  /** An archive has no server to ask (#658). */
  const archived = $derived(isArchive(accountId))

  let hits = $state<SearchHit[]>([])
  let loading = $state(false)
  let error = $state('')
  let serverSearching = $state(false)
  let serverSearched = $state(false)

  // Server-side infinite-scroll state (#194 follow-up). Only the
  // server path paginates — local FTS5 returns up to 200 hits in
  // one round which is plenty. Once "Search server too" has been
  // clicked, scrolling near the bottom auto-loads the next batch
  // of older server-side matches.
  const SERVER_PAGE_SIZE = 100
  let loadingServerOlder = $state(false)
  let serverOlderExhausted = $state(false)

  /** Counts the searches, so an answer to an earlier one is dropped. */
  let searchNo = 0
  /** Where the server search goes on, null before the first page. */
  let serverCursor: api.mail.SearchPosition[] | null = null
  /** Folders the server refused to search. */
  let failedFolders = $state<string[]>([])

  // A new search starts from scratch, with the server button on offer.
  $effect(() => {
    void [query, scope, filters, accountId]
    searchNo += 1
    serverSearched = false
    serverSearching = false
    loadingServerOlder = false
    serverOlderExhausted = false
    serverCursor = null
    failedFolders = []
    void runLocal(searchNo)
  })

  async function runLocal(no: number) {
    loading = true
    error = ''
    try {
      const result = await api.mail.searchEmails({ query, scope, filters })
      if (no === searchNo) hits = result
    } catch (e: any) {
      if (no !== searchNo) return
      error = formatError(e) || m.search_results_failed()
      hits = []
    } finally {
      if (no === searchNo) loading = false
    }
  }

  /** The next page of matches on the server.  Local hits stay: they
   *  come with a snippet. */
  async function searchServer() {
    const no = searchNo
    const searched = accountId
    const page = await api.mail.searchServer({
      accountId: searched,
      folder: scope.folder,
      query,
      continueAt: serverCursor,
      limit: SERVER_PAGE_SIZE,
    })
    if (no !== searchNo) return
    serverCursor = page.next
    serverOlderExhausted = page.next.length === 0
    failedFolders = [...failedFolders, ...page.failed_folders]

    const seen = new Set(hits.map(messageKey))
    const found = page.envelopes
      .map((s) => ({
        accountId: searched,
        folder: s.folder,
        uid: s.uid,
        from: s.from,
        subject: s.subject,
        date: s.date,
        isRead: s.is_read,
        isStarred: s.is_starred,
        hasAttachments: false,
        snippet: '',
      }))
      .filter((hit) => !seen.has(messageKey(hit)))
    hits = [...hits, ...found].sort(
      (a, b) => new Date(b.date).getTime() - new Date(a.date).getTime(),
    )
  }

  async function runServer() {
    if (!query.trim() || serverSearching) return
    const no = searchNo
    serverSearching = true
    try {
      await searchServer()
      if (no === searchNo) serverSearched = true
    } catch (e: any) {
      if (no === searchNo) error = formatError(e) || m.search_results_server_failed()
    } finally {
      if (no === searchNo) serverSearching = false
    }
  }

  /** Called by the scroll handler once there was a server search. */
  async function loadServerOlder() {
    if (!serverSearched || loadingServerOlder || serverOlderExhausted) return
    const no = searchNo
    loadingServerOlder = true
    try {
      await searchServer()
    } catch (e) {
      console.warn('search_server failed:', e)
    } finally {
      if (no === searchNo) loadingServerOlder = false
    }
  }

  /** How far above the bottom we trigger the next "load older
   *  server matches" round. Generous (~2 viewports' worth) so
   *  the network round-trip lands before the user actually
   *  scrolls into the unloaded region. Mirrors MailList's
   *  PAGER_PREFETCH_PX. */
  const PAGER_PREFETCH_PX = 1500

  /** Scroll handler — fires `loadServerOlder` as soon as the
   *  user is within `PAGER_PREFETCH_PX` of the bottom of the
   *  results list. No-op until the user has clicked "Search
   *  server too" at least once. */
  function onListScroll(e: Event) {
    const el = e.currentTarget as HTMLDivElement
    const distanceFromBottom = el.scrollHeight - el.scrollTop - el.clientHeight
    if (distanceFromBottom < PAGER_PREFETCH_PX) {
      void loadServerOlder()
    }
  }

  /** Eager prefetch after the user kicks off "Search server
   *  too" (#194 follow-up): as soon as that first server round
   *  lands, fire one more `loadServerOlder` in the background
   *  so the user can scroll past the first 100 results without
   *  ever hitting a "Loading older server matches…" pause.
   *  Subsequent pages keep coming via the scroll-based trigger.
   *  Reset on every fresh query so each search has its own
   *  prefetch lifecycle. */
  let serverPrefetchedFor = $state<string | null>(null)
  $effect(() => {
    // Re-key on the user's query + folder so each fresh search
    // gets its own prefetch round.
    const key = `${query}::${scope.folder ?? ''}`
    if (!serverSearched) return
    if (loadingServerOlder) return
    if (serverOlderExhausted) return
    if (hits.length === 0) return
    if (serverPrefetchedFor === key) return
    serverPrefetchedFor = key
    void loadServerOlder()
  })

  function formatDate(iso: string): string {
    const d = new Date(iso)
    const now = new Date()
    const sameDay = d.toDateString() === now.toDateString()
    if (sameDay) {
      return d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })
    }
    return d.toLocaleDateString([], { month: 'short', day: 'numeric' })
  }

  /** The backend already wraps matches in `<mark>…</mark>`. We emit
   *  the snippet as trusted HTML so the highlighting renders. The
   *  snippet never comes from user input directly — it's extracted
   *  by FTS5 from a value our own code already stored. No XSS risk
   *  as long as the upstream body/subject is treated safely, but
   *  we still belt-and-suspenders: strip `<` in non-mark positions
   *  by only allowing our known tags through. */
  function safeSnippet(raw: string): string {
    if (!raw) return ''
    // Escape everything, then unescape the marks we emit ourselves.
    return escapeHtml(raw)
      .replace(/&lt;mark&gt;/g, '<mark class="bg-warning-500/30 dark:bg-warning-500/40 rounded-sm px-0.5">')
      .replace(/&lt;\/mark&gt;/g, '</mark>')
  }
</script>

<div class="flex-1 flex flex-col min-w-0">
  <!-- Result count + server fallback button -->
  <div class="px-3 py-1.5 text-xs text-surface-600 dark:text-surface-300 flex items-center justify-between border-b border-surface-100 dark:border-surface-800">
    <span>
      {#if loading}
        {m.search_results_searching()}
      {:else}
        {m.search_results_count({ count: hits.length })}
      {/if}
    </span>
    {#if query.trim() && !serverSearched && !archived}
      <button
        type="button"
        class="text-primary-600 dark:text-primary-300 hover:underline disabled:opacity-50"
        disabled={serverSearching}
        onclick={runServer}
        title={m.search_results_server_title()}
      >
        {serverSearching ? m.search_results_server_searching() : m.search_results_server_button()}
      </button>
    {/if}
  </div>

  {#if failedFolders.length > 0}
    <div class="px-3 py-1.5 text-xs text-warning-600 dark:text-warning-400" role="status">
      {m.search_failed_folders({ folders: failedFolders.join(', ') })}
    </div>
  {/if}

  <div class="flex-1 overflow-y-auto" onscroll={onListScroll}>
    {#if error}
      <div class="p-4 text-sm text-error-500">{error}</div>
    {:else if !loading && hits.length === 0}
      <!-- Empty-state.  When local FTS5 returned no hits and the
           user hasn't yet asked the server, we explain *why*
           (only cached messages were searched) and surface the
           server-search button prominently — without that nudge
           a "no results" outcome can be misleading: the server
           may have matches the cache hasn't seen yet (#194). -->
      <div class="p-8 text-center max-w-md mx-auto">
        {#if !query.trim() || archived}
          <p class="text-sm text-surface-500">{m.search_results_none()}</p>
        {:else if serverSearched}
          <p class="text-sm text-surface-500">{m.search_results_none_anywhere()}</p>
        {:else}
          <div class="inline-flex items-center justify-center w-12 h-12 mb-3 rounded-full bg-surface-200 dark:bg-surface-800 text-surface-500">
            <Icon name="search" size={22} />
          </div>
          <p class="text-base font-medium mb-1">{m.search_results_none_cached_title()}</p>
          <p class="text-sm text-surface-500 mb-4">
            {m.search_results_none_cached_body()}
          </p>
          <button
            type="button"
            class="btn preset-filled-primary-500 inline-flex items-center gap-2"
            disabled={serverSearching}
            onclick={runServer}
          >
            <Icon name={serverSearching ? 'loading' : 'sync'} size={14} />
            {serverSearching ? m.search_results_server_searching() : m.search_results_server_button()}
          </button>
        {/if}
      </div>
    {:else}
      {#each hits as hit (messageKey(hit))}
        <button
          class="w-full text-left px-4 py-3 border-b border-surface-100 dark:border-surface-800 transition-colors
            {isSameMessage(selected, hit)
            ? 'bg-primary-500/10'
            : 'hover:bg-primary-500/10'}"
          onclick={() => onselect({ accountId: hit.accountId, folder: hit.folder, uid: hit.uid })}
        >
          <div class="flex items-center justify-between mb-1">
            <span class="text-sm {!hit.isRead ? 'font-semibold' : 'font-normal'} truncate pr-2">
              {hit.from || m.mail_unknown_sender()}
            </span>
            <span class="text-xs text-surface-500 shrink-0">{formatDate(hit.date)}</span>
          </div>
          <p class="text-sm {!hit.isRead ? 'font-medium' : ''} truncate">
            {hit.subject || m.mail_no_subject()}
          </p>
          {#if hit.snippet}
            <!-- Trusted: see safeSnippet() comment. -->
            <p class="text-xs text-surface-500 mt-0.5 truncate">
              <!-- eslint-disable-next-line -->
              {@html safeSnippet(hit.snippet)}
            </p>
          {/if}
          <div class="flex items-center gap-1 mt-0.5">
            {#if hit.folder !== currentFolder}
              <span class="text-[10px] px-1.5 rounded-sm bg-surface-200 dark:bg-surface-700 text-surface-600 dark:text-surface-300">
                {hit.folder}
              </span>
            {/if}
            {#if hit.hasAttachments}
              <span class="text-[10px]" title={m.search_results_attachment()}>&#x1F4CE;</span>
            {/if}
          </div>
        </button>
      {/each}

      <!-- Server-search infinite-scroll status row (#194 follow-up).
           Only renders once "Search server too" has run and there's
           something to paginate. -->
      {#if loadingServerOlder}
        <div class="px-4 py-3 text-center text-xs text-surface-500 inline-flex items-center justify-center gap-2 w-full">
          <Icon name="loading" size={14} />
          {m.search_results_loading_older()}
        </div>
      {:else if serverSearched && serverOlderExhausted && hits.length > 0}
        <div class="px-4 py-3 text-center text-[11px] text-surface-400 uppercase tracking-wider">
          {m.search_results_end()}
        </div>
      {/if}
    {/if}
  </div>
</div>
