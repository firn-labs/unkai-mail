<script lang="ts">
  /**
   * FilesView: browse the files of a Nextcloud account and mail them,
   * as public links (files and folders) or as attachments (files only,
   * as Nextcloud has no download of a whole folder here).
   */

  import { untrack } from 'svelte'
  import DownloadList from './DownloadList.svelte'
  import { NextcloudDownloads } from './nextcloudDownloads.svelte'
  import { formatError } from './errors'
  import FilesNav, { type FilesAreaProps } from './FilesNav.svelte'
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

  interface Props extends FilesAreaProps {
    /** Open Compose with the given prefill (attachments / share links).
        Wired by App.svelte to the same handler that drives every other
        Compose entry point. */
    oncompose: (initial: ComposeInitial) => void
    /** Start with the name of a new folder. */
    newFolder?: boolean
  }
  let { oncompose, newFolder = false, areas, ongo }: Props = $props()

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

  let browser = $state<NextcloudFileBrowser>()
  let refreshing = $state(false)
  async function doRefresh() {
    if (!browser || refreshing) return
    refreshing = true
    try {
      await browser.refresh()
    } finally {
      refreshing = false
    }
  }

  let asked = untrack(() => newFolder)
  $effect(() => {
    if (!asked || !accountId || !browser) return
    asked = false
    untrack(() => browser?.startCreateFolder())
  })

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

  /** Escape closes the share dialog, wherever the focus is (#192). */
  function onSharePromptKeydown(e: KeyboardEvent) {
    if (e.key !== 'Escape' || !shareTarget) return
    e.preventDefault()
    shareTarget = null
  }
</script>

<svelte:window onkeydown={onSharePromptKeydown} />

<FilesNav
  area="files"
  {areas}
  {ongo}
  {accounts}
  {accountId}
  onselect={(id) => void browser?.selectAccount(id)}
  create={{ label: m.files_view_new_folder(), disabled: !accountId, onclick: () => browser?.startCreateFolder() }}
/>

<main class="uk-sheet flex-col">
  <h1 class="uk-vh">{m.rail_files()}</h1>
  <NextcloudFileBrowser
    bind:this={browser}
    bind:accountId
    bind:currentPath
    bind:selected
    bind:selectedDirs
    bind:entries
    bind:accounts
    bind:error
    filterQuery={searchQuery}
  >
    {#snippet actions()}
      {#if selected.size > 0}
        <span class="uk-sm uk-s2 pr-1 whitespace-nowrap" aria-live="polite">{m.files_view_selected({ count: selected.size })}</span>
        <button class="uk-btn sml" disabled={sharing || downloads.busy} title={m.files_view_send_link_title()} onclick={sendAsLink}>
          <Icon name="share-links" size={16} />
          {m.files_view_as_link()}
        </button>
        <button
          class="uk-btn sml"
          disabled={selectedFileCount === 0 || downloads.busy || sharing}
          title={selectedFileCount === 0 ? m.files_view_send_attachment_folders_only_title() : m.files_view_send_attachment_title()}
          onclick={sendAsAttachment}
        >
          <Icon name={downloads.busy ? 'loading' : 'attachment'} size={16} />
          {downloads.busy ? m.files_view_send_attachment_downloading() : m.files_view_as_attachment()}
        </button>
        <button
          class="uk-ib"
          title={m.files_view_clear_selection()}
          aria-label={m.files_view_clear_selection()}
          onclick={() => {
            selected = new Set()
            selectedDirs = new Set()
          }}
        >
          <Icon name="close" size={18} />
        </button>
      {/if}
      <SearchInput bind:value={searchQuery} placeholder={m.files_view_search_placeholder()} class="uk-hide-s w-[220px]" />
      <button
        class="uk-ib"
        disabled={!accountId || refreshing}
        title={refreshing ? m.files_view_refreshing() : m.files_view_refresh_title()}
        aria-label={refreshing ? m.files_view_refreshing() : m.files_view_refresh()}
        onclick={() => void doRefresh()}
      >
        <Icon name={refreshing ? 'loading' : 'refresh'} size={18} />
      </button>
    {/snippet}
  </NextcloudFileBrowser>
  <DownloadList {downloads} />
</main>

<NextcloudShareDialog
  open={shareTarget !== null}
  {accountId}
  paths={shareTarget?.paths ?? []}
  hasFolders={shareTarget?.hasFolders ?? false}
  onresolve={onShareResolved}
  oncancel={() => (shareTarget = null)}
/>
