<script lang="ts">
  /**
   * NextcloudFilePicker — modal wrapper around `NextcloudFileBrowser`.
   *
   * Two callers today, both via Compose:
   *   - **Attach mode** (default): the user picks files; we download
   *     each one and hand the bytes back via `onpicked`.
   *   - **Share-as-link mode** (when `onlinks` is set): the user picks
   *     files or folders; we ask the server to mint public share URLs
   *     and return them via `onlinks`.
   *   - **Folder-pick mode** (when `onpickfolder` is set): the user
   *     navigates the tree and picks the *current* folder as a target
   *     (used by "Save attachment to Nextcloud").
   *
   * The browse UI itself lives in `NextcloudFileBrowser` so the
   * sidebar-routed `FilesView` can reuse it without dragging in modal
   * chrome or attach-specific actions.
   */

  import * as api from './api'
  import DownloadList from './DownloadList.svelte'
  import { NextcloudDownloads, type DownloadedFile } from './nextcloudDownloads.svelte'
  import { formatError } from './errors'
  import Icon from './Icon.svelte'
  import { m } from '../paraglide/messages'
  import NextcloudFileBrowser, {
    type FileEntry,
    type NextcloudAccount,
  } from './NextcloudFileBrowser.svelte'
  import NextcloudShareDialog, {
    type ShareLink,
  } from './NextcloudShareDialog.svelte'

  interface Props {
    /** Called when the user attaches the selected files as bytes. */
    onpicked: (attachments: DownloadedFile[]) => void
    /**
     * Called when the user shares the selected files as public links.
     * Optional — callers that don't want the share action just leave
     * it undefined and the button won't render.
     */
    onlinks?: (links: ShareLink[]) => void
    /**
     * If set, the picker switches to **folder-pick mode**: the user
     * navigates the tree and picks the *current folder* as a
     * destination (the per-file checkboxes and Attach/Share buttons
     * are hidden, and a "Save here" button appears in the footer).
     */
    onpickfolder?: (accountId: string, folderPath: string) => void
    /**
     * Optional human-readable label that gets attached to every
     * share created from this picker (#91).  Compose passes the
     * mail's recipient string so each share lands in Nextcloud's
     * "Shared with others" list under "who got this link" rather
     * than the default auto-generated name.  Empty / undefined
     * leaves Nextcloud's auto-naming intact.
     */
    shareLabel?: string
    onclose: () => void
  }
  let {
    onpicked,
    onlinks,
    onpickfolder,
    shareLabel,
    onclose,
  }: Props = $props()

  let pickFolderMode = $derived(onpickfolder != null)

  /**
   * Esc handler for the picker (#192).  Wired via
   * `<svelte:window onkeydown>` in the template.  Two-stage:
   * if the share-prompt sub-modal is open, Esc closes that
   * first (matching the existing input-level handler).
   * Otherwise Esc closes the whole picker via `onclose()`.
   * Inert while `sharing` is in flight so the user can't bail
   * mid-OCS-call and end up with a half-created share.
   */
  function onPickerKeydown(e: KeyboardEvent) {
    if (e.key !== 'Escape') return
    if (sharing) return
    if (shareTarget) {
      e.preventDefault()
      shareTarget = null
      return
    }
    e.preventDefault()
    onclose()
  }

  // Bound from the inner browser — we read these to drive the footer
  // buttons and the download/share actions.
  let accountId = $state('')
  let currentPath = $state('/')
  let selected = $state<Set<string>>(new Set())
  /** Subset of `selected` whose paths are folders.  Tracked
   *  alongside `selected` so file vs. folder counts stay
   *  accurate even after the user navigates to a different
   *  folder mid-selection. */
  let selectedDirs = $state<Set<string>>(new Set())
  let entries = $state<FileEntry[]>([])
  let accounts = $state<NextcloudAccount[]>([])
  let error = $state('')

  const downloads = new NextcloudDownloads()
  // Snapshot of the selection at the moment "Share as link" was
  // clicked — toggling the file tree behind the dialog can't change
  // what gets shared.  The dialog component owns its own form state
  // (password / permissions / expiry); we hand off paths +
  // hasFolders and wait for `onresolve` / `oncancel`.
  let shareTarget = $state<{
    paths: string[]
    hasFolders: boolean
  } | null>(null)
  // True while the share dialog is mounted — used by the picker's
  // own buttons + Esc handler to stay inert while the user is
  // mid-share-flow.  The actual in-flight IPC state lives inside
  // the dialog; from the picker's perspective "dialog open" is
  // close enough — the dialog backdrop blocks any clicks anyway.
  let sharing = $derived(shareTarget !== null)

  // Selection split by entry type. Folders can be shared as public
  // links but not attached as bytes (Nextcloud has no zip-folder
  // endpoint, so there's nothing meaningful to download). The footer
  // uses these counts to label and disable buttons appropriately.
  // Selection split is computed straight off the two
  // bindable sets, so it stays correct across folder
  // navigation: selectedDirs always contains *every* folder
  // ever ticked, not just ones currently rendered.
  let selectedFileCount = $derived(selected.size - selectedDirs.size)

  async function attachSelected() {
    // Pull from `selected` / `selectedDirs` directly so files
    // ticked in folders the user has since navigated away from
    // still get downloaded.  Filtering by the current `entries`
    // list (the previous behaviour) silently dropped them.
    const filePaths = [...selected].filter((p) => !selectedDirs.has(p))
    if (filePaths.length === 0) return
    error = ''
    try {
      onpicked(await downloads.run(accountId, filePaths, entries))
      onclose()
    } catch (e) {
      error = formatError(e) || m.nextcloud_file_picker_download_failed()
    }
  }

  /** Open the share dialog instead of jumping straight to OCS.
      The dialog lets the user opt into a password, permissions
      bitmask, and expiry before any link is minted — no way to
      forget those gates, no need to delete + recreate a share
      if the user changes their mind mid-click. */
  function shareSelected() {
    if (selected.size === 0 || !onlinks) return
    // `selectedDirs` is the source of truth for "is any of the
    // ticked paths a folder" — survives folder navigation.
    shareTarget = {
      paths: Array.from(selected),
      hasFolders: selectedDirs.size > 0,
    }
    error = ''
  }

  /** Dialog resolved with freshly-minted share links.  Hand them
      off to the Compose caller and close the picker. */
  function onShareResolved(links: ShareLink[]) {
    shareTarget = null
    onlinks?.(links)
    onclose()
  }
