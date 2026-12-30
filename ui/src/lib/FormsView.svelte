<script lang="ts">
  /**
   * FormsView — sidebar-routed full-pane Nextcloud Forms manager (#572).
   *
   * Lists every form of the user in a table, to
   *
   *   - create a new form (title here, questions in the Nextcloud
   *     editor which opens in an in-app window)
   *   - copy the public link (minting a link share if the form has
   *     none yet)
   *   - share the link in a new mail
   *   - open the form editor (click the title → in-app window;
   *     the open-link button → system browser)
   *   - delete the form
   *
   * # Why we don't cache forms
   *
   * The list is small and lives on the server; a form edited in the
   * web UI would leave a cache stale.  Same rationale as SharesView:
   * fetch on demand + a slow timer, no SQLite layer.
   *
   * # Why question editing stays in Nextcloud
   *
   * The Forms web editor already handles question types, ordering,
   * validation, and results.  Re-implementing that inside a mail
   * client would be a large surface for little gain, so Unkai creates
   * the shell and hands the editor to the user in a popout window
   * (the same `openExternalPopout` the share-document viewer uses).
   */

  import * as api from './api'
  import type { NextcloudFormRow } from './api/types'
  import type { ComposeInitial } from './Compose.svelte'
  import { openExternalPopout } from './standalonePopoutWindow'
  import { useNextcloudSource } from './nextcloudSource.svelte'
  import { formatDay } from './relativeTime'
  import { formatError } from './errors'
  import Badge from './Badge.svelte'
  import Icon from './Icon.svelte'
  import FilesNav, { type FilesAreaProps } from './FilesNav.svelte'
  import SearchInput from './SearchInput.svelte'
  import { m } from '../paraglide/messages'

  interface Props extends FilesAreaProps {
    /** Open Compose with a form-invite card in the body. */
    oncompose: (initial: ComposeInitial) => void
  }
  const { oncompose, areas, ongo }: Props = $props()

  const source = useNextcloudSource({
    everyMs: 60_000,
    clear: () => (forms = []),
    refresh: (background) => refresh({ silent: background }),
    onerror: (e) => (error = formatError(e) || m.forms_view_load_accounts_error()),
  })
  const accounts = $derived(source.accounts)
  const accountId = $derived(source.accountId)
  let forms = $state<NextcloudFormRow[]>([])
  let loading = $state(false)
  let error = $state('')
  let searchQuery = $state('')
  const filteredForms = $derived.by(() => {
    const q = searchQuery.trim().toLowerCase()
    if (!q) return forms
    return forms.filter(
      (f) =>
        f.title.toLowerCase().includes(q) ||
        f.description.toLowerCase().includes(q),
    )
  })

  async function refresh(opts: { silent?: boolean } = {}) {
    if (!accountId) return
    const sameAccount = source.watch()
    const isCurrent = source.watchList()
    if (!opts.silent) {
      loading = true
      error = ''
    }
    try {
      const list = await api.nextcloud.listNextcloudForms({ ncId: accountId })
      // Most recently edited first — the form the user is working
      // on right now is the one they want on top.
      list.sort((a, b) => b.last_updated - a.last_updated)
      if (isCurrent()) forms = list
    } catch (e) {
      if (!opts.silent && sameAccount()) error = formatError(e) || m.forms_view_load_error()
    } finally {
      if (!opts.silent && sameAccount()) loading = false
    }
  }

  function displayTitle(f: NextcloudFormRow): string {
    return f.title.trim() || m.forms_view_untitled()
  }

  /** Forms' `FORM_STATE_*`: 0 active, 1 closed, 2 archived. */
  function stateBadge(f: NextcloudFormRow): { label: string; tone: 'warning' | 'neutral' } | null {
    if (f.state === 1) return { label: m.forms_view_state_closed(), tone: 'warning' }
    if (f.state === 2) return { label: m.forms_view_state_archived(), tone: 'neutral' }
    return null
  }

  // ── Public link: resolve (mint on demand) ───────────────────
  // A form created in the web UI may have no link share yet.  The
  // backend's `ensure` call returns the existing link or mints one;
  // we patch the row so the chip flips without a full refresh.
  async function resolveLink(row: NextcloudFormRow): Promise<string> {
    if (row.public_url) return row.public_url
    const url = await api.nextcloud.ensureNextcloudFormLink({
      ncId: row.nc_id,
      formId: row.id,
    })
    source.wrote()
    forms = forms.map((f) => (f.id === row.id && f.nc_id === row.nc_id ? { ...f, public_url: url } : f))
    return url
  }

  let copiedId = $state<number | null>(null)
  let copyingId = $state<number | null>(null)
  let copiedTimer: number | null = null
  async function copyLink(row: NextcloudFormRow) {
    if (copyingId) return
    copyingId = row.id
    try {
      const url = await resolveLink(row)
      await navigator.clipboard.writeText(url)
      copiedId = row.id
      if (copiedTimer) window.clearTimeout(copiedTimer)
      copiedTimer = window.setTimeout(() => {
        copiedId = null
      }, 1600)
    } catch (e) {
      error = formatError(e) || m.forms_view_copy_error()
    } finally {
      copyingId = null
    }
  }

  let sharingId = $state<number | null>(null)
  async function shareInMail(row: NextcloudFormRow) {
    if (sharingId) return
    sharingId = row.id
    try {
      const url = await resolveLink(row)
      oncompose({
        subject: displayTitle(row),
        formLink: { title: displayTitle(row), url },
      })
    } catch (e) {
      error = formatError(e) || m.forms_view_copy_error()
    } finally {
      sharingId = null
    }
  }

  // ── Open ────────────────────────────────────────────────────
  // Title click opens the owner-side editor in an in-app window
  // (same surface the share-document viewer uses, so the user's NC
  // session carries over).  The open-link button hands the same URL
  // to the system browser for people who prefer it.
  function openEditor(row: NextcloudFormRow) {
    openExternalPopout('form', row.edit_url, {
      title: displayTitle(row),
      width: 1200,
      height: 800,
    })
  }

  function openInBrowser(row: NextcloudFormRow) {
    void api.system.openUrl({ url: row.edit_url })
  }

  // ── Delete ──────────────────────────────────────────────────
  let deletingId = $state<number | null>(null)
  async function deleteForm(row: NextcloudFormRow) {
    const ok = window.confirm(m.forms_view_delete_confirm({ name: displayTitle(row) }))
    if (!ok) return
    deletingId = row.id
    try {
      await api.nextcloud.deleteNextcloudForm({ ncId: row.nc_id, formId: row.id })
      source.wrote()
      forms = forms.filter((f) => f.id !== row.id || f.nc_id !== row.nc_id)
    } catch (e) {
      error = formatError(e) || m.forms_view_delete_error()
    } finally {
      deletingId = null
    }
  }

  // ── Create modal ────────────────────────────────────────────
  // Title only: the questions belong to the Nextcloud editor, which
  // opens right after the shell is created.
  let showCreate = $state(false)
  let createTitle = $state('')
  let creating = $state(false)
  let createError = $state('')

  function openCreate() {
    createTitle = ''
    createError = ''
    creating = false
    showCreate = true
  }

  function cancelCreate() {
    if (creating) return
    showCreate = false
  }

  async function commitCreate() {
    if (!accountId || creating) return
    creating = true
    createError = ''
    try {
      const row = await api.nextcloud.createNextcloudForm({
        ncId: accountId,
        title: createTitle.trim(),
      })
      source.wrote()
      forms = [row, ...forms]
      showCreate = false
      openEditor(row)
    } catch (e) {
      createError = formatError(e) || m.forms_view_create_error()
    } finally {
      creating = false
    }
  }

  function onCreateKeydown(e: KeyboardEvent) {
    if (!showCreate) return
    if (e.key === 'Escape' && !creating) {
      e.preventDefault()
      cancelCreate()
    } else if (e.key === 'Enter' && !creating) {
      e.preventDefault()
      void commitCreate()
    }
  }
