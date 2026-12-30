<script lang="ts">
  /**
   * NextcloudFileBrowser — the inner "browse Nextcloud" UI shared by
   * the modal picker (`NextcloudFilePicker`) and the sidebar-routed
   * full-pane view (`FilesView`).
   *
   * Owns the *browse* concerns and nothing else:
   *   - account loading + selection (only shown when N > 1)
   *   - folder navigation + breadcrumbs
   *   - listing + sort (folders first, natural sort within each group)
   *   - multi-select (unless `pickFolderMode` hides the checkboxes)
   *   - inline "+ New folder" with validation
   *
   * Action buttons (Attach / Share / Send via mail / …) are rendered
   * by the parent — the parent is the only one that knows what should
   * happen when the user commits a selection. We expose enough state
   * via `bind:`-able props for that footer to be smart.
   *
   * # Bindable state
   *
   *   bind:accountId    — currently active account id ('' = none)
   *   bind:currentPath  — folder we're currently looking at ('/' = root)
   *   bind:selected     — Set of paths the user has ticked
   *   bind:entries      — current folder's children (for content_type lookup)
   *   bind:accounts     — list of NC accounts (so the parent can detect
   *                       "no accounts connected" without re-fetching)
   *   bind:error        — last error string ('' = none) — parent renders
   *                       it wherever it wants
   */

  import type { Snippet } from 'svelte'
  import * as api from './api'
  import { isNextcloudSource } from './ncSources'
  import { formatError } from './errors'
  import Icon from './Icon.svelte'
  import { formatDay } from './relativeTime'
  import Select from './Select.svelte'
  import NcPreview from './NcPreview.svelte'
  import { m } from '../paraglide/messages'
  import { getLocale } from '../paraglide/runtime'

  interface NextcloudCapabilities {
    version?: string | null
    talk: boolean
    files: boolean
    caldav: boolean
    carddav: boolean
  }
  export interface NextcloudAccount {
    id: string
    server_url: string
    username: string
    display_name?: string | null
    capabilities?: NextcloudCapabilities | null
  }
  export interface FileEntry {
    name: string
    path: string
    is_dir: boolean
    size: number | null
    content_type: string | null
    modified: string | null
  }

  interface Props {
    /** Hide checkboxes — used by the picker's "save here" mode where
        the user is choosing a destination folder, not files. */
    pickFolderMode?: boolean
    accountId?: string
    currentPath?: string
    selected?: Set<string>
    /** Subset of `selected` whose paths are folders.  Tracked
     *  alongside `selected` so the picker can distinguish file
     *  vs. folder selections even when the user has navigated
     *  away from the folder where they were ticked.  Without
     *  this, the file/folder count derives only from the
     *  currently-visible `entries` list and lies whenever the
     *  user changes folders mid-selection. */
    selectedDirs?: Set<string>
    entries?: FileEntry[]
    accounts?: NextcloudAccount[]
    error?: string
    /** Optional case-insensitive substring filter applied to the
     *  rendered list only.  `bind:entries` still exposes the full
     *  unfiltered folder listing so the parent's action footer
     *  (file/folder counts, content_type lookup) doesn't have to
     *  care about whether the user is searching. */
    filterQuery?: string
    /** Buttons at the end of the path row.  Without them, the browser
     *  shows its own for a new folder. */
    actions?: Snippet
  }
  let {
    pickFolderMode = false,
    accountId = $bindable(''),
    currentPath = $bindable('/'),
    selected = $bindable(new Set<string>()),
    selectedDirs = $bindable(new Set<string>()),
    entries = $bindable<FileEntry[]>([]),
    accounts = $bindable<NextcloudAccount[]>([]),
    error = $bindable(''),
    filterQuery = '',
    actions,
  }: Props = $props()

  /** Filtered view of `entries` for rendering.  Matches by basename
   *  case-insensitively; folders match the same way so the user can
   *  drill into a subfolder by name without leaving the search.
   *  Empty query short-circuits to the full list. */
  const visibleEntries = $derived.by(() => {
    const q = filterQuery.trim().toLowerCase()
    if (!q) return entries
    return entries.filter((e) => e.name.toLowerCase().includes(q))
  })

  let loading = $state(false)
  /** Per-`${accountId}::${path}` cache of folder listings.
   *  Re-visiting a folder during the same picker session
   *  (very common while ticking files across folders) is now
   *  synchronous — no blank flash, no IPC.  Stale data is
   *  refreshed in the background so the user sees additions
   *  / removals without having to manually reload. */
  const FOLDER_CACHE = new Map<string, FileEntry[]>()
  function folderCacheKey(p: string): string {
    return `${accountId}::${p}`
  }
  function sortEntries(list: FileEntry[]) {
    // Folders first, then files.  Within each group, natural
    // sort so numbered names (1, 2, 9, 10, 11) come out the
    // way humans expect — matches the NC web UI ordering.
    list.sort((a, b) => {
      if (a.is_dir !== b.is_dir) return a.is_dir ? -1 : 1
      return a.name.localeCompare(b.name, undefined, {
        numeric: true,
        sensitivity: 'base',
      })
    })
  }
  // "+ New folder" inline input — hidden until the user clicks the
  // button. Driven by component state so we can validate and show
  // errors inline rather than via a blocking `prompt()`.
  let creatingFolder = $state(false)
  let newFolderName = $state('')
  let creatingFolderInFlight = $state(false)
  let newFolderInput = $state<HTMLInputElement | null>(null)
  $effect(() => {
    if (creatingFolder && newFolderInput) {
      newFolderInput.focus()
    }
  })

  $effect(() => {
    loadAccounts()
  })

  async function loadAccounts() {
    try {
      // Files browsing is a Nextcloud feature — skip generic-DAV /
      // local sources (#413).
      const list = (
        await api.nextcloud.getNextcloudAccounts()
      ).filter(isNextcloudSource)
      accounts = list
      if (list.length === 1 && !accountId) {
        accountId = list[0].id
        await loadFolder('/')
      }
    } catch (e) {
      error = formatError(e) || m.shares_view_load_accounts_error()
    }
  }

  export async function selectAccount(id: string) {
    accountId = id
    selected = new Set()
    selectedDirs = new Set()
    await loadFolder('/')
  }

  let lastLoad = 0
  async function loadFolder(path: string) {
    if (!accountId) return
    error = ''
    const mine = ++lastLoad
    const cacheKey = folderCacheKey(path)
    const cached = FOLDER_CACHE.get(cacheKey)
    if (cached) {
      // Cached — paint immediately, refresh in the background.
      // Re-visiting a folder during the same picker session is
      // synchronous, no blank flash and no spinner.  If the
      // server-side listing has changed since the last visit
      // the background refresh below silently updates entries.
      entries = cached
      currentPath = path
      loading = false
    } else {
      // First visit — clear entries so the breadcrumb and the
      // list stay in sync.  Showing the previous folder's
      // entries under a new breadcrumb path is more confusing
      // than a brief loading state.
      entries = []
      currentPath = path
      loading = true
    }
    try {
      const list = await api.nextcloud.listNextcloudFiles({
        ncId: accountId,
        path,
      })
      sortEntries(list)
      FOLDER_CACHE.set(cacheKey, list)
      // The user may be in another folder or account by now.
      if (mine === lastLoad) entries = list
    } catch (e) {
      if (mine === lastLoad) error = formatError(e) || m.nextcloud_files_list_failed()
    } finally {
      if (mine === lastLoad) loading = false
    }
  }

  // Breadcrumb segments — each one is a clickable jump back up the
  // tree.
  let breadcrumbs = $derived.by(() => {
    const segs = currentPath.split('/').filter(Boolean)
    const out: { label: string; path: string }[] = [{ label: m.nextcloud_files_home(), path: '/' }]
    let acc = ''
    for (const s of segs) {
      acc += '/' + s
      out.push({ label: s, path: acc })
    }
    return out
  })

  function onEntryClick(entry: FileEntry) {
    if (entry.is_dir) {
      loadFolder(entry.path)
    } else if (!pickFolderMode) {
      // In folder-pick mode files aren't selectable — they're shown
      // only as a preview of what's already in the destination folder.
      toggleSelected(entry.path, entry.is_dir)
    }
  }

  function toggleSelected(path: string, isDir: boolean) {
    // Svelte 5 Sets need reassignment to trigger reactivity.
    const next = new Set(selected)
    const nextDirs = new Set(selectedDirs)
    if (next.has(path)) {
      next.delete(path)
      nextDirs.delete(path)
    } else {
      next.add(path)
      if (isDir) nextDirs.add(path)
    }
    selected = next
    selectedDirs = nextDirs
  }

  function formatSize(bytes: number | null): string {
    if (bytes == null) return ''
    const units = ['B', 'KB', 'MB', 'GB', 'TB']
    const step = bytes < 1024 ? 0 : Math.min(units.length - 1, Math.floor(Math.log2(bytes) / 10))
    const size = bytes / 1024 ** step
    return `${size.toLocaleString(getLocale(), { maximumFractionDigits: size < 10 && step > 0 ? 1 : 0 })} ${units[step]}`
  }

  function navigateTo(path: string) {
    loadFolder(path)
  }

  export function startCreateFolder() {
    newFolderName = ''
    error = ''
    creatingFolder = true
  }

  /** Loads the open folder again, past the cache. */
  export function refresh(): Promise<void> {
    FOLDER_CACHE.delete(folderCacheKey(currentPath))
    return loadFolder(currentPath)
  }

  function cancelCreateFolder() {
    creatingFolder = false
    newFolderName = ''
  }

  /**
   * Create the folder named in `newFolderName` inside `currentPath`,
   * refresh the listing, and pre-select the new folder so the parent's
   * "Share as link" / "Send via mail" footer button immediately
   * targets it.
   */
  async function confirmCreateFolder() {
    const trimmed = newFolderName.trim()
    if (!trimmed) {
      error = m.nextcloud_files_name_required()
      return
    }
    // Names with path separators would silently change which folder
    // the create lands in — block here rather than let the server
    // return a confusing 409.
    if (trimmed.includes('/') || trimmed.includes('\\')) {
      error = m.nextcloud_files_name_invalid()
      return
    }
    creatingFolderInFlight = true
    error = ''
    try {
      const base = currentPath.endsWith('/') ? currentPath : `${currentPath}/`
      const fullPath = `${base}${trimmed}`
      await api.nextcloud.createNextcloudDirectory({
        ncId: accountId,
        path: fullPath,
      })
      creatingFolder = false
      newFolderName = ''
      // Invalidate the parent's cached listing so loadFolder
      // re-fetches and shows the new directory.
      FOLDER_CACHE.delete(folderCacheKey(currentPath))
      await loadFolder(currentPath)
      const folderPath = `${fullPath}/`
      const next = new Set(selected)
      next.add(folderPath)
      selected = next
      selectedDirs = new Set(selectedDirs).add(folderPath)
    } catch (e) {
      error = formatError(e) || m.sidebar_folder_create_failed()
    } finally {
      creatingFolderInFlight = false
    }
  }
