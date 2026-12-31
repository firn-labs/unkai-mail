<script lang="ts">
  /**
   * FolderTree — one account (or local archive) in the sidebar: its name,
   * which opens and closes it, and its folders with everything that can be
   * done to them.
   *
   * Several trees can be open at once.  A closed one costs nothing: it is
   * loaded when it opens.
   */

  import * as api from './api'
  import { anchorRect, cursorAnchor, keepOnScreen } from './coords'
  import { formatError } from './errors'
  import { groupByFolder, type MessageRef } from './messageRef'
  import EmojiPicker from './EmojiPicker.svelte'
  import Icon from './Icon.svelte'
  import { folderGlyph, folderRoles, roleRank, type FolderGlyph } from './folderRole'
  import { buildFolderRows, canHoldMail, isInFolder } from './folderTree'
  import { m } from '../paraglide/messages'
  import { firstArchiveFolder, isArchive } from './archives'

  interface Folder {
    name: string
    delimiter: string | null
    attributes: string[]
    unread_count: number | null
  }

  /** One "folder name contains X → use icon Y" rule, mirror of the
      Rust `FolderIconRule` struct. Carried inside `Account` so the
      sidebar can apply per-account theming without a separate fetch. */
  interface FolderIconRule {
    keyword: string
    icon: string
  }

  /** Slim account row — the name and the folder-icon rules.
      `folder_icon_overrides` is the per-folder picker state: maps
      the full folder path to the user's chosen emoji and beats every
      other icon source when it exists. */
  interface Account {
    id: string
    display_name: string
    email: string
    emoji?: string | null
    folder_icons?: FolderIconRule[]
    folder_icon_overrides?: Record<string, string>
  }

  interface Props {
    account: Account
    open: boolean
    ontoggle: () => void
    /** The folder on screen, `null` while it belongs to another account. */
    selectedFolder: string | null
    /** Unread mail in the inbox, shown while the tree is closed. */
    unread?: number
    /** Mail of this account is being fetched. */
    refreshing?: boolean
    /** Menu of the header, for archives. */
    onheadermenu?: (e: MouseEvent) => void
    /** Bumped by the parent to force a cache-only re-read (manual
     *  refresh, mark-as-read, new-mail signal). */
    refreshToken?: number
    onselectfolder: (name: string) => void
    /** Called after the Sidebar has mutated an account record on
     *  the backend (currently only: `set_folder_icon`). The parent
     *  re-fetches its `accounts` state so the updated overrides
     *  map flows back into the Sidebar's `accounts` prop on the
     *  next render. */
    onaccountschanged?: () => void
    /** Fires after a drag-and-drop move (#89) succeeds.  Parent
     *  uses it to drop the source-folder envelope from `MailList`
     *  and trigger the auto-advance flow (#99) — the moved UID
     *  flows in here so it can pick the next neighbour. */
    onmessagemoved?: (moved: MessageRef) => void
    /** Fires when the optimistic drag-drop move finally errored
     *  on the IMAP side (#174 follow-up).  The cache rows have
     *  been un-tombstoned by the backend, so the parent should
     *  bump `refreshToken` to make MailList re-pull from cache —
     *  the failed rows then reappear.  Optional: when omitted,
     *  failures still show the error banner but the UI stays
     *  out-of-sync until the next manual refresh. */
    onmovesfailed?: () => void
    /** Fires after a bulk folder operation (clear spam / mark all
     *  as read, #483 follow-up) succeeded on the server, carrying
     *  the affected folder's name. The parent uses it to hard-reset
     *  MailList when that folder is the one on screen — the normal
     *  refresh path merges (it never *removes* rows), so without
     *  the reset a cleared folder keeps showing its old messages
     *  until the user switches folders. `kind` says whether rows
     *  were destroyed (`cleared`) or merely reflagged (`allread`)
     *  so the parent knows whether an open message from this
     *  folder must be closed too. */
    onfolderbulkchanged?: (folderName: string, kind: 'cleared' | 'allread') => void
    /** Total queued rows in the local Outbox (#276) across every
     *  account.  When > 0, a synthetic "Outbox" folder is rendered
     *  above the real IMAP folders with this number as its badge —
     *  selecting it routes the MailList to its Outbox variant.
     *  When 0, the synthetic folder is hidden so a healthy install
     *  with nothing queued sees the same sidebar it always did. */
    outboxCount?: number
  }
  let {
    account,
    open,
    ontoggle,
    selectedFolder,
    unread = 0,
    refreshing = false,
    onheadermenu,
    refreshToken = 0,
    onselectfolder,
    onaccountschanged,
    onmessagemoved,
    onmovesfailed,
    onfolderbulkchanged,
    outboxCount = 0,
  }: Props = $props()

  /** Sentinel folder name used to route Outbox selection through
   *  the same `selectedFolder` channel as IMAP folders.  Picked
   *  with a leading underscore so an IMAP server can't return a
   *  real folder that collides — RFC 6855 / RFC 3501 don't
   *  forbid the name, but no production server we'd ship against
   *  uses it.  Kept in this module rather than sprinkled across
   *  files so the constant is the single source of truth. */
  const OUTBOX_FOLDER = 'Outbox'

  const accountId = $derived(account.id)

  /** A local mail archive (#658).  It may have a real folder named
   *  like the Outbox, and deleting a folder takes its mail along. */
  const archived = $derived(isArchive(accountId))

  let folders = $state<Folder[]>([])
  let loading = $state(true)
  let error = $state('')

  // ── Drag-and-drop drop targets (#89) ───────────────────────────
  // Folder rows accept drags from `MailList` carrying our private
  // `application/x-unkai-mail` payload.  `dragOverFolder` drives a
  // subtle highlight on the hovered row.  We swallow drops onto the
  // current source folder (`folder === payload.folder`) so a misfire
  // doesn't trip the IMAP server with a move-to-self request.
  let dragOverFolder = $state<string | null>(null)

  /** Best-effort "is this our drag?" check.  Used to gate the
   *  hover highlight so a generic file drag doesn't paint the
   *  folder.  We deliberately do **not** gate `preventDefault`
   *  on this — see `onFolderDragOver` for why. */
  function isMailDrag(e: DragEvent): boolean {
    // `types` is sometimes a `DOMStringList`, sometimes an
    // array; `Array.from` normalises both shapes so the `.some`
    // call below works either way.
    const types = Array.from(e.dataTransfer?.types ?? [])
    return types.includes('application/x-unkai-mail')
  }

  function onFolderDragOver(e: DragEvent, target: Folder) {
    // The synthetic Outbox folder (#276) is local-only and
    // doesn't exist on the IMAP server, so dropping a mail row
    // onto it has no sensible meaning — `move_messages` would
    // fail with "no such folder".  Reject the drop and skip the
    // hover highlight.  The same goes for a name that only holds
    // subfolders.
    if (!canHoldMail(target) || (!archived && target.name === OUTBOX_FOLDER)) {
      if (e.dataTransfer) e.dataTransfer.dropEffect = 'none'
      return
    }
    // ALWAYS preventDefault so the drop is permitted, regardless
    // of whether we can prove this is our drag.  Several webview
    // engines (Edge WebView2 in particular) hide custom MIME
    // types from `dataTransfer.types` during `dragover` as a
    // privacy feature — the data is only revealed at drop time.
    // Gating preventDefault on `isMailDrag` therefore caused
    // every drop to register as forbidden in those engines.
    // The drop handler revalidates via `getData(...)` and bails
    // for non-mail payloads, so accepting the drag here is
    // safe.
    e.preventDefault()
    if (e.dataTransfer) e.dataTransfer.dropEffect = 'move'
    // The visual highlight stays gated — we only paint the
    // hovered-folder treatment when we *can* tell this is one
    // of our drags.  When the engine has hidden the type, we
    // still allow the drop but the row doesn't pulse.
    if (isMailDrag(e)) dragOverFolder = target.name
  }

  function onFolderDragLeave(target: Folder) {
    if (dragOverFolder === target.name) dragOverFolder = null
  }

  async function onFolderDrop(e: DragEvent, target: Folder) {
    dragOverFolder = null
    // Always preventDefault on drop too, even when the payload
    // turns out not to be ours — that stops the browser from
    // navigating to a dropped URL or opening a dropped file.
    e.preventDefault()
    // Outbox is local-only (#276) — bail before parsing any
    // payload so the drop is a hard no-op.
    if (!canHoldMail(target) || (!archived && target.name === OUTBOX_FOLDER)) return
    const raw = e.dataTransfer?.getData('application/x-unkai-mail')
    // No payload → not our drag (or the engine forgot to
    // hand it over); silently bail.
    if (!raw) return
    // Payload is always an array; multi-select drags carry several
    // entries, single-row drags carry one.
    let payload: MessageRef[]
    try {
      const parsed = JSON.parse(raw)
      payload = Array.isArray(parsed) ? parsed : [parsed]
    } catch {
      return
    }
    // Group by (accountId, sourceFolder) so each group can ride a
    // single batched IMAP MOVE on the backend.  Looping `invoke`
    // per-UID in JS opened a fresh IMAP connection every time, and
    // some servers were dropping the last move in the burst due to
    // rapid connection recycling — `move_messages` does the whole
    // group in one COPY + STORE + EXPUNGE round-trip on a single
    // session, which both fixes the race and is much faster.
    // The server of one account knows nothing of the mail of another.
    folderOpError = ''
    if (payload.some((mail) => mail.accountId !== accountId)) {
      folderOpError = m.sidebar_move_other_account()
      return
    }
    const moving = payload.filter((mail) => mail.folder !== target.name)

    // Optimistic: drop the moved rows from the parent's bound
    // envelope list immediately so the user sees them disappear
    // the moment they release the mouse, regardless of how long
    // the IMAP MOVE takes (#174 follow-up).  The backend's
    // `move_messages` IPC tombstones the cache rows, so even a
    // folder switch mid-flight stays consistent.  Failure
    // recovery: the backend's `clear_message_pending` un-
    // tombstones any failed UIDs; we ask the parent to refresh
    // via `onmovesfailed` so MailList re-loads from cache and
    // the failed rows reappear.
    const total = moving.length
    for (const mail of moving) onmessagemoved?.(mail)
    void (async () => {
      const succeeded: number[] = []
      const failures: unknown[] = []
      for (const g of groupByFolder(moving)) {
        try {
          const moved = await api.mail.moveMessages({
            accountId: g.accountId,
            folder: g.folder,
            uids: g.uids,
            destFolder: target.name,
          })
          succeeded.push(...moved)
        } catch (err) {
          console.warn('move_messages via drag-and-drop failed', err)
          failures.push(err)
        }
      }
      if (failures.length > 0) {
        folderOpError =
          succeeded.length === 0
            ? formatError(failures[0]) || m.sidebar_move_failed()
            : m.sidebar_move_partly_failed({ moved: succeeded.length, total })
        onmovesfailed?.()
      }
    })()
  }

  // ── Folder-management state ─────────────────────────────────
  // Each of the three actions (new, rename, delete) owns a single
  // `$state` slot that's either null (idle) or a small object
  // describing the in-flight operation. Only one operation can be
  // active at a time — triggering any of them nulls out the others.
  //
  // Keeping this inline beats a separate component: the operations
  // mutate the same `folders` array the sidebar already owns, the
  // context menu's positioning is trivial, and the confirm dialog
  // is a handful of lines. Extract if / when a third surface needs
  // the same machinery.

  /** Right-click context menu. Null = hidden; otherwise
   *  `{folder, x, y}` anchors the popup at the click position. */
  let contextMenu = $state<{ folder: Folder; x: number; y: number } | null>(null)

  /** Which folder is currently being renamed inline. `null` = no
   *  rename in progress. The row's text swaps to an input while
   *  this matches `folder.name`. */
  let renamingFolder = $state<string | null>(null)
  let renameValue = $state('')

  /** "Create new folder" input. `parent = null` = top-level,
   *  `parent = "INBOX/Projects"` = subfolder under that. The input
   *  renders while this is non-null: at the top of the user's own
   *  folders, below the special-use ones, for a top-level create
   *  (#649); at the end of the list for a subfolder. */
  let newFolderInput = $state<{ parent: string | null; value: string } | null>(null)

  /** "Are you sure?" modal for destructive delete. Null when
   *  hidden. */
  let deleteConfirm = $state<{ folder: Folder } | null>(null)

  /** "Are you sure?" modal for the spam-folder wipe (#483). Null
   *  when hidden. Separate from `deleteConfirm` because the two
   *  actions destroy different things (the folder's *messages* vs
   *  the folder itself) and need distinct copy. */
  let clearSpamConfirm = $state<{ folder: Folder } | null>(null)

  /** Busy flag shared across the three mutations — disables the
   *  context-menu actions and the confirm button while an IMAP
   *  command is in flight to keep the user from double-submitting. */
  let folderOpBusy = $state(false)
  let folderOpError = $state('')

  /** Emoji-picker modal state. `null` = hidden; otherwise the
   *  folder whose icon is being changed. The picker's free-text
   *  input lives in its own `$state` so a cancel/close reliably
   *  wipes it regardless of how the modal is dismissed. */
  let iconPicker = $state<{ folder: Folder } | null>(null)

  function openIconPicker(folder: Folder) {
    iconPicker = { folder }
  }

  function closeIconPicker() {
    iconPicker = null
  }

  /** Persist the icon choice via `set_folder_icon`. `emoji === null`
   *  clears any existing override, restoring the folder to the
   *  default resolution chain (special-use → keyword rule → 📁).
   *  On success the parent re-fetches accounts so the new override
   *  flows back into the `accounts` prop and the next render
   *  paints it. */
  async function commitFolderIcon(folder: Folder, emoji: string | null) {
    folderOpBusy = true
    try {
      await api.mail.setFolderIcon({
        accountId,
        folderName: folder.name,
        icon: emoji,
      })
      onaccountschanged?.()
      closeIconPicker()
    } catch (e) {
      folderOpError = formatError(e) || m.sidebar_folder_icon_failed()
    } finally {
      folderOpBusy = false
    }
  }

  /** Close the context menu. Safe to call when already closed.
   *  Also clears any transient error left over from a prior
   *  operation's feedback so the next right-click starts clean. */
  function closeContextMenu() {
    contextMenu = null
    folderOpError = ''
  }

  /** Close-on-click-outside for the context menu. Attached at the
   *  document level while the menu is open; torn down as soon as
   *  it closes so we're not holding a listener during idle time. */
  $effect(() => {
    if (!contextMenu) return
    const onDocMouseDown = (e: MouseEvent) => {
      // Clicks *inside* the menu get `stopPropagation` on the
      // menu's own `onmousedown`, so anything reaching document
      // is by definition outside.
      closeContextMenu()
      void e
    }
    const onDocKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') closeContextMenu()
    }
    document.addEventListener('mousedown', onDocMouseDown)
    document.addEventListener('keydown', onDocKey)
    return () => {
      document.removeEventListener('mousedown', onDocMouseDown)
      document.removeEventListener('keydown', onDocKey)
    }
  })

  function openContextMenu(e: MouseEvent, folder: Folder) {
    e.preventDefault()
    // Cancel any other in-flight edits — opening the menu from a
    // fresh row should clear the noise.
    renamingFolder = null
    newFolderInput = null
    folderOpError = ''
    contextMenu = { folder, ...cursorAnchor(e) }
  }

  /** Join a parent path with a child segment using the parent's
   *  delimiter (or `/` if the server didn't advertise one).
   *  Handles the `parent == null` case for top-level creations. */
  function joinPath(parent: Folder | null, child: string): string {
    if (!parent) return child
    const delim = parent.delimiter ?? '/'
    return `${parent.name}${delim}${child}`
  }

  async function commitRename() {
    // Re-entrancy guard: Enter→commit + the subsequent blur (when
    // unmounting the input or when the user clicks away during the
    // in-flight invoke) can each fire commit, producing two
    // parallel RENAMEs — the first succeeds, the second hits a
    // stale target and errors. `folderOpBusy` stays `true` for
    // the duration of the first call, which short-circuits the
    // duplicate cleanly.
    if (!renamingFolder || folderOpBusy) return
    const oldName = renamingFolder
    const newLeaf = renameValue.trim()
    if (!newLeaf || newLeaf === displayNameFromPath(oldName)) {
      // Nothing changed (or empty) — just bail, no IMAP round-trip.
      renamingFolder = null
      renameValue = ''
      return
    }
    // Rename preserves the parent path; only the last segment
    // changes. That matches what every mail client does and keeps
    // the server-side move simple.
    const parent = parentPath(oldName)
    const newName = parent ? `${parent}${delimiterFor(oldName)}${newLeaf}` : newLeaf
    folderOpBusy = true
    try {
      await api.mail.renameFolder({
        accountId,
        oldName,
        newName,
      })
      // Follow the selection if the user was standing on the
      // renamed folder — otherwise the mail-list column would
      // silently snap to an empty view. Subfolders move along.
      if (selectedFolder && isInFolder(selectedFolder, oldName, delimiterFor(oldName))) {
        onselectfolder(newName + selectedFolder.slice(oldName.length))
      }
      renamingFolder = null
      renameValue = ''
      await refreshAfterFolderOp(accountId)
    } catch (e) {
      folderOpError = formatError(e) || m.sidebar_folder_rename_failed()
    } finally {
      folderOpBusy = false
    }
  }

  function cancelRename() {
    renamingFolder = null
    renameValue = ''
  }

  async function commitNewFolder() {
    // Same re-entrancy guard as `commitRename` — Enter + blur can
    // both fire commit during a single in-flight invoke, yielding
    // a second CREATE that gets the server's ALREADYEXISTS error
    // even though the first CREATE succeeded. `folderOpBusy`
    // short-circuits the second call until the first settles.
    if (!newFolderInput || folderOpBusy) return
    const leaf = newFolderInput.value.trim()
    if (!leaf) {
      newFolderInput = null
      return
    }
    const parentFolder =
      newFolderInput.parent === null
        ? null
        : folders.find((f) => f.name === newFolderInput!.parent) ?? null
    const name = joinPath(parentFolder, leaf)
    folderOpError = ''
    folderOpBusy = true
    try {
      await api.mail.createFolder({ accountId, name })
      newFolderInput = null
      await refreshAfterFolderOp(accountId)
    } catch (e) {
      folderOpError = formatError(e) || m.sidebar_folder_create_failed()
    } finally {
      folderOpBusy = false
    }
  }

  function cancelNewFolder() {
    newFolderInput = null
  }

  async function confirmDelete() {
    if (!deleteConfirm) return
    const { folder } = deleteConfirm
    folderOpBusy = true
    try {
      await api.mail.deleteFolder({ accountId, name: folder.name })
      // If the user was viewing the folder they just deleted, bounce
      // them to INBOX — otherwise MailList keeps trying to fetch
      // from a mailbox the server no longer has.
      // An archive loses the subfolders too and may have no INBOX.
      if (archived) {
        if (selectedFolder && isInFolder(selectedFolder, folder.name, folder.delimiter)) {
          const left = folders.filter((f) => !isInFolder(f.name, folder.name, folder.delimiter))
          onselectfolder(firstArchiveFolder(left) ?? 'INBOX')
        }
      } else if (selectedFolder === folder.name) {
        onselectfolder('INBOX')
      }
      deleteConfirm = null
      await refreshAfterFolderOp(accountId)
    } catch (e) {
      folderOpError = formatError(e) || m.sidebar_folder_delete_failed()
    } finally {
      folderOpBusy = false
    }
  }

  function cancelDelete() {
    deleteConfirm = null
    folderOpError = ''
  }

  /** Wipe every message out of the spam folder (#483). Permanent —
   *  gated behind the `clearSpamConfirm` modal. On success we
   *  re-read the folder badges and fire `onfolderbulkchanged` so
   *  the parent hard-resets MailList if this folder is on screen —
   *  the event-driven refresh alone can't remove the deleted rows
   *  (its merge only ever adds/updates). */
  async function confirmClearSpam() {
    if (!clearSpamConfirm || folderOpBusy) return
    const { folder } = clearSpamConfirm
    folderOpBusy = true
    try {
      await api.mail.clearFolder({ accountId, folder: folder.name })
      clearSpamConfirm = null
      await reloadCachedFolders(accountId)
      onfolderbulkchanged?.(folder.name, 'cleared')
    } catch (e) {
      folderOpError = formatError(e) || m.sidebar_clear_spam_failed()
    } finally {
      folderOpBusy = false
    }
  }

  function cancelClearSpam() {
    clearSpamConfirm = null
    folderOpError = ''
  }

  /** Mark every message in a folder as read (#483). Non-destructive
   *  and reversible per-message, so no confirm modal — it fires
   *  straight from the context menu. Errors surface via the inline
   *  `folderOpError` strip above the folder list. */
  async function markAllRead(folder: Folder) {
    folderOpBusy = true
    try {
      await api.mail.markFolderRead({ accountId, folder: folder.name })
      await reloadCachedFolders(accountId)
      onfolderbulkchanged?.(folder.name, 'allread')
    } catch (e) {
      folderOpError = formatError(e) || m.sidebar_mark_all_read_failed()
    } finally {
      folderOpBusy = false
    }
  }

  /** Extract just the last segment of an IMAP folder path, using
   *  the folder's own delimiter when we have it. For the INBOX
   *  case the display name is already a single token. */
  function displayNameFromPath(name: string): string {
    if (name.toUpperCase() === 'INBOX') return m.folder_name_inbox()
    const f = folders.find((x) => x.name === name)
    const delim = f?.delimiter ?? '/'
    const parts = name.split(delim)
    return parts[parts.length - 1] || name
  }

  /** The parent path portion of a folder name, or `null` for
   *  top-level. `"INBOX/Projects/2026"` → `"INBOX/Projects"`,
   *  `"INBOX"` → `null`. */
  function parentPath(name: string): string | null {
    const f = folders.find((x) => x.name === name)
    const delim = f?.delimiter ?? '/'
    const idx = name.lastIndexOf(delim)
    return idx < 0 ? null : name.slice(0, idx)
  }

  /** Best-guess delimiter for a folder's subtree. Falls back to
   *  `/` when the server didn't advertise one on the LIST response
   *  (rare but possible for a freshly-created top-level folder). */
  function delimiterFor(name: string): string {
    const f = folders.find((x) => x.name === name)
    return f?.delimiter ?? '/'
  }

  $effect(() => {
    if (!open) return
    let unlisten: (() => void) | null = null
    ;(async () => {
      unlisten = await api.onAppEvent('unread-count-updated', () => {
        // Per-folder badges read from the cached `folders` table,
        // which reading mail and every poll of a folder keep in
        // sync with mail activity. Re-read the cache here so the
        // sidebar picks up those changes without a fetch_folders
        // round-trip per poll.
        void reloadCachedFolders(accountId)
      })
    })()
    return () => {
      unlisten?.()
    }
  })

  // Moving or deleting mail in an archive changes its folder badges but
  // not the unread total, so the listener above never hears of it.
  $effect(() => {
    const unlisten = api.onAppEvent('folder-counts-changed', (e) => {
      if (e.payload === accountId) void reloadCachedFolders(accountId)
    })
    return () => void unlisten.then((stop) => stop())
  })

  /** Cache-only re-read used by the unread-count event listener.
      Full `load()` also fires `fetch_folders`, which is expensive —
      reserved for mount + account switch. */
  async function reloadCachedFolders(id: string) {
    try {
      const cached = await api.mail.getCachedFolders({ accountId: id })
      if (id === accountId) folders = cached
    } catch (e) {
      console.warn('reloadCachedFolders failed:', e)
    }
  }

  // Full reload (cache + network `STATUS` per folder) on mount and
  // whenever the active account switches. We deliberately do *not*
  // tie this to `refreshToken`: that token also bumps on mark-as-read
  // and new-mail signals, and a STATUS round-trip per folder there
  // would (a) swamp the IMAP server on every read and (b) race with
  // our cache decrement — STATUS may return the pre-`\Seen` count if
  // the server hasn't finished propagating it, then `upsert_folders`
  // would overwrite our just-decremented cache count and the badge
  // would visibly snap back to the old number.
  $effect(() => {
    if (open) void load(accountId)
  })

  // Cache-only reload on every other refresh signal. The cache stays
  // correct when mail is read here and with every poll, which takes
  // the count over from the server, so re-reading from the
  // cache picks up those changes without a network round-trip.
  $effect(() => {
    void refreshToken
    if (open) void reloadCachedFolders(accountId)
  })

  async function load(id: string) {
    loading = true
    error = ''

    try {
      const cached = await api.mail.getCachedFolders({ accountId: id })
      if (id === accountId) {
        folders = cached
        if (cached.length > 0) loading = false
      }
    } catch (e) {
      console.warn('get_cached_folders failed:', e)
    }

    await fetchFreshFolders(id)
  }

  /** Show the result of a create / rename / delete immediately. The
   *  backend has already applied the change to the cache, so re-reading
   *  that is enough to update the list. The server listing costs one
   *  `STATUS` round-trip per folder (seconds on large accounts), so it
   *  reconciles in the background instead of holding up the UI. */
  async function refreshAfterFolderOp(id: string) {
    await reloadCachedFolders(id)
    void fetchFreshFolders(id)
  }

  /** Only the most recently started listing may update the sidebar. An
   *  older one still in flight can predate a folder change and would
   *  briefly undo it on screen. Not `$state`: nothing renders it. */
  let latestFolderFetch = 0

  async function fetchFreshFolders(id: string) {
    const fetchId = ++latestFolderFetch
    try {
      const fresh = await api.mail.fetchFolders({ accountId: id })
      if (id === accountId && fetchId === latestFolderFetch) {
        folders = fresh
      }
    } catch (e) {
      if (fetchId !== latestFolderFetch) return
      if (folders.length === 0) {
        error = formatError(e) || m.folders_load_failed()
      } else {
        console.warn('fetch_folders failed (showing cached):', e)
      }
    } finally {
      if (fetchId === latestFolderFetch) loading = false
    }
  }

  const roles = $derived(folderRoles(folders))

  /** Counting unread mail there is noise. */
  function isTrashOrJunk(f: Folder): boolean {
    const role = roles.get(f.name)
    return role === 'trash' || role === 'junk'
  }

  /** The local-only Outbox (#276) has no role: no server knows it. */
  function folderIcon(f: Folder): FolderGlyph {
    if (!archived && f.name === OUTBOX_FOLDER) return { kind: 'icon', name: 'time' }
    return folderGlyph(f.name, roles.get(f.name), account)
  }

  /** True if an override is currently in effect for this folder —
   *  drives whether the picker's "Reset to default" button is
   *  enabled. */
  function hasIconOverride(f: Folder): boolean {
    return !!account.folder_icon_overrides?.[f.name]
  }

  // Short display name: strip the hierarchy prefix so "INBOX/Work" shows
  // as "Work". INBOX itself keeps its name but title-cased.
  function displayName(f: Folder): string {
    if (f.name.toUpperCase() === 'INBOX') return m.folder_name_inbox()
    if (f.name === OUTBOX_FOLDER) return m.folder_name_outbox()
    const delim = f.delimiter ?? '/'
    const parts = f.name.split(delim)
    return parts[parts.length - 1] || f.name
  }

  /** Position in the upper part of the list, -1 for the user's own
      folders, which come alphabetically below. */
  function standardRank(f: Folder): number {
    // Between the Inbox and the Drafts (#276).
    if (f.name === OUTBOX_FOLDER) return 0.5
    const role = roles.get(f.name)
    return role ? roleRank(role) : -1
  }

  // Split the flat server-returned list into the two tiers so the
  // template renders them in distinct `{#each}` blocks with a
  // divider in between. `$derived` so the sort work only re-runs when
  // `folders` actually changes.
  /** Inject a synthetic local-only "Outbox" folder when the
   *  global queue is non-empty.  Lives at rank 0.5 (between
   *  Inbox and Drafts).  No IMAP attributes — the
   *  Outbox-specific UI in MailList branches on `folder ===
   *  OUTBOX_FOLDER` rather than reading these. */
  const outboxSynthetic: Folder | null = $derived(
    outboxCount > 0
      ? {
          name: OUTBOX_FOLDER,
          delimiter: null,
          attributes: [],
          unread_count: outboxCount,
        }
      : null,
  )

  const standardFolders = $derived(
    [
      ...(outboxSynthetic ? [outboxSynthetic] : []),
      ...folders.filter((f) => standardRank(f) !== -1),
    ].sort((a, b) => standardRank(a) - standardRank(b)),
  )

  /** Sibling order at every tree level. `localeCompare` so non-ASCII
   *  folder names (Entwürfe, Übersicht…) sort the way the user's
   *  locale expects instead of by code point. */
  function compareFolders(a: Folder, b: Folder): number {
    return displayName(a).localeCompare(displayName(b), undefined, {
      sensitivity: 'base',
      numeric: true,
    })
  }

  /** The two render tiers, flattened depth-first so subfolders sit
   *  directly under their parent and indent one step per level
   *  (#478). Standard folders stay in canonical rank order; their
   *  user subfolders (e.g. `INBOX/Work`) indent underneath them
   *  rather than drifting into the alphabetical custom tier. */
  const folderRows = $derived(
    buildFolderRows(
      folders,
      standardFolders,
      (f) => standardRank(f) !== -1,
      compareFolders,
    ),
  )
