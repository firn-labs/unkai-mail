<script lang="ts">
  /**
   * SearchPanel — the mail search, opened from the top bar or with Ctrl+F.
   *
   * One input, the folder scope, the usual filters and, behind
   * "Advanced", fields for people, subject and dates.  All of them are a
   * query *builder*: they don't run a hidden second search path, they
   * visibly write the operator syntax (`from:alice has:attachment
   * after:2026-07-01`) into the input.  One source of truth, and users
   * learn the syntax by watching the panel write it.  Opening the panel
   * with a query already typed parses it back into the fields.
   *
   * While the input is empty, the panel lists the operators to click.
   * The hits come from the parent as `results`.
   *
   * The folder scope isn't part of the query string — it maps to the
   * `SearchScope` the parent passes to the backend.
   *
   * Escape closes the panel; the parent keeps the query, so opening it
   * again shows the same hits.
   */

  import { onDestroy, onMount, untrack, type Snippet } from 'svelte'
  import Icon from './Icon.svelte'
  import AddressAutocomplete from './AddressAutocomplete.svelte'
  import DateField from './DateField.svelte'
  import { PAST_DAYS } from './dateSuggestions'
  import { folderRolesStore } from './folderRolesStore.svelte'
  import { m } from '../paraglide/messages'

  export type SearchScope = {
    accountId?: string
    folder?: string
    limit?: number
  }

  export type SearchFilters = {
    unreadOnly?: boolean
    flaggedOnly?: boolean
    hasAttachment?: boolean
    dateFrom?: number | null
    dateTo?: number | null
  }

  /** Folder-scope choices surfaced in the popout's dropdown. */
  type ScopeChoice = 'current' | 'allFolders'

  interface Props {
    /** The query of the last search, to go on with it. */
    initialQuery?: string
    /** Whether that search went over all folders. */
    initialAllFolders?: boolean
    /** The hits. */
    results?: Snippet
    onclose: () => void
    /** The folder of the scope "This folder".  Without one, only all
     *  folders can be searched. */
    currentFolder?: string
    /** Search only this account, or all of them. */
    accountId?: string
    /** Debounced fire: user typed or toggled. Null query + clean
     *  filters means "search is inactive, go back to mail list". */
    onsearch: (
      query: string,
      scope: SearchScope,
      filters: SearchFilters,
    ) => void
  }
  let {
    currentFolder,
    accountId,
    onsearch,
    initialQuery = '',
    initialAllFolders = false,
    results,
    onclose,
  }: Props = $props()

  // Only the start: from here on the panel owns them.
  // svelte-ignore state_referenced_locally
  let query = $state(initialQuery)
  // svelte-ignore state_referenced_locally
  let scope = $state<ScopeChoice>(initialAllFolders || !currentFolder ? 'allFolders' : 'current')
  let showAdvanced = $state(false)
  let inputEl: HTMLInputElement | null = $state(null)
  let panelEl: HTMLDivElement | null = $state(null)

  // ── Query builder: parse / rebuild the operator syntax ──────
  //
  // The panel's fields are projections of the query string.  All
  // structured state is $derived from `query` via `parseQuery`;
  // editing a field rebuilds the query via `buildQuery`.  The
  // round-trip is value-preserving (operands with spaces are
  // quoted, quoted operands are unquoted verbatim), so a field
  // re-rendering from the freshly parsed query shows exactly what
  // the user just typed — no cursor jumps, no sync flags.
  //
  // Operators the backend knows but the panel doesn't surface
  // (cc:, body:, in:, on:, and the parser's synonyms) are kept as
  // free text so a rebuild never drops them.

  type BuiltQuery = {
    text: string
    from: string
    to: string
    subject: string
    after: string
    before: string
    unread: boolean
    flagged: boolean
    attachment: boolean
  }

  function unquote(s: string): string {
    if (s.startsWith('"')) {
      return s.endsWith('"') && s.length > 1 ? s.slice(1, -1) : s.slice(1)
    }
    return s
  }

  function parseQuery(q: string): BuiltQuery {
    const out: BuiltQuery = {
      text: '',
      from: '',
      to: '',
      subject: '',
      after: '',
      before: '',
      unread: false,
      flagged: false,
      attachment: false,
    }
    const textParts: string[] = []
    // Token = optional `word:` prefix + operand, where the operand
    // is either a (possibly unterminated) quoted string or a bare
    // word.  Standalone quoted phrases and bare words are free text.
    const re = /([A-Za-z]+):("[^"]*(?:"|$)|[^\s"]*)|("[^"]*(?:"|$))|(\S+)/g
    let match: RegExpExecArray | null
    while ((match = re.exec(q)) !== null) {
      const [full, op, operand] = match
      if (op) {
        const val = unquote(operand ?? '')
        switch (op.toLowerCase()) {
          case 'from':
            out.from = val
            continue
          case 'to':
            out.to = val
            continue
          case 'subject':
            out.subject = val
            continue
          case 'after':
            out.after = val
            continue
          case 'before':
            out.before = val
            continue
          case 'is':
            if (val.toLowerCase() === 'unread') {
              out.unread = true
              continue
            }
            if (val.toLowerCase() === 'flagged') {
              out.flagged = true
              continue
            }
            break // is:read etc. — leave as free text
          case 'has':
            if (val.toLowerCase() === 'attachment') {
              out.attachment = true
              continue
            }
            break
        }
      }
      textParts.push(full)
    }
    out.text = textParts.join(' ')
    return out
  }

  function quoteOperand(v: string): string {
    // Quotes can't nest in the operator grammar — strip them, then
    // wrap iff the operand contains whitespace.
    const clean = v.replace(/"/g, '')
    return /\s/.test(clean) ? `"${clean}"` : clean
  }

  function buildQuery(p: BuiltQuery): string {
    const parts: string[] = []
    if (p.text.trim()) parts.push(p.text.trim())
    const op = (key: string, v: string) => {
      if (v) parts.push(`${key}:${quoteOperand(v)}`)
    }
    op('from', p.from)
    op('to', p.to)
    op('subject', p.subject)
    op('after', p.after)
    op('before', p.before)
    if (p.unread) parts.push('is:unread')
    if (p.flagged) parts.push('is:flagged')
    if (p.attachment) parts.push('has:attachment')
    return parts.join(' ')
  }

  const parsed = $derived(parseQuery(query))

  function updateField(patch: Partial<BuiltQuery>) {
    query = buildQuery({ ...parsed, ...patch })
  }

  // From / To need local mirrors because `AddressAutocomplete`
  // two-way binds its value (typing AND picking a contact both
  // assign it).  The two effects converge instead of looping: a
  // field edit rebuilds `query`, whose re-parse then equals the
  // field, and vice versa — each guard sees equality and stops.
  let advFrom = $state('')
  let advTo = $state('')
  $effect(() => {
    const p = parsed
    untrack(() => {
      if (p.from !== advFrom) advFrom = p.from
      if (p.to !== advTo) advTo = p.to
    })
  })
  $effect(() => {
    const from = advFrom
    const to = advTo
    untrack(() => {
      if (from !== parsed.from || to !== parsed.to) {
        updateField({ from, to })
      }
    })
  })

  // ── Debounced search dispatch ───────────────────────────────
  // 150ms keeps typing fluid while collapsing bursts.  Everything
  // funnels through `query` — panel field edits rebuild it, so one
  // reactive scheduler covers typing and building alike.
  let debounceTimer: ReturnType<typeof setTimeout> | null = null

  function fireSearch() {
    const s: SearchScope = {
      accountId,
      folder: scope === 'current' ? currentFolder : undefined,
      limit: 200,
    }
    // State filters (unread / flagged / attachment) travel as
    // operators inside the query string now — the builder writes
    // is:unread etc. and the backend parser applies them.  The
    // filters argument stays for the parent's contract but is
    // always inactive.
    onsearch(query, s, {})
  }

  function scheduleSearch() {
    if (debounceTimer) clearTimeout(debounceTimer)
    debounceTimer = setTimeout(fireSearch, 150)
  }

  // Reactive scheduler: any time `query` changes (typing, or the builder
  // rebuilding it), debounce a search.
  let firstRun = true
  $effect(() => {
    // Touch the dependency so the effect re-runs on every change.
    void query
    if (firstRun) {
      firstRun = false
      return
    }
    scheduleSearch()
  })

  function onKeydown(e: KeyboardEvent) {
    if (e.key !== 'Enter') return
    if (debounceTimer) clearTimeout(debounceTimer)
    fireSearch()
  }

  function setScope(next: ScopeChoice) {
    scope = next
    if (query.trim()) fireSearch()
  }

  function insertOperator(op: string) {
    const suffix = query.endsWith(' ') || query.length === 0 ? '' : ' '
    query = `${query}${suffix}${op}`
    inputEl?.focus()
  }

  // Escape and a click outside close the panel, unless an inner widget
  // (the contact suggestions) already used the key.
  $effect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !e.defaultPrevented) onclose()
    }
    const onDown = (e: MouseEvent) => {
      const t = e.target as Node | null
      // A target that is no longer in the document was a suggestion that
      // removed itself with the click: inside until proven otherwise.
      if (!t?.isConnected || panelEl?.contains(t)) return
      onclose()
    }
    const timer = setTimeout(() => document.addEventListener('mousedown', onDown), 0)
    document.addEventListener('keydown', onKey)
    return () => {
      clearTimeout(timer)
      document.removeEventListener('mousedown', onDown)
      document.removeEventListener('keydown', onKey)
    }
  })

  onMount(() => {
    inputEl?.focus()
    inputEl?.select()
  })
  onDestroy(() => {
    if (debounceTimer) clearTimeout(debounceTimer)
  })

  // The operators listed while nothing is typed — `insert` is what
  // click-to-insert puts into the query box, `example` the monospace
  // sample, `hint` the localised description (kept as the message fn
  // so the template call picks up the active locale).
  const searchTips = [
    { insert: 'from:', example: 'from:alice', hint: m.search_tip_from },
    {
      insert: 'subject:',
      example: 'subject:"weekly update"',
      hint: m.search_tip_subject,
    },
    {
      insert: 'has:attachment',
      example: 'has:attachment',
      hint: m.search_tip_has_attachment,
    },
    { insert: 'is:unread', example: 'is:unread', hint: m.search_tip_is_unread },
    { insert: 'after:', example: 'after:2026-01-31', hint: m.search_tip_after },
    {
      insert: 'before:',
      example: 'before:2026-01-31',
      hint: m.search_tip_before,
    },
    { insert: 'on:', example: 'on:2026-01-31', hint: m.search_tip_on },
    { insert: 'in:', example: 'in:Sent', hint: m.search_tip_in },
  ]

  const chips = $derived([
    { label: m.search_filter_unread(), on: parsed.unread, flip: () => updateField({ unread: !parsed.unread }) },
    { label: m.search_filter_flagged(), on: parsed.flagged, flip: () => updateField({ flagged: !parsed.flagged }) },
    {
      label: m.search_filter_attachment(),
      on: parsed.attachment,
      flip: () => updateField({ attachment: !parsed.attachment }),
    },
  ])