</script>

<svelte:window onkeydown={onPickerKeydown} />

<div class="uk-veil dim" role="dialog" aria-modal="true" aria-labelledby="nc-picker-title">
  <div class="uk-dlg h-[min(680px,85vh,var(--uk-dlg-h))] w-[min(760px,100%)]! gap-0! overflow-hidden p-0!">
    <header class="uk-r px-5 pt-4 pb-1">
      <h2 class="uk-sm uk-m uk-grow" id="nc-picker-title">
        {pickFolderMode ? m.nextcloud_file_picker_title_save() : m.nextcloud_file_picker_title_attach()}
      </h2>
      <button class="uk-ib t" title={m.nextcloud_file_picker_close()} aria-label={m.nextcloud_file_picker_close()} onclick={onclose}>
        <Icon name="close" size={16} />
      </button>
    </header>

    <NextcloudFileBrowser
      {pickFolderMode}
      bind:accountId
      bind:currentPath
      bind:selected
      bind:selectedDirs
      bind:entries
      bind:accounts
      bind:error
    />
    <DownloadList {downloads} />

    <footer class="uk-r flex-none px-5 py-3.5 shadow-[inset_0_1px_0_var(--uk-line)]">
      <span class="uk-sm uk-m uk-grow uk-el">
        {#if pickFolderMode}
          {m.nextcloud_file_picker_saving_to({ path: currentPath })}
        {:else if selected.size === 0}
          {m.nextcloud_file_picker_none_selected()}
        {:else}
          {m.files_view_selected({ count: selected.size })}
        {/if}
      </span>
      <button class="uk-btn q" onclick={onclose}>{m.nextcloud_file_picker_cancel()}</button>
      {#if pickFolderMode}
        <button
          class="uk-btn pri"
          disabled={!accountId}
          title={m.nextcloud_file_picker_save_here_title()}
          onclick={() => {
            onpickfolder?.(accountId, currentPath)
            onclose()
          }}
        >
          {m.nextcloud_file_picker_save_here()}
        </button>
      {:else}
        {#if onlinks}
          <button
            class="uk-btn"
            disabled={selected.size === 0 || sharing || downloads.busy}
            title={m.nextcloud_file_picker_share_title()}
            onclick={shareSelected}
          >
            <Icon name={sharing ? 'loading' : 'share-links'} size={18} />
            {m.nextcloud_file_picker_share()}
          </button>
        {/if}
        <button
          class="uk-btn pri"
          disabled={selectedFileCount === 0 || downloads.busy || sharing}
          title={selectedFileCount === 0 && selected.size > 0
            ? m.files_view_send_attachment_folders_only_title()
            : m.nextcloud_file_picker_attach_title()}
          onclick={attachSelected}
        >
          <Icon name={downloads.busy ? 'loading' : 'attachment'} size={18} />
          {downloads.busy ? m.files_view_send_attachment_downloading() : m.nextcloud_file_picker_attach()}
        </button>
      {/if}
    </footer>
  </div>
</div>

<!-- Share dialog (password / permissions / expiry).  Sits over the
     picker's own modal (z-70 vs z-60) so dismissing it returns
     focus to the picker without unmounting the selection. -->
<NextcloudShareDialog
  open={shareTarget !== null}
  accountId={accountId}
  paths={shareTarget?.paths ?? []}
  hasFolders={shareTarget?.hasFolders ?? false}
  shareLabel={shareLabel}
  zIndex={70}
  onresolve={onShareResolved}
  oncancel={() => (shareTarget = null)}
/>
