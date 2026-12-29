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
  import DownloadList from './DownloadList.svelte'
  import { NextcloudDownloads } from './nextcloudDownloads.svelte'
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
  /** The folders in `selected`. */
  let selectedDirs = $state<Set<string>>(new Set())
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

  const downloads = new NextcloudDownloads()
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

  // From the selection, not from the open folder: the user can pick files
  // in several folders.
  let selectedFolderCount = $derived(selectedDirs.size)
  let selectedFileCount = $derived(selected.size - selectedDirs.size)

  /** Download every selected file (folders are skipped — Nextcloud has
      no zip-folder endpoint) and open Compose with them pre-attached. */
  async function sendAsAttachment() {
    const filePaths = [...selected].filter((p) => !selectedDirs.has(p))
    if (filePaths.length === 0) return
    error = ''
    try {
      oncompose({ attachments: await downloads.run(accountId, filePaths, entries) })
    } catch (e) {
      error = formatError(e) || m.nextcloud_file_picker_download_failed()
    }
  }

  /** Open the share dialog instead of jumping straight to OCS.
      The dialog lets the user opt into password / permissions /
      expiry before any link is minted. */
  function sendAsLink() {
    if (selected.size === 0) return
    shareTarget = {
      paths: Array.from(selected),
      hasFolders: selectedDirs.size > 0,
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
      bind:selectedDirs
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

    <DownloadList {downloads} />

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
          disabled={selected.size === 0 || sharing || downloads.busy}
          onclick={sendAsLink}
          title={m.files_view_send_link_title()}
        >
          <Icon name={sharing ? 'loading' : 'share-links'} size={14} />
          {sharing ? m.files_view_send_link_sharing() : m.files_view_send_link()}
        </button>
        <button
          class="btn btn-sm preset-filled-primary-500 inline-flex items-center gap-1.5"
          disabled={selectedFileCount === 0 || downloads.busy || sharing}
          onclick={sendAsAttachment}
          title={selectedFileCount === 0 && selectedFolderCount > 0
            ? m.files_view_send_attachment_folders_only_title()
            : m.files_view_send_attachment_title()}
        >
          <Icon name={downloads.busy ? 'loading' : 'attachment'} size={14} />
          {downloads.busy ? m.files_view_send_attachment_downloading() : m.files_view_send_attachment()}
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