</script>

<div
  bind:this={panelEl}
  class="uk-menu uk-find-panel gap-0! p-0!"
  role="dialog"
  aria-label={m.shell_search_label()}
>
  <div class="uk-r h-[52px] flex-none pl-4 pr-2 shadow-[inset_0_-1px_0_var(--uk-line)]">
    <Icon name="search" size={18} class="shrink-0 text-muted" />
    <input
      bind:this={inputEl}
      bind:value={query}
      type="text"
      class="uk-bare uk-grow text-base"
      placeholder={m.search_panel_placeholder()}
      aria-label={m.shell_search_label()}
      autocomplete="off"
      spellcheck="false"
      onkeydown={onKeydown}
    />
    <button class="uk-ib t" title={m.search_close()} aria-label={m.search_close()} onclick={onclose}>
      <Icon name="close" size={16} />
    </button>
  </div>

  <div class="uk-r flex-none flex-wrap px-4 py-3">
    {#if currentFolder}
    <span class="uk-seg" role="group" aria-label={m.search_scope_title()}>
      <button
        class={[scope === 'current' && 'on']}
        aria-pressed={scope === 'current'}
        title={m.search_scope_current({ folder: folderRolesStore.nameOf(accountId, currentFolder) })}
        onclick={() => setScope('current')}
      >
        {m.search_scope_this()}
      </button>
      <button
        class={[scope === 'allFolders' && 'on']}
        aria-pressed={scope === 'allFolders'}
        onclick={() => setScope('allFolders')}
      >
        {m.search_scope_all()}
      </button>
    </span>
    {/if}
    {#each chips as chip (chip.label)}
      <button class={['uk-btn sml', chip.on && 'sel']} aria-pressed={chip.on} onclick={chip.flip}>
        {chip.label}
      </button>
    {/each}
    <button
      class="uk-btn sml q ml-auto"
      aria-expanded={showAdvanced}
      title={m.search_adv_toggle()}
      onclick={() => (showAdvanced = !showAdvanced)}
    >
      {m.search_advanced()}
      <Icon name="caret-down" size={14} class={showAdvanced ? 'rotate-180' : ''} />
    </button>
  </div>

  {#if showAdvanced}
    <div class="grid flex-none grid-cols-2 gap-3 px-4 pb-4">
      <div class="uk-lab">
        <label for="search-adv-from">{m.search_adv_from()}</label>
        <AddressAutocomplete
          id="search-adv-from"
          bind:value={advFrom}
          pickMode="replace-address"
          inputClass="uk-fld"
          placeholder={m.search_adv_person_placeholder()}
        />
      </div>
      <div class="uk-lab">
        <label for="search-adv-to">{m.search_adv_to()}</label>
        <AddressAutocomplete
          id="search-adv-to"
          bind:value={advTo}
          pickMode="replace-address"
          inputClass="uk-fld"
          placeholder={m.search_adv_person_placeholder()}
        />
      </div>
      <div class="uk-lab col-span-2">
        <label for="search-adv-subject">{m.search_adv_subject()}</label>
        <input
          id="search-adv-subject"
          type="text"
          class="uk-fld"
          value={parsed.subject}
          oninput={(e) => updateField({ subject: e.currentTarget.value })}
        />
      </div>
      <div class="uk-lab">
        <label for="search-adv-after">{m.search_adv_after()}</label>
        <DateField
          id="search-adv-after"
          value={parsed.after}
          suggestions={PAST_DAYS}
          onchange={(after) => updateField({ after })}
        />
      </div>
      <div class="uk-lab">
        <label for="search-adv-before">{m.search_adv_before()}</label>
        <DateField
          id="search-adv-before"
          value={parsed.before}
          suggestions={PAST_DAYS}
          onchange={(before) => updateField({ before })}
        />
      </div>
    </div>
  {/if}

  <div
    class="flex max-h-[min(440px,var(--uk-h)-260px-var(--uk-win-h))] min-h-0 flex-col overflow-hidden shadow-[inset_0_1px_0_var(--uk-line)]"
  >
    {#if query.trim()}
      {@render results?.()}
    {:else}
      <div class="overflow-y-auto px-2 pb-3 pt-4">
        <p class="uk-sm uk-m px-2 pb-2">{m.search_operators_hint()}</p>
        <div class="grid grid-cols-[repeat(auto-fit,minmax(300px,1fr))] gap-x-3 gap-y-0.5">
          {#each searchTips as tip (tip.example)}
            <button class="uk-mi" onclick={() => insertOperator(tip.insert)}>
              <span class="uk-mono w-[176px] flex-none truncate text-accent-text">{tip.example}</span>
              <span class="uk-sm uk-s2">{tip.hint()}</span>
            </button>
          {/each}
        </div>
      </div>
    {/if}
  </div>
</div>