</script>

<svelte:window onkeydown={onCreateKeydown} />

<FilesNav
  area="forms"
  {areas}
  {ongo}
  {accounts}
  {accountId}
  onselect={(id) => void source.select(id)}
  create={{ label: m.forms_view_new_form(), disabled: !accountId, onclick: openCreate }}
/>

<main class="uk-sheet flex-col">
  <div class="uk-bar">
    <h1 class="uk-h2 uk-grow uk-el">{m.forms_view_title()}</h1>
    <SearchInput bind:value={searchQuery} placeholder={m.forms_view_search_placeholder()} class="uk-hide-s w-[220px]" />
    <button
      class="uk-ib"
      disabled={!accountId || loading}
      title={loading ? m.forms_view_refreshing() : m.forms_view_refresh_title()}
      aria-label={loading ? m.forms_view_refreshing() : m.forms_view_refresh_title()}
      onclick={() => refresh()}
    >
      <Icon name={loading ? 'loading' : 'refresh'} size={18} />
    </button>
  </div>
  {#if error}
    <div class="uk-note err mx-5 mt-4" role="alert"><span class="uk-tx">{error}</span></div>
  {/if}
  <div class="uk-scr uk-tw">
    {#if accounts.length === 0}
      <p class="uk-empty">{@html m.forms_view_no_account_html()}</p>
    {:else if loading && forms.length === 0}
      <p class="uk-empty">{m.forms_view_loading()}</p>
    {:else if forms.length === 0}
      <p class="uk-empty">{m.forms_view_empty()}</p>
    {:else if filteredForms.length === 0}
      <p class="uk-empty">{m.forms_view_no_matches()}</p>
    {:else}
      <table class="uk-tb min-w-[860px]">
        <thead>
          <tr>
            <th scope="col" class="w-[30%]">{m.forms_view_col_form()}</th>
            <th scope="col" class="w-[11%] text-right!">{m.forms_view_col_responses()}</th>
            <th scope="col" class="w-[19%]">{m.forms_view_col_link()}</th>
            <th scope="col" class="w-[15%]">{m.forms_view_col_edited()}</th>
            <th scope="col" class="w-[25%]"><span class="uk-vh">{m.table_actions()}</span></th>
          </tr>
        </thead>
        <tbody>
          {#each filteredForms as row (row.id)}
            {const badge = $derived(stateBadge(row))}
            <tr>
              <th scope="row">
                <span class="uk-col min-w-0">
                  <span class="uk-r">
                    <button class="uk-el rounded text-start hover:underline" title={m.forms_view_open_editor_title()} onclick={() => openEditor(row)}>
                      {displayTitle(row)}
                    </button>
                    {#if badge}<Badge label={badge.label} tone={badge.tone} />{/if}
                  </span>
                  {#if row.description}<span class="uk-sm uk-m uk-el">{row.description}</span>{/if}
                </span>
              </th>
              <td class="text-right"><span title={m.forms_view_submissions({ count: row.submission_count ?? 0 })}>{row.submission_count ?? 0}</span></td>
              <td><span class="uk-sm uk-s2">{row.public_url ? m.forms_view_link_set() : m.forms_view_link_none()}</span></td>
              <td><span class="uk-sm uk-s2">{row.last_updated ? formatDay(new Date(row.last_updated * 1000)) : ''}</span></td>
              <td>
                <span class="uk-r justify-end gap-0.5!">
                  <button class="uk-btn sml" disabled={copyingId === row.id} title={m.forms_view_copy_title()} onclick={() => void copyLink(row)}>
                    {copiedId === row.id ? m.forms_view_copied() : m.forms_view_copy_link()}
                  </button>
                  <button
                    class="uk-ib"
                    disabled={sharingId === row.id}
                    title={m.forms_view_share_mail_title()}
                    aria-label={m.forms_view_share_mail()}
                    onclick={() => void shareInMail(row)}
                  >
                    <Icon name={sharingId === row.id ? 'loading' : 'email-envelope'} size={18} />
                  </button>
                  <button class="uk-ib" title={m.forms_view_open_browser_title()} aria-label={m.forms_view_open_browser()} onclick={() => openInBrowser(row)}>
                    <Icon name="open-link" size={18} />
                  </button>
                  <button
                    class="uk-ib d"
                    disabled={deletingId === row.id}
                    title={m.forms_view_delete_title()}
                    aria-label={m.forms_view_delete()}
                    onclick={() => void deleteForm(row)}
                  >
                    <Icon name={deletingId === row.id ? 'loading' : 'trash'} size={18} />
                  </button>
                </span>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
  </div>
</main>

{#if showCreate}
  <div
    class="uk-veil dim"
    role="dialog"
    aria-modal="true"
    aria-labelledby="forms-create-heading"
    tabindex="-1"
    onmousedown={(e) => {
      if (e.target === e.currentTarget && !creating) cancelCreate()
    }}
  >
    <div class="uk-dlg">
      <div class="uk-col gap-0.5">
        <h2 class="uk-h2" id="forms-create-heading">{m.forms_create_title()}</h2>
        <p class="uk-sm uk-m">{m.forms_create_hint()}</p>
      </div>
      <div class="uk-col gap-1.5">
        <label class="uk-lab" for="forms-create-title">{m.forms_create_name_label()}</label>
        <!-- svelte-ignore a11y_autofocus -->
        <input
          id="forms-create-title"
          class="uk-fld"
          placeholder={m.forms_create_name_placeholder()}
          bind:value={createTitle}
          disabled={creating}
          autofocus
        />
      </div>
      {#if createError}
        <div class="uk-note err" role="alert"><span class="uk-tx">{createError}</span></div>
      {/if}
      <div class="uk-r justify-end">
        <button class="uk-btn q" disabled={creating} onclick={cancelCreate}>{m.forms_create_cancel()}</button>
        <button class="uk-btn pri" disabled={creating} onclick={() => void commitCreate()}>{m.forms_create_submit()}</button>
      </div>
    </div>
  </div>
{/if}
