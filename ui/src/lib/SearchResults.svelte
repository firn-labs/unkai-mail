<script lang="ts">
  /**
   * SearchResults — the hits in the search panel.
   *
   * Runs `search_emails` against the local FTS5 index, then offers
   * a "Search server too" button for when the user suspects the mail
   * they want isn't cached (e.g. old archive messages they've never
   * opened on this machine).
   *
   * Each hit has a highlighted snippet
   * rendered from `<mark>` the backend inserted around matches.
   */

  import { untrack } from 'svelte'
  import { escapeHtml } from './mailHtml'
  import * as api from './api'
  import type { SearchScope, SearchFilters } from './SearchPanel.svelte'
  import { formatError } from './errors'
  import { isSameMessage, messageKey, type MessageRef } from './messageRef'
  import { isArchive } from './archives'
  import Avatar from './Avatar.svelte'
  import { parseFromHeader, senderLabel } from './fromHeader'
  import Icon from './Icon.svelte'
  import { folderRolesStore } from './folderRolesStore.svelte'
  import { m } from '../paraglide/messages'
  import { getLocale } from '../paraglide/runtime'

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
    /** The accounts that are searched. */
    accountIds: string[]
    /** The only folder that is searched, if it is only one.  Otherwise the
     *  hits say where they are. */
    currentFolder?: string
    query: string
    scope: SearchScope
    filters: SearchFilters
    selected: MessageRef | null
    onselect: (mail: MessageRef) => void
  }
  let {
    accountIds,
    currentFolder,
    query,
    scope,
    filters,
    selected,
    onselect,
  }: Props = $props()

  /** An archive has no server to ask (#658). */
  const archived = $derived(accountIds.every(isArchive))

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
  /** Where the server search goes on in each account, null before the first
   *  page.  An account that was searched to the end isn't in it. */
  let serverCursors = new Map<string, api.mail.SearchPosition[] | null>()
  /** Folders the server refused to search. */
  let failedFolders = $state<string[]>([])
  /** An account whose server couldn't be searched, while others could. */
  let serverError = $state('')

  const accountKey = $derived(accountIds.join(' '))
  // Every hit says in which folder it is.
  $effect(() => {
    void accountKey
    untrack(() => folderRolesStore.loadMissing(accountIds))
  })
  // A new search starts from scratch, with the server button on offer.
  $effect(() => {
    void [query, scope, filters, accountKey]
    searchNo += 1
    serverSearched = false
    serverSearching = false
    loadingServerOlder = false
    serverOlderExhausted = false
    serverCursors = new Map(untrack(() => accountIds).map((id) => [id, null]))
    failedFolders = []
    serverError = ''
    void runLocal(searchNo)
  })

  async function runLocal(no: number) {
    error = ''
    // Without a query the panel shows the operators instead.
    if (!query.trim()) {
      hits = []
      loading = false
      return
    }
    loading = true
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
    const asked = [...serverCursors]
    const answers = await Promise.allSettled(
      asked.map(([accountId, continueAt]) =>
        api.mail.searchServer({
          accountId,
          folder: scope.folder,
          query,
          continueAt,
          limit: SERVER_PAGE_SIZE,
        }),
      ),
    )
    if (no !== searchNo) return
    const refused = answers.find((a) => a.status === 'rejected')
    if (refused && answers.every((a) => a.status === 'rejected')) throw refused.reason

    const seen = new Set(hits.map(messageKey))
    const found: SearchHit[] = []
    answers.forEach((answer, i) => {
      const accountId = asked[i][0]
      if (answer.status === 'rejected') {
        // One server that is away doesn't hide what the others found.
        console.warn('search_server failed:', answer.reason)
        serverCursors.delete(accountId)
        serverError = formatError(answer.reason) || m.search_results_server_failed()
        return
      }
      const page = answer.value
      if (page.next.length > 0) serverCursors.set(accountId, page.next)
      else serverCursors.delete(accountId)
      failedFolders = [...failedFolders, ...page.failed_folders]
      for (const s of page.envelopes) {
        const hit = {
          accountId,
          folder: s.folder,
          uid: s.uid,
          from: s.from,
          subject: s.subject,
          date: s.date,
          isRead: s.is_read,
          isStarred: s.is_starred,
          hasAttachments: false,
          snippet: '',
        }
        if (!seen.has(messageKey(hit))) found.push(hit)
      }
    })
    serverOlderExhausted = serverCursors.size === 0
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
      return d.toLocaleTimeString(getLocale(), { hour: '2-digit', minute: '2-digit' })
    }
    return d.toLocaleDateString(getLocale(), { month: 'short', day: 'numeric' })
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
      .replace(/&lt;mark&gt;/g, '<mark>')
      .replace(/&lt;\/mark&gt;/g, '</mark>')
  }
