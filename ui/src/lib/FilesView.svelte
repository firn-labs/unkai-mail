<script lang="ts">
  /**
   * FilesView — sidebar-routed full-pane Nextcloud file browser.
   *
   * The complement to `NextcloudFilePicker` (which only opens from
   * inside Compose). This view is what the user lands on when they
   * click "Nextcloud Files" in the sidebar's Integrations list.
   *
   * # Per-issue actions
   *
   * The two "browser-context" actions issue #53 calls for:
   *   - **Send as link in mail** — works for files *and* folders. We
   *     call `create_nextcloud_share` for each selection and then
   *     open Compose with the resulting URLs pre-rendered into the
   *     body (Compose's existing share-link block).
   *   - **Send as attachment in mail** — files only (Nextcloud has
   *     no zip-folder endpoint). We download each file's bytes and
   *     hand them to Compose as pre-filled `attachments`.
   *
   * Both actions accept a multi-select (the footer counts feed the
   * button labels) so the user can build "one mail, three files"
   * without juggling separate Compose windows.
   */

  import * as api from './api'
  import { formatError } from './errors'
  import Icon from './Icon.svelte'
  import NextcloudFileBrowser, {
    type FileEntry,
    type NextcloudAccount,
  } from './NextcloudFileBrowser.svelte'
  import NextcloudShareDialog, {
    type ShareLink,
  } from './NextcloudShareDialog.svelte'
  import SearchInput from './SearchInput.svelte'
  import type { ComposeInitial } from './Compose.svelte'
  import { m } from '../paraglide/messages'

  interface Attachment {
    filename: string
    content_type: string
    data: Uint8Array<ArrayBuffer>
  }

  interface Props {
    /** Open Compose with the given prefill (attachments / share links).
        Wired by App.svelte to the same handler that drives every other
        Compose entry point. */
    oncompose: (initial: ComposeInitial) => void
  }
  let { oncompose }: Props = $props()

  // Bound from the inner browser. The view's own footer reads these
  // to label/disable buttons and to drive the action commands.
  let accountId = $state('')
  let currentPath = $state('/')
  let selected = $state<Set<string>>(new Set())
  let entries = $state<FileEntry[]>([])
  let accounts = $state<NextcloudAccount[]>([])
  let error = $state('')
  /** Free-text filter against the currently-open folder's listing.
   *  Reset on folder navigation — a search scoped to "Documents/"
   *  is rarely also useful inside "Documents/Photos/", and clearing
   *  on nav matches what users expect from local file explorers. */
  let searchQuery = $state('')
  $effect(() => {
    // Touch currentPath so the effect re-runs on navigation; the
    // assignment clears any in-flight filter.
    void currentPath
    searchQuery = ''
  })

  // Handles published by the inner browser via the callback-ref
  // pattern.  Stored as $state so the header's New folder + Refresh
  // buttons can invoke them; undefined until the browser has
  // mounted, which the button-disabled state below guards against.
  let startCreateFolderRef = $state<(() => void) | undefined>(undefined)
  let refreshRef = $state<(() => Promise<void>) | undefined>(undefined)
  /** True while a header-driven Refresh is in flight — drives the
   *  Refresh button's spinner without leaking into the rest of the
   *  browser's loading semantics (in-folder navigation uses the
   *  browser's own loading state). */
  let refreshing = $state(false)
  async function doRefresh() {
    if (!refreshRef || refreshing) return
    refreshing = true
    try {
      await refreshRef()
    } finally {
      refreshing = false
    }
  }

  let attaching = $state(false)
  // Snapshot of the selection at the moment "New mail with link" was
  // clicked.  The shared `NextcloudShareDialog` owns the form state
  // (password / permissions / expiry); we just hand off paths +
  // hasFolders and wait for `onresolve` / `oncancel`.
  let shareTarget = $state<{
    paths: string[]
    hasFolders: boolean
  } | null>(null)
  // True while the share dialog is mounted.  The dialog blocks
  // clicks behind it via its backdrop, so this just gates the
  // footer buttons + the Esc handler.
  let sharing = $derived(shareTarget !== null)

  let selectedFileCount = $derived.by(() => {
    let n = 0
    for (const e of entries) if (!e.is_dir && selected.has(e.path)) n++
    return n
  })
  let selectedFolderCount = $derived(selected.size - selectedFileCount)

  function basename(path: string): string {
    return path.split('/').filter(Boolean).pop() ?? path
  }

  /** Per-file download status surfaced as a progress strip while
   *  `sendAsAttachment` runs (#160).  Same shape as the one in
   *  NextcloudFilePicker — keys are NC paths, values cycle
   *  pending → downloading → done | failed. */
  type DownloadStatus =
    | { kind: 'pending' }
    | { kind: 'downloading' }
    | { kind: 'done' }
    | { kind: 'failed'; message: string }
  let downloadStatus = $state<Map<string, DownloadStatus>>(new Map())
  function setDownloadStatus(path: string, status: DownloadStatus) {
    const next = new Map(downloadStatus)
    next.set(path, status)
    downloadStatus = next
  }

  /** Download every selected file (folders are skipped — Nextcloud has
      no zip-folder endpoint) and open Compose with them pre-attached. */
  async function sendAsAttachment() {
    const filePaths = entries
      .filter((e) => !e.is_dir && selected.has(e.path))
      .map((e) => e.path)
    if (filePaths.length === 0) return
    attaching = true
    error = ''
    const seeded = new Map<string, DownloadStatus>()
    for (const p of filePaths) seeded.set(p, { kind: 'pending' })
    downloadStatus = seeded
    try {
      // Same parallelisation rationale as the picker: each invoke is
      // an independent task, so this scales with file count rather
      // than serialising.
      const attachments = await Promise.all(
        filePaths.map(async (p) => {
          setDownloadStatus(p, { kind: 'downloading' })
          try {
            const bytes = await api.nextcloud.downloadNextcloudFile({
              ncId: accountId,
              path: p,
            })
            const ct =
              entries.find((e) => e.path === p)?.content_type ??
              'application/octet-stream'
            setDownloadStatus(p, { kind: 'done' })
            return {
              filename: basename(p),
              content_type: ct,
              data: bytes,
            } satisfies Attachment
          } catch (e) {
            setDownloadStatus(p, { kind: 'failed', message: formatError(e) || m.nextcloud_file_picker_failed() })
            throw e
          }
        }),
      )
      oncompose({ attachments })
    } catch (e) {
      error = formatError(e) || m.nextcloud_file_picker_download_failed()
    } finally {
      attaching = false
    }
  }

  /** Open the share dialog instead of jumping straight to OCS.
      The dialog lets the user opt into password / permissions /
      expiry before any link is minted. */
  function sendAsLink() {
    if (selected.size === 0) return
    const hasFolders =
      entries.some((e) => e.is_dir && selected.has(e.path)) ||
      selectedFolderCount > 0
    shareTarget = {
      paths: Array.from(selected),
      hasFolders,
    }
    error = ''
  }

  /** Dialog resolved with freshly-minted share links.  Project the
      result down to the `{filename, url}` shape `ComposeInitial`
      expects and open Compose pre-filled with the link block. */
  function onShareResolved(links: ShareLink[]) {
    shareTarget = null
    oncompose({
      nextcloudLinks: links.map((l) => ({ filename: l.filename, url: l.url })),
    })
  }

  /**
   * Esc handler for the share dialog (#192).  Wired via
   * `<svelte:window onkeydown>` in the template so the key works
   * wherever focus is in the dialog — the dialog's own input-level
   * handler only catches the password field.
   */
  function onSharePromptKeydown(e: KeyboardEvent) {
    if (e.key !== 'Escape') return
    if (!shareTarget) return
    e.preventDefault()
    shareTarget = null
  }