</script>

{#if accounts.length > 0 && accountId}
  <div class="uk-bar">
    <nav class="uk-r uk-grow min-w-0 gap-1.5! overflow-hidden" aria-label={m.files_view_path()}>
      {#each breadcrumbs as crumb, i (crumb.path)}
        {#if i > 0}<span class="uk-m flex-none"><Icon name="caret-right" size={14} /></span>{/if}
        {#if i === breadcrumbs.length - 1}
          <b class="uk-h2 uk-el" aria-current="page">{crumb.label}</b>
        {:else}
          <button class="uk-lnk uk-el shrink-[3]" onclick={() => navigateTo(crumb.path)}>{crumb.label}</button>
        {/if}
      {/each}
    </nav>
    {#if actions}
      {@render actions()}
    {:else if !creatingFolder}
      <button class="uk-btn sml q" title={m.files_view_new_folder_title()} onclick={startCreateFolder}>
        <Icon name="add-folder" size={16} />
        {m.files_view_new_folder()}
      </button>
    {/if}
  </div>
{/if}
{#if error}
  <div class="uk-note err mx-5 mt-4" role="alert"><span class="uk-tx">{error}</span></div>
{/if}

<div class="uk-scr uk-tw">
  {#if accounts.length === 0}
    <p class="uk-empty">{@html m.shares_view_no_account_html()}</p>
  {:else if !accountId}
    <div class="uk-empty uk-col items-center gap-3">
      <p>{m.shares_view_account_placeholder()}</p>
      <Select
        class="w-72 max-w-full"
        ariaLabel={m.shares_view_account_label()}
        value={accountId}
        placeholder={m.shares_view_account_placeholder()}
        options={accounts.map((a) => ({ value: a.id, label: `${a.display_name ?? a.username} (${a.server_url})` }))}
        onchange={(v) => void selectAccount(v)}
      />
    </div>
  {:else}
    <table class="uk-tb min-w-[480px]">
      <thead>
        <tr>
          <th scope="col" class={pickFolderMode ? '' : 'pl-[46px]!'}>{m.files_view_col_name()}</th>
          <th scope="col" class="w-[20%]">{m.files_view_col_modified()}</th>
          <th scope="col" class="w-[14%] text-right!">{m.files_view_col_size()}</th>
        </tr>
      </thead>
      <tbody>
        {#if creatingFolder}
          <tr>
            <th scope="row" colspan="3">
              <span class="uk-r">
                <span class={['uk-ft', !pickFolderMode && 'ml-[34px]']}><Icon name="files" size={18} /></span>
                <input
                  class="uk-fld max-w-[320px]"
                  bind:this={newFolderInput}
                  bind:value={newFolderName}
                  placeholder={m.nextcloud_files_new_placeholder()}
                  aria-label={m.nextcloud_files_new_name()}
                  onkeydown={(e) => {
                    if (e.key === 'Enter') void confirmCreateFolder()
                    else if (e.key === 'Escape') {
                      e.stopPropagation()
                      cancelCreateFolder()
                    }
                  }}
                />
                <button class="uk-btn sml pri" disabled={creatingFolderInFlight || !newFolderName.trim()} onclick={confirmCreateFolder}>
                  {creatingFolderInFlight ? m.files_view_create_folder_confirming() : m.files_view_create_folder_confirm()}
                </button>
                <button class="uk-btn sml q" disabled={creatingFolderInFlight} onclick={cancelCreateFolder}>
                  {m.files_view_create_folder_cancel()}
                </button>
              </span>
            </th>
          </tr>
        {/if}
        {#each visibleEntries as entry (entry.path)}
          {const checked = $derived(selected.has(entry.path))}
          <tr>
            <th scope="row">
              <span class="uk-r min-w-0 gap-3.5!">
                {#if !pickFolderMode}
                  <button
                    type="button"
                    class="uk-cb"
                    role="checkbox"
                    aria-checked={checked}
                    aria-label={checked ? m.nextcloud_files_deselect({ name: entry.name }) : m.nextcloud_files_select({ name: entry.name })}
                    onclick={() => toggleSelected(entry.path, entry.is_dir)}
                  >
                    <Icon name="check" size={14} />
                  </button>
                {/if}
                <!-- In a folder picker files only show what is there. -->
                <button
                  class="uk-r min-w-0 flex-1 gap-3.5! rounded-lg text-start"
                  disabled={pickFolderMode && !entry.is_dir}
                  onclick={() => onEntryClick(entry)}
                >
                  {#if entry.is_dir}
                    <span class="uk-ft"><Icon name="files" size={18} /></span>
                  {:else}
                    <NcPreview {accountId} path={entry.path} contentType={entry.content_type} filename={entry.name} />
                  {/if}
                  <span class="uk-el">{entry.name}</span>
                </button>
              </span>
            </th>
            <td><span class="uk-s2">{entry.modified ? formatDay(new Date(entry.modified)) : ''}</span></td>
            <td class="text-right"><span class="uk-s2 whitespace-nowrap">{entry.is_dir ? m.files_view_folder() : formatSize(entry.size)}</span></td>
          </tr>
        {/each}
      </tbody>
    </table>
    {#if loading}
      <p class="uk-empty">{m.shell_loading()}</p>
    {:else if entries.length === 0}
      <p class="uk-empty">{m.nextcloud_files_empty()}</p>
    {:else if visibleEntries.length === 0}
      <p class="uk-empty">{m.files_view_no_matches()}</p>
    {/if}
  {/if}
</div>