</script>

{#if serverError}
  <p class="flex-none px-[18px] pt-3 uk-sm text-warn" role="status">{serverError}</p>
{/if}
{#if failedFolders.length > 0}
  <div class="flex-none px-[18px] pt-3 uk-sm text-warn" role="status">
    {m.search_failed_folders({ folders: failedFolders.join(', ') })}
  </div>
{/if}

<div class="min-h-0 flex-1 overflow-y-auto px-2" onscroll={onListScroll}>
  {#if error}
    <p class="p-4 text-err">{error}</p>
  {:else if !loading && hits.length === 0}
    <!-- Without a word about where was searched, "nothing found" would be
         misleading: the server may have mail that was never opened here. -->
    <div class="uk-empty">
      {#if !query.trim() || archived}
        <p>{m.search_results_none()}</p>
      {:else if serverSearched}
        <p>{m.search_results_none_anywhere()}</p>
      {:else}
        <p class="text-ink font-medium">{m.search_results_none_cached_title()}</p>
        <p class="mx-auto max-w-md pt-1">{m.search_results_none_cached_body()}</p>
      {/if}
    </div>
  {:else}
    <p class="uk-sm uk-m px-2.5 pb-1.5 pt-3" aria-live="polite">
      {loading ? m.search_results_searching() : m.search_results_count({ count: hits.length })}
    </p>
    {#each hits as hit (messageKey(hit))}
      {const from = $derived(senderLabel(parseFromHeader(hit.from)) || m.mail_unknown_sender())}
      <button
        class={['uk-mi min-h-[56px]! py-1.5', isSameMessage(selected, hit) && 'bg-soft']}
        onclick={() => onselect({ accountId: hit.accountId, folder: hit.folder, uid: hit.uid })}
      >
        <Avatar displayName={from} size={34} />
        <span class="uk-grow uk-col">
          <span class="uk-el {hit.isRead ? 'font-medium' : 'font-semibold'}">
            {hit.subject || m.mail_no_subject()}
          </span>
          <span class="uk-el uk-sm uk-m">
            {from}{#if hit.folder !== currentFolder}, {folderRolesStore.nameOf(hit.accountId, hit.folder)}{/if}{#if hit.snippet}
              <!-- Trusted: see safeSnippet(). -->
              <span class="uk-s2 snippet pl-2">{@html safeSnippet(hit.snippet)}</span>
            {/if}
          </span>
        </span>
        {#if hit.hasAttachments}
          <span class="uk-m" title={m.search_results_attachment()}><Icon name="attachment" size={14} /></span>
        {/if}
        <span class="uk-sm uk-m flex-none">{formatDate(hit.date)}</span>
      </button>
    {/each}
    {#if loadingServerOlder}
      <p class="uk-sm uk-m flex items-center justify-center gap-2 p-3">
        <Icon name="loading" size={14} />
        {m.search_results_loading_older()}
      </p>
    {:else if serverSearched && serverOlderExhausted}
      <p class="uk-sm uk-m p-3 text-center">{m.search_results_end()}</p>
    {/if}
  {/if}
</div>

{#if query.trim() && !serverSearched && !archived}
  <div class="uk-r flex-none flex-wrap justify-between px-[18px] py-2.5">
    <span class="uk-sm uk-m">{m.search_only_local()}</span>
    <button
      class="uk-btn sml"
      disabled={serverSearching}
      title={m.search_results_server_title()}
      onclick={runServer}
    >
      {#if serverSearching}<Icon name="loading" size={14} />{/if}
      {serverSearching ? m.search_results_server_searching() : m.search_results_server_button()}
    </button>
  </div>
{/if}

<style>
  .snippet :global(mark) {
    border-radius: 3px;
    background: var(--uk-new-soft);
    color: var(--uk-ink);
    padding: 0 2px;
  }
</style>