</script>

<svelte:window onkeydown={onSharePromptKeydown} />

<div class="h-full flex flex-col bg-surface-50 dark:bg-surface-900">
  <!-- Stacked header (#522): title above its icon-only actions
       (New folder, Refresh), docked LEFT so the controls stay in
       the viewing angle near the content on wide monitors; search
       centered via the empty right spacer slot.  Same layout as
       SharesView / TalkView / ContactsView so the rail-routed
       integration views all feel like one app.  Icon-only buttons
       follow the canonical CLAUDE.md shape: filled-primary for
       the primary New folder CTA, tonal-surface for the secondary
       Refresh. -->
  <div
    class="flex items-center gap-3 px-6 py-3 border-b glass-panel"
  >
    <div class="flex-1 min-w-0 flex flex-col items-start gap-2">
      <h2 class="text-xl font-semibold truncate">{m.files_view_title()}</h2>
      <div class="flex items-center gap-2 shrink-0">
        <button
          class="btn btn-sm preset-filled-primary-500 inline-flex items-center justify-center"
          disabled={!accountId || !startCreateFolderRef}
          onclick={() => startCreateFolderRef?.()}
          title={m.files_view_new_folder_title()}
          aria-label={m.files_view_new_folder()}
        ><Icon name="add-folder" size={14} /></button>
        <button
          class="btn btn-sm preset-tonal-surface inline-flex items-center justify-center"
          disabled={!accountId || !refreshRef || refreshing}
          onclick={() => void doRefresh()}
          title={refreshing ? m.files_view_refreshing() : m.files_view_refresh_title()}
          aria-label={refreshing ? m.files_view_refreshing() : m.files_view_refresh()}
        ><Icon name={refreshing ? 'loading' : 'refresh'} size={14} /></button>
      </div>
    </div>
    <div class="flex-1 flex justify-center min-w-0">
      <SearchInput
        bind:value={searchQuery}
        placeholder={m.files_view_search_placeholder()}
        class="w-full max-w-md"
      />
    </div>
    <div class="flex-1"></div>
  </div>

  <!-- The shared browser fills the rest. The browser itself owns
       account picking, breadcrumbs, listing, and "+ New folder" — we
       only consume its bound state for the action footer. -->
  <div class="flex-1 min-h-0 flex flex-col">
    <NextcloudFileBrowser
      bind:accountId
      bind:currentPath
      bind:selected
      bind:entries
      bind:accounts
      bind:error
      filterQuery={searchQuery}
      hideInlineNewFolderTrigger
      onstartcreatefolderref={(fn) => (startCreateFolderRef = fn)}
      onrefreshref={(fn) => (refreshRef = fn)}
    />

    {#if error}
      <p class="px-5 py-2 text-sm text-error-500 border-t border-surface-200 dark:border-surface-700">
        {error}
      </p>
    {/if}

    {#if downloadStatus.size > 0 && (attaching || [...downloadStatus.values()].some((s) => s.kind === 'failed'))}
      <!-- Per-file download status strip (#160).  Mirrors the
           NextcloudFilePicker progress UI so the user sees exactly
           which file is being fetched and which (if any) errored. -->
      <!-- Strip ordering (#160): completed rows pile up at the top,
           the active download sits at the bottom, pending rows
           below it.  No scrollbar — the strip grows to fit. -->
      <div class="px-5 py-2 border-t border-surface-200 dark:border-surface-700 space-y-1.5">
        {#each [...downloadStatus].sort((a, b) => {
          const rank = (k: DownloadStatus['kind']) =>
            k === 'done' || k === 'failed' ? 0 : k === 'downloading' ? 1 : 2
          return rank(a[1].kind) - rank(b[1].kind)
        }) as [path, status] (path)}
          <div class="text-xs">
            <div class="flex items-center gap-2">
              <span class="shrink-0 w-4 h-4 flex items-center justify-center">
                {#if status.kind === 'pending'}
                  <span class="w-2 h-2 rounded-full bg-surface-400"></span>
                {:else if status.kind === 'downloading'}
                  <span class="text-primary-500"><Icon name="loading" size={14} /></span>
                {:else if status.kind === 'done'}
                  <span class="text-success-500"><Icon name="success" size={14} /></span>
                {:else}
                  <span class="text-error-500"><Icon name="error" size={14} /></span>
                {/if}
              </span>
              <span class="flex-1 truncate text-surface-700 dark:text-surface-300">{basename(path)}</span>
              {#if status.kind === 'failed'}
                <span class="shrink-0 text-error-500 truncate max-w-[180px]" title={status.message}>{status.message}</span>
              {:else if status.kind === 'done'}
                <span class="shrink-0 text-success-500">{m.nextcloud_file_picker_done()}</span>
              {:else if status.kind === 'downloading'}
                <span class="shrink-0 text-primary-500">{m.files_view_send_attachment_downloading()}</span>
              {:else}
                <span class="shrink-0 text-surface-500">{m.nextcloud_file_picker_queued()}</span>
              {/if}
            </div>
            <!-- Indeterminate per-file bar (#160).  Same component
                 styling as `NextcloudFilePicker` — see the comment
                 there for why we don't drive a real percentage. -->
            <div class="mt-1 ml-6 h-1 rounded-full overflow-hidden bg-surface-200 dark:bg-surface-700 relative">
              {#if status.kind === 'downloading'}
                <span class="nc-indeterminate absolute inset-y-0 left-0 w-1/3 bg-primary-500 rounded-full"></span>
              {:else if status.kind === 'done'}
                <span class="absolute inset-0 bg-success-500"></span>
              {:else if status.kind === 'failed'}
                <span class="absolute inset-0 bg-error-500"></span>
              {/if}
            </div>
          </div>
        {/each}
      </div>
    {/if}

    <!-- Action footer. Both buttons are bulk-aware: select N items and
         the resulting Compose window carries all N attachments / links
         in a single new message. -->
    {#if accounts.length > 0 && accountId}
      <footer class="px-5 py-3 border-t border-surface-200 dark:border-surface-700 flex items-center gap-2">
        <span class="text-xs text-surface-500">
          {#if selected.size === 0}
            {m.files_view_none_selected()}
          {:else if selectedFolderCount === 0}
            {m.nextcloud_file_picker_files_selected({ count: selectedFileCount })}
          {:else if selectedFileCount === 0}
            {m.nextcloud_file_picker_folders_selected({ count: selectedFolderCount })}
          {:else}
            {m.nextcloud_file_picker_both_selected({ files: selectedFileCount, folders: selectedFolderCount })}
          {/if}
        </span>
        <div class="flex-1"></div>
        <!-- Labeled action buttons in the same `btn-sm` +
             `inline-flex items-center gap-1.5` shape the header
             buttons use, so the footer reads as part of one
             button family.  Filled-primary on Attachment marks
             it as the default action; outlined-primary on Link
             keeps the alternative legible without competing.
             Loading-state swaps the leading icon to `loading`
             instead of replacing the whole label with text, so
             the button width doesn't jump while the action is
             in flight. -->
        <button
          class="btn btn-sm preset-outlined-primary-500 inline-flex items-center gap-1.5"
          disabled={selected.size === 0 || sharing || attaching}
          onclick={sendAsLink}
          title={m.files_view_send_link_title()}
        >
          <Icon name={sharing ? 'loading' : 'share-links'} size={14} />
          {sharing ? m.files_view_send_link_sharing() : m.files_view_send_link()}
        </button>
        <button
          class="btn btn-sm preset-filled-primary-500 inline-flex items-center gap-1.5"
          disabled={selectedFileCount === 0 || attaching || sharing}
          onclick={sendAsAttachment}
          title={selectedFileCount === 0 && selectedFolderCount > 0
            ? m.files_view_send_attachment_folders_only_title()
            : m.files_view_send_attachment_title()}
        >
          <Icon name={attaching ? 'loading' : 'attachment'} size={14} />
          {attaching ? m.files_view_send_attachment_downloading() : m.files_view_send_attachment()}
        </button>
      </footer>
    {/if}
  </div>
</div>

<!-- Share dialog (password / permissions / expiry).  Shared with
     the Compose-side picker — see NextcloudShareDialog.svelte for
     the modal body itself.  z-50 because no other modal sits
     behind this surface. -->
<NextcloudShareDialog
  open={shareTarget !== null}
  accountId={accountId}
  paths={shareTarget?.paths ?? []}
  hasFolders={shareTarget?.hasFolders ?? false}
  zIndex={50}
  onresolve={onShareResolved}
  oncancel={() => (shareTarget = null)}
/>

<style>
  /* Indeterminate per-file progress head (#160).  Animates
     `transform` rather than `left` so the bar keeps ticking
     while the main thread is busy structured-cloning each
     file's bytes when its IPC resolves — `left` is layout-
     driven and stalls the moment the main thread blocks,
     `transform` runs on the GPU compositor. */
  @keyframes nc-indeterminate {
    0% { transform: translateX(-100%); }
    100% { transform: translateX(400%); }
  }
  .nc-indeterminate {
    animation: nc-indeterminate 1.2s linear infinite;
    will-change: transform;
  }
</style>