</script>

<section class="uk-col gap-0.5" aria-label={account.display_name || account.email}>
  <div class="uk-nh">
    <button
      class="uk-r uk-el gap-1.5!"
      aria-expanded={open}
      title={account.email || account.display_name}
      onclick={ontoggle}
      oncontextmenu={onheadermenu}
    >
      <Icon name="caret-right" size={14} class="shrink-0 transition-transform {open ? 'rotate-90' : ''}" />
      {#if account.emoji?.trim()}<span class="leading-none">{account.emoji}</span>{/if}
      <span class="uk-el">{account.display_name || account.email}</span>
      {#if refreshing}<Icon name="loading" size={12} class="shrink-0" />{/if}
    </button>
    {#if open}
      <button
        class="uk-ib t"
        title={m.sidebar_new_folder()}
        aria-label={m.sidebar_new_folder()}
        disabled={folderOpBusy}
        onclick={() => {
          renamingFolder = null
          contextMenu = null
          folderOpError = ''
          newFolderInput = { parent: null, value: '' }
        }}
      >
        <Icon name="plus" size={16} />
      </button>
    {:else if unread > 0}
      <span class="uk-n" title={m.shell_unread({ count: unread })}>{unread}</span>
    {/if}
  </div>

  {#snippet folderRow(folder: Folder, depth: number)}
    {#if renamingFolder === folder.name}
      <!-- Inline rename. `bind:this` + `autofocus` on the input
           is set from the `$effect` on `renamingFolder` below so
           the caret lands in the field the moment the menu's
           "Rename" click settles. Escape bails, Enter commits,
           blur also commits (matches most file managers). -->
      {const glyph = $derived(folderIcon(folder))}
      <div class="uk-nr" style:padding-left={`${10 + depth * 18}px`}>
        {#if glyph.kind === 'icon'}
          <Icon name={glyph.name} size={18} class="shrink-0" />
        {:else}
          <span class="w-[18px] text-center">{glyph.value}</span>
        {/if}
        <!-- svelte-ignore a11y_autofocus -->
        <input
          type="text"
          class="uk-fld h-7! min-w-0 flex-1 px-2!"
          bind:value={renameValue}
          disabled={folderOpBusy}
          autofocus
          onkeydown={(e) => {
            if (e.key === 'Enter') { e.preventDefault(); void commitRename() }
            else if (e.key === 'Escape') { e.preventDefault(); cancelRename() }
          }}
          onblur={() => { if (renamingFolder) void commitRename() }}
        />
      </div>
    {:else}
      {const glyph = $derived(folderIcon(folder))}
      <!-- A name that only holds subfolders keeps its place in the
           tree and its menu, but there is nothing to open. -->
      {const usable = $derived(canHoldMail(folder))}
      {const current = $derived(selectedFolder === folder.name)}
      <div class="uk-nw">
        <button
          class={[
            'uk-nr',
            current && 'on',
            dragOverFolder === folder.name && 'bg-soft ring-2 ring-accent',
            !usable && 'cursor-default text-muted!',
          ]}
          style:padding-left={`${10 + depth * 18}px`}
          aria-current={current}
          aria-disabled={!usable}
          title={usable ? undefined : m.folder_only_subfolders()}
          onclick={() => {
            if (usable) onselectfolder(folder.name)
          }}
          oncontextmenu={(e) => openContextMenu(e, folder)}
          ondragover={(e) => onFolderDragOver(e, folder)}
          ondragleave={() => onFolderDragLeave(folder)}
          ondrop={(e) => void onFolderDrop(e, folder)}
        >
          {#if glyph.kind === 'icon'}
            <Icon name={glyph.name} size={18} class="shrink-0" />
          {:else}
            <span class="w-[18px] shrink-0 text-center">{glyph.value}</span>
          {/if}
          <span class="uk-el">{displayName(folder)}</span>
          {#if folder.unread_count && folder.unread_count > 0 && !isTrashOrJunk(folder)}
            <span class="uk-n">{folder.unread_count}</span>
          {/if}
        </button>
        <!-- The same menu as with a right-click, for trackpads and touch
             screens. -->
        <button
          class={['uk-ib t uk-hov', contextMenu?.folder.name === folder.name && 'on']}
          title={m.sidebar_folder_actions()}
          aria-label={m.sidebar_folder_actions()}
          onclick={(e) => {
            const r = anchorRect(e.currentTarget as HTMLElement)
            folderOpError = ''
            contextMenu = { folder, x: r.right + 4, y: r.top }
          }}
        >
          <Icon name="more" size={16} />
        </button>
      </div>
    {/if}
  {/snippet}

  <!-- New-folder inline input. Focused explicitly rather than with
       `autofocus`: Svelte only honours that attribute while nothing
       else has focus, and here the `+` button that was just clicked
       still holds it (#649). -->
  {#snippet newFolderRow(draft: { parent: string | null; value: string })}
    <div class="uk-nr">
      <Icon name="files" size={18} class="shrink-0" />
      <input
        type="text"
        class="uk-fld h-7! min-w-0 flex-1 px-2!"
        placeholder={draft.parent
          ? m.sidebar_new_subfolder_placeholder({ folder: displayNameFromPath(draft.parent) })
          : m.sidebar_new_folder()}
        bind:value={draft.value}
        disabled={folderOpBusy}
        {@attach (node: HTMLInputElement) => node.focus()}
        onkeydown={(e) => {
          if (e.key === 'Enter') { e.preventDefault(); void commitNewFolder() }
          else if (e.key === 'Escape') { e.preventDefault(); cancelNewFolder() }
        }}
        onblur={() => {
          // Commit on blur only if there's actually text —
          // tabbing away from an empty input should just close.
          if (newFolderInput && newFolderInput.value.trim()) {
            void commitNewFolder()
          } else {
            cancelNewFolder()
          }
        }}
      />
    </div>
  {/snippet}

  {#if open}
    {#if folderOpError}
      <!-- With many folders this place is often scrolled out of sight. -->
      <p
        class="uk-sm px-2.5 py-1 text-err wrap-break-word"
        role="alert"
        {@attach (el) => el.scrollIntoView({ block: 'nearest' })}
      >{folderOpError}</p>
    {/if}
    {#if loading}
      <p class="uk-sm uk-m px-2.5 py-1.5">{m.folders_loading()}</p>
    {:else if error}
      <p class="uk-sm px-2.5 py-1.5 text-err">{error}</p>
    {:else if folders.length === 0}
      <p class="uk-sm uk-m px-2.5 py-1.5">{m.folders_empty()}</p>
    {:else}
      {#each folderRows.standard as row (row.folder.name)}
        {@render folderRow(row.folder, row.depth)}
      {/each}

      {#if newFolderInput && newFolderInput.parent === null}
        {@render newFolderRow(newFolderInput)}
      {/if}

      {#each folderRows.custom as row (row.folder.name)}
        {@render folderRow(row.folder, row.depth)}
      {/each}

      {#if newFolderInput && newFolderInput.parent !== null}
        {@render newFolderRow(newFolderInput)}
      {/if}
    {/if}
  {/if}
</section>

<!-- Right-click context menu. `position: fixed` anchored at the
     click point; above everything in the shell. Rename / Delete are disabled for
     special-use folders — most servers refuse to rename or delete
     the canonical Inbox / Sent / Drafts / etc., and even when they
     don't the account's special-use attributes then point at a
     folder that no longer exists, which breaks `pick_*_folder`
     resolution in save_draft / archive / trash flows. -->
{#if contextMenu}
  {const stdFolder = $derived(standardRank(contextMenu.folder) !== -1)}
  {const outboxRow = $derived(!archived && contextMenu.folder.name === OUTBOX_FOLDER)}
  <div
    class="uk-menu fixed! z-60!"
    style="left: {contextMenu.x}px; top: {contextMenu.y}px;"
    {@attach keepOnScreen}
    role="menu"
    tabindex="-1"
    onmousedown={(e) => e.stopPropagation()}
  >
    <button
      class="uk-mi"
      disabled={folderOpBusy}
      onclick={() => {
        const parent = contextMenu!.folder.name
        contextMenu = null
        newFolderInput = { parent, value: '' }
      }}
    >
      <Icon name="add-folder" size={18} />
      <span>{m.sidebar_new_subfolder()}</span>
    </button>
    <button
      class="uk-mi"
      disabled={folderOpBusy}
      onclick={() => {
        const f = contextMenu!.folder
        contextMenu = null
        openIconPicker(f)
      }}
    >
      <Icon name="emoji" size={18} />
      <span>{m.sidebar_menu_change_icon()}</span>
    </button>
    <!-- #483: whole-folder read toggle. Hidden for the synthetic
         local-only Outbox — its rows have no `\Seen` flag to set —
         and for names that only hold subfolders. -->
    {#if !outboxRow && canHoldMail(contextMenu.folder)}
      <button
        class="uk-mi"
        disabled={folderOpBusy}
        onclick={() => {
          const f = contextMenu!.folder
          contextMenu = null
          void markAllRead(f)
        }}
      >
        <Icon name="read" size={18} />
        <span>{m.sidebar_menu_mark_all_read()}</span>
      </button>
    {/if}
    <button
      class="uk-mi"
      disabled={folderOpBusy || stdFolder}
      title={stdFolder ? m.sidebar_menu_rename_standard() : ''}
      onclick={() => {
        const f = contextMenu!.folder
        contextMenu = null
        renamingFolder = f.name
        renameValue = displayName(f)
      }}
    >
      <Icon name="compose" size={18} />
      <span>{m.sidebar_menu_rename()}</span>
    </button>
    <!-- #483: bulk-empty the spam folder. Only offered on the
         account's Junk mailbox — it's the one folder where "throw
         everything away unread" is the normal gesture. -->
    {#if roles.get(contextMenu.folder.name) === 'junk'}
      <button
        class="uk-mi d"
        disabled={folderOpBusy}
        onclick={() => {
          const f = contextMenu!.folder
          contextMenu = null
          clearSpamConfirm = { folder: f }
        }}
      >
        <Icon name="trash" size={18} />
        <span>{m.sidebar_menu_clear_spam()}</span>
      </button>
    {/if}
    <button
      class="uk-mi d"
      disabled={folderOpBusy || stdFolder}
      title={stdFolder ? m.sidebar_menu_delete_standard() : ''}
      onclick={() => {
        const f = contextMenu!.folder
        contextMenu = null
        deleteConfirm = { folder: f }
      }}
    >
      <Icon name="delete-folder" size={18} />
      <span>{m.sidebar_menu_delete()}</span>
    </button>
  </div>
{/if}

<!-- Delete confirmation modal. Destructive ops always pass through
     an explicit confirm — IMAP DELETE usually refuses non-empty
     folders but a freshly-created / emptied one disappears without
     a peep, and rebuilding it isn't possible if it carried custom
     subfolders. -->
{#if deleteConfirm}
  <div
    class="uk-dim fixed inset-0 z-60 flex items-center justify-center"
    role="dialog"
    aria-modal="true"
    tabindex="-1"
    onmousedown={(e) => { if (e.target === e.currentTarget) cancelDelete() }}
  >
    <div class="uk-dlg">
      <h3 class="uk-h2">{m.sidebar_delete_folder_title()}</h3>
      <p class="uk-s2">
        {#if archived}
          {m.archives_delete_folder({ folder: displayName(deleteConfirm.folder) })}
        {:else}
          {m.sidebar_delete_folder_body({ folder: displayName(deleteConfirm.folder) })}
        {/if}
      </p>
      {#if folderOpError}
        <p class="uk-sm text-err wrap-break-word">{folderOpError}</p>
      {/if}
      <div class="flex justify-end gap-2">
        <button
          class="uk-btn q"
          disabled={folderOpBusy}
          onclick={cancelDelete}
        >{m.sidebar_delete_folder_cancel()}</button>
        <button
          class="uk-btn pri dng"
          disabled={folderOpBusy}
          onclick={() => void confirmDelete()}
        >{folderOpBusy ? m.sidebar_delete_folder_confirming() : m.sidebar_delete_folder_confirm()}</button>
      </div>
    </div>
  </div>
{/if}

<!-- Clear-spam confirmation modal (#483). Same shell as the
     delete-folder confirm above — this one destroys the folder's
     *messages* (permanently, no trash detour), not the folder
     itself, so it gets its own copy. -->
{#if clearSpamConfirm}
  <div
    class="uk-dim fixed inset-0 z-60 flex items-center justify-center"
    role="dialog"
    aria-modal="true"
    tabindex="-1"
    onmousedown={(e) => { if (e.target === e.currentTarget) cancelClearSpam() }}
  >
    <div class="uk-dlg">
      <h3 class="uk-h2">{m.sidebar_clear_spam_title()}</h3>
      <p class="uk-s2">
        {m.sidebar_clear_spam_body({ folder: displayName(clearSpamConfirm.folder) })}
      </p>
      {#if folderOpError}
        <p class="uk-sm text-err wrap-break-word">{folderOpError}</p>
      {/if}
      <div class="flex justify-end gap-2">
        <button
          class="uk-btn q"
          disabled={folderOpBusy}
          onclick={cancelClearSpam}
        >{m.sidebar_clear_spam_cancel()}</button>
        <button
          class="uk-btn pri dng"
          disabled={folderOpBusy}
          onclick={() => void confirmClearSpam()}
        >{folderOpBusy ? m.sidebar_clear_spam_confirming() : m.sidebar_clear_spam_confirm()}</button>
      </div>
    </div>
  </div>
{/if}

<!-- "Change icon" modal — uses the shared EmojiPicker component.
     Picking any emoji commits immediately; the ∅ "no emoji"
     tile clears the override and falls back to the default
     resolution chain (special-use → keyword rule → 📁). -->
{#if iconPicker}
  <div
    class="uk-dim fixed inset-0 z-60 flex items-center justify-center"
    role="dialog"
    aria-modal="true"
    tabindex="-1"
    onmousedown={(e) => { if (e.target === e.currentTarget) closeIconPicker() }}
  >
    <div class="uk-dlg w-auto!">
      <h3 class="uk-h2">{m.sidebar_icon_picker_title()}</h3>
      <p class="uk-sm uk-m">
        {m.sidebar_icon_picker_folder({ folder: displayName(iconPicker.folder) })}
      </p>

      <EmojiPicker
        value={hasIconOverride(iconPicker.folder)
          ? (account.folder_icon_overrides?.[iconPicker.folder.name] ?? null)
          : null}
        onpick={(emoji) => void commitFolderIcon(iconPicker!.folder, emoji)}
      />

      {#if folderOpError}
        <p class="uk-sm text-err wrap-break-word">{folderOpError}</p>
      {/if}

      <div class="flex justify-end mt-3">
        <button
          class="uk-btn q"
          disabled={folderOpBusy}
          onclick={closeIconPicker}
        >{m.sidebar_icon_picker_cancel()}</button>
      </div>
    </div>
  </div>
{/if}
