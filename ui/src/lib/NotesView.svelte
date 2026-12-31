<script lang="ts">
  /**
   * NotesView — sidebar-routed Nextcloud Notes browser + editor.
   *
   * Stacked view header (#522/#525): title above the icon-only
   * New note + Sync actions, docked left per the integration-view
   * shell.  Below it, a three-column layout (#138):
   *   Sidebar  → folder tree built from `/`-separated category
   *              paths, plus virtuals (All / Favorites /
   *              Uncategorized).  Same WebDAV-style nesting that NC's
   *              own web UI renders, so a Joplin-via-WebDAV setup
   *              (`Joplin/Notebook A/...`) lights up automatically.
   *   List     → notes filtered by the selected sidebar entry,
   *              modified-desc.
   *   Editor   → title + textarea + per-note category picker.
   *
   * # Caching
   *
   * Reads come from the local cache (`list_nextcloud_notes`) so the
   * list paints instantly and works offline; a `sync_nextcloud_notes`
   * round-trip runs in the background after the cache load and on a
   * 120 s timer thereafter.  Writes go through `*_nextcloud_note`,
   * which hits the server first (so a 412 etag mismatch surfaces
   * before we touch local state) and then upserts the cache.
   *
   * # "+ Add folder"
   *
   * NC categories don't exist independently of notes — a category
   * "exists" only as long as some note carries it.  So a freshly
   * created folder lives in `localStorage` per account until the
   * user actually creates a note in it; that's enough to make the
   * UX feel persistent without leaving stub notes lying around.
   */

  import * as api from './api'
  import { anchorRect, cursorAnchor, keepOnScreen } from './coords'
  import { useNextcloudSource } from './nextcloudSource.svelte'
  import { autosave, mayLeave, OpenDraft } from './openDraft.svelte'
  import { formatError } from './errors'
  import type { MessageRef } from './messageRef'
  import { m } from '../paraglide/messages'
  import { getLocale } from '../paraglide/runtime'
  import type { ComposeInitial } from './Compose.svelte'
  import Icon from './Icon.svelte'
  import Select from './Select.svelte'
  import SearchInput from './SearchInput.svelte'
  import NotesMarkdownEditor from './NotesMarkdownEditor.svelte'
  import { closeOnEscape } from './dialogs'
  import { resizableSidebar } from './resizableSidebar'

  /** Mirrors `unkai_core::models::Note`. */
  interface Note {
    id: number
    nextcloud_account_id: string
    etag: string
    modified: number
    title: string
    category: string
    content: string
    favorite: boolean
  }

  /** What the editor changes. */
  type NoteDraft = Pick<Note, 'title' | 'content'>

  /** Sidebar selection — either a virtual bucket or a real
   *  category path.  Kept as a discriminated union so the filter
   *  logic doesn't have to special-case strings. */
  type Selection =
    | { kind: 'all' }
    | { kind: 'favorites' }
    | { kind: 'uncategorized' }
    | { kind: 'category'; path: string }

  interface Props {
    /** Open Compose with the given prefill (used for "Send as email"). */
    oncompose: (initial: ComposeInitial) => void
    /** Active *mail* account id (#260).  Distinct from the Notes
     *  view's own `accountId`, which is a Nextcloud account.  The
     *  editor's `/mail` picker uses this to scope the IMAP-server
     *  fallback to whichever inbox the user is currently working
     *  with.  Null when no mail account is configured / active. */
    mailAccountId?: string | null
    /** `mail://acc/folder/uid` link handler (#260).  Called when
     *  the user clicks an in-Note Unkai mail reference in the
     *  preview pane; the parent composes the corresponding view /
     *  account / folder / message state changes. */
    onopenmail?: (mail: MessageRef) => void
    autoLoadRemoteImages?: boolean
  }
  const {
    oncompose,
    mailAccountId = null,
    onopenmail,
    autoLoadRemoteImages = false,
  }: Props = $props()

  // ── State ───────────────────────────────────────────────────
  const source = useNextcloudSource({
    everyMs: 120_000,
    clear: () => {
      notes = []
      closeNote()
      selection = { kind: 'all' }
      searchQuery = ''
      loadPendingFolders()
    },
    refresh: async (background) => {
      if (!background) await loadFromCache()
      await syncNow()
    },
    onerror: (e) => (error = formatError(e) || m.notes_view_err_load_accounts()),
  })
  const accounts = $derived(source.accounts)
  const accountId = $derived(source.accountId)
  let notes = $state<Note[]>([])
  let loading = $state(false)
  let error = $state('')
  /** True while a header-triggered sync round-trip is in flight —
   *  drives the sync button's `loading` icon swap (CLAUDE.md
   *  header-action idiom).  The background polling timer stays
   *  silent and never touches this flag. */
  let syncing = $state(false)

  /** Folders the user has explicitly created via "+ Add folder"
   *  but hasn't yet populated.  Persisted per-account in
   *  localStorage so they survive reloads.  Empties out as the
   *  user creates notes inside them (the path then exists on the
   *  server). */
  let pendingFolders = $state<Set<string>>(new Set())
  /** Set of folder paths the user has explicitly collapsed in the
   *  tree.  Default-open so the sidebar isn't a wall of carets. */
  let collapsedFolders = $state<Set<string>>(new Set())
  let selection = $state<Selection>({ kind: 'all' })

  /** Inline "+ Add folder" draft state.  When `creatingFolder` is
   *  true the sidebar renders an extra row at the end of the
   *  folder list with an `<input>` instead of a label — the user
   *  types directly into the row, Enter / blur commits, Escape
   *  cancels.  Matches the rename-style convention from
   *  CLAUDE.md (#UI conventions → "Inline edits over modals"). */
  let creatingFolder = $state(false)
  let newFolderName = $state('')
  let newFolderInput: HTMLInputElement | undefined = $state()

  /** Per-folder action menu state — populated by both the
   *  three-dot trigger and the right-click handler so the two
   *  surfaces share one menu component (CLAUDE.md #UI
   *  conventions). */
  let folderMenu = $state<{ path: string; x: number; y: number } | null>(null)
  /** Confirmation modal for "Remove folder X (N notes will be
   *  uncategorized)".  Pending-only folders skip this and just
   *  drop out of localStorage; only server-real folders surface
   *  it because that's the destructive case. */
  let folderDeleteConfirm = $state<{
    path: string
    affectedCount: number
  } | null>(null)
  /** Disables the menu items while a remove-folder request is
   *  in flight to stop double-clicks from spawning parallel
   *  PUTs that race each other on the etag. */
  let folderOpBusy = $state(false)

  /** Open the centered "Move note to folder" modal.  Mirrors the
   *  shape of `MoveFolderPicker.svelte` from the mail UI — same
   *  backdrop / panel / filter input — adapted for notes (folder
   *  paths instead of IMAP folder names). */
  let movingNote = $state<Note | null>(null)
  /** Filter input inside the move modal.  Kept here so it doesn't
   *  reset every time the modal re-renders. */
  let moveFilter = $state('')

  /** DnD: which folder path is currently the drop target.  Drives
   *  a primary-tinted ring on the hovered sidebar row, same idiom
   *  as `Sidebar.svelte`'s `dragOverFolder` for mail.  `''`
   *  represents the Uncategorized virtual. */
  let dragOverFolder = $state<string | null>(null)
  /** MIME type for our private drag payload — kept distinct from
   *  the mail one so a stray drop between views never tries to
   *  re-categorise as if it were a mail UID. */
  const NOTE_DND_MIME = 'application/x-unkai-note'

  /** Currently selected note id, or `null` for the empty-state pane. */
  let selectedId = $state<number | null>(null)
  /** Working copy of the selected note. */
  let draft = $state.raw<OpenDraft<NoteDraft> | null>(null)
  autosave(() => draft)
  /** Show the markdown preview pane alongside the editor.  Off by
   *  default — the source-only view is what most users want most
   *  of the time, the toggle is for double-checking rendering. */
  let showPreview = $state(true)

  async function manualSync() {
    if (syncing) return
    syncing = true
    try {
      await syncNow()
    } finally {
      syncing = false
    }
  }

  async function selectAccount(id: string) {
    if (await mayLeave(draft)) await source.select(id)
  }

  async function loadFromCache() {
    if (!accountId) return
    const isCurrent = source.watch()
    loading = true
    error = ''
    try {
      const list = await api.notes.listNextcloudNotes({ ncId: accountId })
      if (isCurrent()) notes = list
    } catch (e) {
      if (isCurrent()) error = formatError(e) || m.notes_view_err_load()
    } finally {
      if (isCurrent()) loading = false
    }
  }

  /** Fetch the server's notes.  A failure only shows when there is
   *  nothing else to show. */
  async function syncNow() {
    if (!accountId) return
    const isCurrent = source.watchList()
    try {
      const list = await api.notes.syncNextcloudNotes({ ncId: accountId })
      if (!isCurrent()) return
      showSynced(list)
      // Drop any pending folder that the server now reports as
      // having at least one note in it — the folder is no longer
      // "pending" once it's a real category.
      if (pendingFolders.size > 0) {
        const live = new Set(list.map((n) => n.category).filter((c) => c.length > 0))
        let changed = false
        const next = new Set(pendingFolders)
        for (const p of pendingFolders) {
          // A category exists if any prefix of its path is in `live`,
          // because nested paths imply their parent folders.
          for (const cat of live) {
            if (cat === p || cat.startsWith(p + '/')) {
              next.delete(p)
              changed = true
              break
            }
          }
        }
        if (changed) {
          pendingFolders = next
          savePendingFolders()
        }
      }
    } catch (e) {
      // Surface only when the user has nothing else to look at —
      // background polling errors (we have a populated cache) are
      // noise that don't help the user.
      if (isCurrent() && notes.length === 0) {
        error = formatError(e) || m.notes_view_err_sync()
      } else {
        console.warn('background notes sync failed', e)
      }
    }
  }

  // ── Folder tree ─────────────────────────────────────────────
  /** Tree node built from category paths + pending folders. */
  interface FolderNode {
    name: string // last path segment
    path: string // full slash-joined path
    children: FolderNode[]
    /** Number of notes whose category is exactly this path. */
    directCount: number
    /** Number of notes whose category starts with this path
     *  (inclusive of `directCount`).  Drives the badge in the
     *  sidebar so collapsing a tree still shows total content. */
    descendantCount: number
  }

  const folderTree = $derived.by((): FolderNode[] => {
    const root: FolderNode = {
      name: '',
      path: '',
      children: [],
      directCount: 0,
      descendantCount: 0,
    }
    function ensure(parent: FolderNode, segments: string[], fullPath: string) {
      if (segments.length === 0) return parent
      const head = segments[0]
      let child = parent.children.find((c) => c.name === head)
      if (!child) {
        child = {
          name: head,
          path: parent.path ? `${parent.path}/${head}` : head,
          children: [],
          directCount: 0,
          descendantCount: 0,
        }
        parent.children.push(child)
      }
      return ensure(child, segments.slice(1), fullPath)
    }
    // Real categories from notes.
    for (const n of notes) {
      const cat = n.category.trim()
      if (!cat) continue
      const segments = cat.split('/').filter((s) => s.length > 0)
      const leaf = ensure(root, segments, cat)
      leaf.directCount += 1
      // Bump descendantCount up the chain.
      let cursor: FolderNode | null = leaf
      while (cursor && cursor.path !== '') {
        cursor.descendantCount += 1
        cursor = findParent(root, cursor.path)
      }
    }
    // Pending (user-created, not yet populated) folders.
    for (const p of pendingFolders) {
      const segments = p.split('/').filter((s) => s.length > 0)
      ensure(root, segments, p)
    }
    sortTree(root)
    return root.children
  })

  function findParent(root: FolderNode, path: string): FolderNode | null {
    const segments = path.split('/').filter((s) => s.length > 0)
    if (segments.length <= 1) return null
    const parentPath = segments.slice(0, -1).join('/')
    return findByPath(root, parentPath)
  }
  function findByPath(node: FolderNode, path: string): FolderNode | null {
    if (node.path === path) return node
    for (const c of node.children) {
      const hit = findByPath(c, path)
      if (hit) return hit
    }
    return null
  }
  function sortTree(node: FolderNode) {
    node.children.sort((a, b) => a.name.localeCompare(b.name))
    for (const c of node.children) sortTree(c)
  }

  const totalNotes = $derived(notes.length)
  const favoriteCount = $derived(notes.filter((n) => n.favorite).length)
  const uncategorizedCount = $derived(
    notes.filter((n) => !n.category.trim()).length,
  )

  /** Search query for the list pane.  Matches against title /
   *  content / category, case-insensitive.  Independent of the
   *  sidebar selection so a user can search "within Joplin" or
   *  "within all notes" without switching folders.  Clears on
   *  account switch (we set it explicitly in `selectAccount`). */
  let searchQuery = $state('')

  /** Notes shown in the middle pane based on the sidebar
   *  selection AND the search query.  Always sorted by
   *  `modified` desc — the cache already returns rows that way
   *  but sorting here keeps the contract local. */
  const filteredNotes = $derived.by((): Note[] => {
    let list: Note[]
    switch (selection.kind) {
      case 'favorites':
        list = notes.filter((n) => n.favorite)
        break
      case 'uncategorized':
        list = notes.filter((n) => !n.category.trim())
        break
      case 'category': {
        const prefix = selection.path
        list = notes.filter((n) => {
          const c = n.category
          return c === prefix || c.startsWith(prefix + '/')
        })
        break
      }
      case 'all':
      default:
        list = [...notes]
    }
    const q = searchQuery.trim().toLowerCase()
    if (q) {
      list = list.filter(
        (n) =>
          n.title.toLowerCase().includes(q) ||
          n.content.toLowerCase().includes(q) ||
          n.category.toLowerCase().includes(q),
      )
    }
    return list.sort((a, b) => b.modified - a.modified)
  })

  // ── Pending folder persistence ──────────────────────────────
  function pendingFoldersKey(): string {
    return `unkai.notes.pendingFolders.${accountId}`
  }
  function loadPendingFolders() {
    try {
      const raw = window.localStorage.getItem(pendingFoldersKey())
      pendingFolders = raw ? new Set<string>(JSON.parse(raw)) : new Set()
    } catch {
      pendingFolders = new Set()
    }
  }
  function savePendingFolders() {
    try {
      window.localStorage.setItem(
        pendingFoldersKey(),
        JSON.stringify([...pendingFolders]),
      )
    } catch {
      // localStorage full / disabled — pending folders just won't
      // persist this session.  Not fatal.
    }
  }

  function startAddFolder() {
    creatingFolder = true
    newFolderName = ''
  }
  function commitAddFolder() {
    if (!creatingFolder) return
    const path = newFolderName
      .split('/')
      .map((s) => s.trim())
      .filter((s) => s.length > 0)
      .join('/')
    creatingFolder = false
    newFolderName = ''
    // Empty input cancels — matches what blur-on-empty would
    // expect a user to feel.
    if (!path) return
    pendingFolders = new Set(pendingFolders).add(path)
    savePendingFolders()
    selection = { kind: 'category', path }
  }
  function cancelAddFolder() {
    creatingFolder = false
    newFolderName = ''
  }

  /** Notes that live in `path` or any of its sub-folders. */
  function notesInFolderTree(path: string): Note[] {
    return notes.filter(
      (n) => n.category === path || n.category.startsWith(path + '/'),
    )
  }

  /** Open the folder action menu — used by both the three-dot
   *  trigger (positions to the right of the button) and the
   *  right-click handler (positions at the cursor). */
  /** `x`/`y` are layout-space coordinates — callers convert via
   *  `cursorAnchor` / `anchorRect` before handing them over. */
  function openFolderMenu(path: string, x: number, y: number) {
    folderMenu = { path, x, y }
  }

  function startRemoveFolder(path: string) {
    folderMenu = null
    const affected = notesInFolderTree(path)
    if (affected.length === 0) {
      // Pending-only or otherwise empty — just drop the folder
      // from the in-memory pending set.  Nothing destructive,
      // no confirm.
      if (pendingFolders.has(path)) {
        const next = new Set(pendingFolders)
        next.delete(path)
        pendingFolders = next
        savePendingFolders()
      }
      if (
        selection.kind === 'category'
        && (selection.path === path || selection.path.startsWith(path + '/'))
      ) {
        selection = { kind: 'all' }
      }
      return
    }
    folderDeleteConfirm = { path, affectedCount: affected.length }
  }

  async function confirmRemoveFolder() {
    if (!folderDeleteConfirm || !accountId) return
    const path = folderDeleteConfirm.path
    folderOpBusy = true
    try {
      for (const note of notesInFolderTree(path)) await changeNote(note, { category: '' })
      if (pendingFolders.has(path)) forgetPendingFolder(path)
      if (
        selection.kind === 'category'
        && (selection.path === path || selection.path.startsWith(path + '/'))
      ) {
        selection = { kind: 'all' }
      }
      folderDeleteConfirm = null
    } catch (e) {
      error = formatError(e) || m.notes_view_err_remove_folder()
    } finally {
      folderOpBusy = false
    }
  }

  function cancelRemoveFolder() {
    folderDeleteConfirm = null
  }

  /** Flat alphabetised list of every category currently in
   *  use across the loaded notes, plus the user's pending
   *  folders.  Drives the move-to-folder popover. */
  const allFolderPaths = $derived.by((): string[] => {
    const set = new Set<string>()
    for (const n of notes) {
      if (n.category.trim()) set.add(n.category)
    }
    for (const p of pendingFolders) set.add(p)
    return [...set].sort((a, b) => a.localeCompare(b))
  })

  function startMoveNote(note: Note) {
    movingNote = note
    moveFilter = ''
  }

  /** Centralised re-categorise.  Used by both the move modal and
   *  the drag-and-drop drop handler so the success path (cache
   *  splice + pending-folder promotion + etag refresh) lives in
   *  one place. */
  async function moveNoteToCategory(note: Note, path: string) {
    if (note.category === path) return
    try {
      await changeNote(note, { category: path })
    } catch (e) {
      error = formatError(e) || m.notes_view_err_move()
    }
  }

  /** Change something about a note besides its text. */
  async function changeNote(
    note: Note,
    change: { category?: string; favorite?: boolean },
  ): Promise<void> {
    const write = async (etag: string) => {
      const updated = await api.notes.updateNextcloudNote({
        ncId: note.nextcloud_account_id,
        noteId: note.id,
        etag,
        ...change,
      })
      putNote(updated)
      return updated.etag
    }
    if (!draft || selectedId !== note.id) {
      await write(note.etag)
    } else if (!(await draft.change(write))) {
      throw new Error(m.draft_not_saved())
    }
  }

  /** Show a note as the server has it now. */
  function putNote(note: Note) {
    source.wrote()
    if (note.nextcloud_account_id !== accountId) return
    const rest = notes.filter((n) => n.id !== note.id)
    notes = [note, ...rest].sort((a, b) => b.modified - a.modified)
    // A folder with a note in it is a real one.
    if (pendingFolders.has(note.category)) forgetPendingFolder(note.category)
  }

  function forgetPendingFolder(path: string) {
    const next = new Set(pendingFolders)
    next.delete(path)
    pendingFolders = next
    savePendingFolders()
  }

  async function pickMoveTarget(path: string) {
    const note = movingNote
    movingNote = null
    if (!note) return
    await moveNoteToCategory(note, path)
  }

  // ── Drag and drop ────────────────────────────────────────────
  function onNoteDragStart(e: DragEvent, note: Note) {
    if (!e.dataTransfer) return
    e.dataTransfer.effectAllowed = 'move'
    e.dataTransfer.setData(
      NOTE_DND_MIME,
      JSON.stringify({ accountId: note.nextcloud_account_id, noteId: note.id }),
    )
    // Some browsers want a `text/plain` fallback for the drag
    // image / outside-app drag preview.
    e.dataTransfer.setData('text/plain', note.title || m.notes_view_untitled())
  }

  function isNoteDrag(e: DragEvent): boolean {
    const types = Array.from(e.dataTransfer?.types ?? [])
    return types.includes(NOTE_DND_MIME)
  }

  function onFolderDragOver(e: DragEvent, target: string) {
    // Always preventDefault — Webview engines may hide custom
    // MIME types during dragover (privacy feature), and gating
    // this on `isNoteDrag` would forbid the drop.  The drop
    // handler revalidates via getData.
    e.preventDefault()
    if (e.dataTransfer) e.dataTransfer.dropEffect = 'move'
    if (isNoteDrag(e)) dragOverFolder = target
  }

  function onFolderDragLeave(target: string) {
    if (dragOverFolder === target) dragOverFolder = null
  }

  async function onFolderDrop(e: DragEvent, target: string) {
    e.preventDefault()
    dragOverFolder = null
    const raw = e.dataTransfer?.getData(NOTE_DND_MIME)
    if (!raw) return
    let payload: { accountId: string; noteId: number }
    try {
      payload = JSON.parse(raw)
    } catch {
      return
    }
    // Only honour drops for notes belonging to the current
    // account — cross-account moves aren't meaningful for the
    // Notes API (each NC server has its own id space).
    if (payload.accountId !== accountId) return
    const note = notes.find((n) => n.id === payload.noteId)
    if (!note) return
    await moveNoteToCategory(note, target)
  }

  /** Quick-action delete — same behaviour as `deleteSelected`
   *  but no confirm dialog (matches the mail quick-delete UX:
   *  the click was deliberate, the recovery path is "create a
   *  new note" since a quick action shouldn't get in the user's
   *  way every time). */
  async function deleteNote(note: Note) {
    try {
      await api.notes.deleteNextcloudNote({
        ncId: note.nextcloud_account_id,
        noteId: note.id,
      })
      source.wrote()
      if (note.nextcloud_account_id !== accountId) return
      notes = notes.filter((n) => n.id !== note.id)
      if (selectedId === note.id) closeNote()
    } catch (e) {
      error = formatError(e) || m.notes_view_err_delete()
    }
  }

  // Escape dismissal for the move-to-folder modal.  Backdrop
  // click is handled by the modal itself; this is just for
  // keyboard.
  $effect(() => {
    if (!movingNote) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') movingNote = null
    }
    document.addEventListener('keydown', onKey)
    return () => document.removeEventListener('keydown', onKey)
  })

  // Outside-click + Escape dismissal for the folder action menu.
  // setTimeout(..., 0) so the click that *opened* the menu doesn't
  // immediately close it (the document mousedown listener fires
  // *before* the click on the trigger settles).
  $effect(() => {
    if (!folderMenu) return
    const onMouseDown = () => (folderMenu = null)
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') folderMenu = null
    }
    const t = setTimeout(() => {
      document.addEventListener('mousedown', onMouseDown)
      document.addEventListener('keydown', onKey)
    }, 0)
    return () => {
      clearTimeout(t)
      document.removeEventListener('mousedown', onMouseDown)
      document.removeEventListener('keydown', onKey)
    }
  })

  // Auto-focus the inline draft input the moment the row mounts.
  // The effect re-runs when `creatingFolder` flips on; the
  // bind:this is populated by the time the effect commits.
  $effect(() => {
    if (creatingFolder && newFolderInput) {
      newFolderInput.focus()
      newFolderInput.select()
    }
  })

  // ── Note CRUD wired to the new write-through commands ───────
  let opening = 0
  async function openNote(note: Note) {
    if (note.id === selectedId) return
    const mine = ++opening
    if ((await mayLeave(draft)) && mine === opening) showNote(note)
  }

  function showNote(note: Note) {
    const ncId = note.nextcloud_account_id
    const noteId = note.id
    const mine = new OpenDraft(draftOf(note), note.etag, {
      save: async (changes, etag) => {
        const updated = await api.notes.updateNextcloudNote({ ncId, noteId, etag, ...changes })
        putNote(updated)
        return updated.etag
      },
      onconflict: async () => {
        const newer = await api.notes.getNextcloudNote({ ncId, noteId })
        if (confirm(m.draft_conflict_confirm())) return newer.etag
        putNote(newer)
        if (draft === mine) showNote(newer)
        return null
      },
    })
    selectedId = noteId
    draft = mine
  }

  function draftOf(note: Note): NoteDraft {
    return { title: note.title, content: note.content }
  }

  /** The open note is gone, or makes room for another account. */
  function closeNote() {
    draft?.discard()
    draft = null
    selectedId = null
  }

  /** Back to the list, with the open text saved first. */
  async function clearSelection() {
    if (await mayLeave(draft)) closeNote()
  }

  /** The list as a sync found it, and the open note with it. */
  function showSynced(list: Note[]) {
    const open = list.find((n) => n.id === selectedId)
    if (open) draft?.refresh(draftOf(open), open.etag)
    // Deleted elsewhere, but there is text that isn't saved.
    const kept = !open && draft?.dirty ? notes.filter((n) => n.id === selectedId) : []
    if (!open && kept.length === 0) closeNote()
    notes = [...list, ...kept]
  }

  async function newNote() {
    if (!accountId || !(await mayLeave(draft))) return
    // A note made inside a folder belongs to that folder.
    const category = selection.kind === 'category' ? selection.path : ''
    try {
      const created = await api.notes.createNextcloudNote({
        ncId: accountId,
        title: '',
        content: '',
        category,
      })
      putNote(created)
      if (created.nextcloud_account_id === accountId) showNote(created)
    } catch (e) {
      error = formatError(e) || m.notes_view_err_create()
    }
  }

  async function deleteSelected() {
    const note = notes.find((n) => n.id === selectedId)
    if (!note) return
    const label = note.title.trim() || m.notes_view_this_note()
    if (confirm(m.notes_view_delete_confirm({ title: label }))) await deleteNote(note)
  }

  async function toggleFavorite() {
    const note = notes.find((n) => n.id === selectedId)
    if (!note) return
    try {
      await changeNote(note, { favorite: !note.favorite })
    } catch (e) {
      error = formatError(e) || m.notes_view_err_favorite()
    }
  }

  /** "Send as mail" — opens Compose with the note as the seed.
   *  `bodyAboveSignature` lands the markdown body where the
   *  user would normally be typing, with their signature below
   *  it; without it the recipient gets "(blank) → signature →
   *  note content" which reads as a forwarded artefact. */
  function sendAsMail() {
    if (!draft) return
    const note = draft.values
    oncompose({
      subject: note.title || m.notes_view_untitled_note(),
      bodyText: note.content,
      bodyAboveSignature: true,
    })
  }

  function fmtDate(epochSecs: number): string {
    if (!epochSecs) return ''
    const d = new Date(epochSecs * 1000)
    const now = new Date()
    const sameDay = d.toDateString() === now.toDateString()
    if (sameDay) {
      return d.toLocaleTimeString(getLocale(), { hour: '2-digit', minute: '2-digit' })
    }
    return d.toLocaleDateString(getLocale(), { month: 'short', day: 'numeric' })
  }

  /** The first words, without the marks of Markdown. */
  function preview(note: Note): string {
    const lines = note.content
      .slice(0, 400)
      .split('\n')
      .map((l) => l.replace(/^[\s#>*-]+(\[[ xX]\] )?|[*_`]/g, '').trim())
      .filter(Boolean)
    const title = note.title.trim()
    return (lines[0] === title ? lines.slice(1) : lines).join(' ')
  }

  function selectionMatches(s: Selection, candidate: Selection): boolean {
    if (s.kind !== candidate.kind) return false
    if (s.kind === 'category' && candidate.kind === 'category') {
      return s.path === candidate.path
    }
    return true
  }

  function toggleCollapsed(path: string) {
    const next = new Set(collapsedFolders)
    if (next.has(path)) next.delete(path)
    else next.add(path)
    collapsedFolders = next
  }

  const buckets = $derived([
    { kind: 'all' as const, icon: 'notes' as const, label: m.notes_view_all_notes(), count: totalNotes },
    { kind: 'favorites' as const, icon: 'star' as const, label: m.notes_view_favorites(), count: favoriteCount },
    { kind: 'uncategorized' as const, icon: 'save-draft' as const, label: m.notes_view_uncategorized(), count: uncategorizedCount },
  ])
  const listTitle = $derived(
    selection.kind === 'category'
      ? (selection.path.split('/').at(-1) ?? '')
      : (buckets.find((b) => b.kind === selection.kind)?.label ?? ''),
  )
</script>

{#snippet folder(node: FolderNode, depth: number)}
  {const collapsed = $derived(collapsedFolders.has(node.path))}
  {const menuOpen = $derived(folderMenu?.path === node.path)}
  <div
    class="uk-nw"
    role="treeitem"
    tabindex="-1"
    aria-selected={selectionMatches(selection, { kind: 'category', path: node.path })}
    aria-expanded={node.children.length > 0 ? !collapsed : undefined}
    oncontextmenu={(e) => {
      e.preventDefault()
      const p = cursorAnchor(e)
      openFolderMenu(node.path, p.x, p.y)
    }}
    ondragover={(e) => onFolderDragOver(e, node.path)}
    ondragleave={() => onFolderDragLeave(node.path)}
    ondrop={(e) => void onFolderDrop(e, node.path)}
  >
    <button
      type="button"
      class={[
        'uk-nr',
        selectionMatches(selection, { kind: 'category', path: node.path }) && 'on',
        dragOverFolder === node.path && 'shadow-[inset_0_0_0_1.5px_var(--uk-acc)]',
      ]}
      style="padding-left: {10 + depth * 18}px"
      onclick={() => (selection = { kind: 'category', path: node.path })}
    >
      <Icon name="files" size={18} />
      <span class="uk-el">{node.name}</span>
      {#if node.descendantCount > 0}<span class="uk-n font-normal!">{node.descendantCount}</span>{/if}
    </button>
    {#if node.children.length > 0}
      <button
        type="button"
        class="uk-ib t uk-hov right-8!"
        title={collapsed ? m.notes_view_expand_folder() : m.notes_view_collapse_folder()}
        aria-label={collapsed ? m.notes_view_expand_folder() : m.notes_view_collapse_folder()}
        onclick={() => toggleCollapsed(node.path)}
      >
        <Icon name={collapsed ? 'caret-right' : 'caret-down'} size={14} />
      </button>
    {/if}
    <button
      type="button"
      class={['uk-ib t uk-hov', menuOpen && 'on']}
      title={m.notes_view_folder_actions()}
      aria-label={m.notes_view_folder_actions()}
      aria-haspopup="menu"
      onclick={(e) => {
        const box = anchorRect(e.currentTarget)
        openFolderMenu(node.path, box.left, box.bottom + 4)
      }}
    >
      <Icon name="more" size={16} />
    </button>
  </div>
  {#if !collapsed}
    {#each node.children as child (child.path)}{@render folder(child, depth + 1)}{/each}
  {/if}
{/snippet}

<aside class="uk-side" aria-label={m.notes_view_title()}>
  <button class="uk-btn pri flex-none" disabled={!accountId} onclick={newNote}>
    <Icon name="plus" size={18} />
    {m.notes_view_new_note()}
  </button>
  {#if accounts.length > 1}
    <Select
      size="sm"
      class="my-1 w-full"
      ariaLabel={m.tasks_view_account()}
      bind:value={() => accountId, (v) => void selectAccount(v)}
      options={accounts.map((a) => ({ value: a.id, label: a.display_name || a.username }))}
    />
  {/if}
  <div class="uk-col gap-1 pt-1">
    {#each buckets as b (b.kind)}
      <!-- Dropping a note on "Uncategorized" takes it out of its folder. -->
      <button
        class={[
          'uk-nr',
          selection.kind === b.kind && 'on',
          b.kind === 'uncategorized' && dragOverFolder === '' && 'shadow-[inset_0_0_0_1.5px_var(--uk-acc)]',
        ]}
        onclick={() => (selection = { kind: b.kind })}
        ondragover={(e) => b.kind === 'uncategorized' && onFolderDragOver(e, '')}
        ondragleave={() => b.kind === 'uncategorized' && onFolderDragLeave('')}
        ondrop={(e) => b.kind === 'uncategorized' && void onFolderDrop(e, '')}
      >
        <Icon name={b.icon} size={18} />
        <span class="uk-el">{b.label}</span>
        <span class="uk-n font-normal!">{b.count}</span>
      </button>
    {/each}
    <div class="uk-col gap-1" role="tree" aria-label={m.notes_view_folders()}>
      {#each folderTree as root (root.path)}{@render folder(root, 0)}{/each}
    </div>
    {#if creatingFolder}
      <div class="uk-nr hover:bg-transparent!">
        <Icon name="files" size={18} />
        <input
          bind:this={newFolderInput}
          bind:value={newFolderName}
          type="text"
          class="uk-fld h-7! px-2!"
          placeholder={m.notes_view_new_folder_placeholder()}
          aria-label={m.notes_view_new_folder_placeholder()}
          onkeydown={(e) => {
            if (e.key === 'Enter') {
              e.preventDefault()
              commitAddFolder()
            } else if (e.key === 'Escape') {
              e.preventDefault()
              cancelAddFolder()
            }
          }}
          onblur={commitAddFolder}
        />
      </div>
    {:else}
      <button type="button" class="uk-nr" disabled={!accountId} onclick={startAddFolder}>
        <Icon name="add-folder" size={18} />
        <span class="uk-el">{m.notes_view_add_folder()}</span>
      </button>
    {/if}
  </div>
</aside>

<main class={['uk-sheet', draft && 'uk-rd']}>
  <section
    class="uk-list"
    aria-label={listTitle}
    {@attach resizableSidebar({ key: 'notes.listColumn', defaultWidth: 300, min: 220, max: 600 })}
  >
    <div class="uk-lh">
      <h2 class="uk-grow uk-el">{listTitle}</h2>
      <button
        class="uk-ib t"
        disabled={!accountId || syncing}
        title={syncing ? m.notes_view_syncing() : m.notes_view_sync_title()}
        aria-label={syncing ? m.notes_view_syncing() : m.notes_view_sync()}
        onclick={() => void manualSync()}
      >
        <Icon name={syncing ? 'loading' : 'sync'} size={16} />
      </button>
    </div>
    <div class="uk-lf"><SearchInput bind:value={searchQuery} placeholder={m.notes_view_search_placeholder()} /></div>
    {#if error}
      <div class="uk-note err mx-3.5 mb-2" role="alert"><span class="uk-tx">{error}</span></div>
    {/if}
    <div class="uk-scr pb-3">
      {#if accounts.length === 0 && !loading}
        <p class="uk-empty">{m.notes_view_no_account()}</p>
      {:else if loading && notes.length === 0}
        <p class="uk-empty">{m.notes_view_loading()}</p>
      {:else}
        {#each filteredNotes as n (n.id)}
          <div
            class={['uk-mr', selectedId === n.id && 'on']}
            draggable="true"
            role="listitem"
            ondragstart={(e) => onNoteDragStart(e, n)}
          >
            <button class="uk-col min-w-0 flex-1 gap-0.5 rounded-[10px] px-3 py-2.5 text-start" onclick={() => openNote(n)}>
              <span class="uk-r w-full">
                <span class={['uk-grow uk-el', selectedId === n.id && 'font-semibold']}>{n.title || m.notes_view_untitled()}</span>
                {#if n.favorite}
                  <span class="text-accent-text" title={m.notes_view_favorites()}><Icon name="star" size={14} /></span>
                {/if}
              </span>
              <span class="uk-sm uk-m uk-el w-full">{fmtDate(n.modified)}{preview(n) ? `, ${preview(n)}` : ''}</span>
            </button>
            <div class="uk-qa">
              <button
                type="button"
                class="uk-ib t"
                title={m.notes_view_move_to_folder()}
                aria-label={m.notes_view_move_to_folder()}
                onclick={() => startMoveNote(n)}
              >
                <Icon name="move-to-folder" size={16} />
              </button>
              <button type="button" class="uk-ib t d" title={m.notes_view_delete()} aria-label={m.notes_view_delete()} onclick={() => void deleteNote(n)}>
                <Icon name="trash" size={16} />
              </button>
            </div>
          </div>
        {:else}
          <p class="uk-empty">
            {searchQuery.trim()
              ? m.notes_view_no_match({ query: searchQuery.trim() })
              : selection.kind === 'all'
                ? m.notes_view_empty()
                : m.notes_view_empty_folder()}
          </p>
        {/each}
      {/if}
    </div>
  </section>

  <section class="uk-read">
    {#if draft}
      {const open = $derived(notes.find((n) => n.id === selectedId))}
      {#if open}
        <div class="uk-bar">
          <button class="uk-ib uk-only-s" title={m.mail_view_back()} aria-label={m.mail_view_back()} onclick={clearSelection}>
            <Icon name="arrow-left" size={18} />
          </button>
          <span class={['uk-sm uk-grow uk-el pl-1.5', draft.status === 'error' ? 'text-err' : 'uk-m']} aria-live="polite">
            {[
              draft.status === 'saving'
                ? m.notes_view_saving()
                : draft.status === 'saved'
                  ? m.notes_view_saved()
                  : draft.status === 'error'
                    ? m.notes_view_save_failed()
                    : '',
              ...open.category.split('/'),
            ]
              .filter(Boolean)
              .join(', ')}
          </span>
          <button class={['uk-btn sml', showPreview ? 'sel' : 'q']} aria-pressed={showPreview} onclick={() => (showPreview = !showPreview)}>
            <Icon name="eye" size={16} />
            {m.notes_view_preview()}
          </button>
          <button class="uk-btn sml q" title={m.notes_view_send_as_mail()} onclick={sendAsMail}>
            <Icon name="sent" size={16} />
            <span class="uk-hid-m">{m.notes_view_as_mail()}</span>
          </button>
          <button
            class={['uk-ib', open.favorite && 'on']}
            title={open.favorite ? m.notes_view_unstar() : m.notes_view_star()}
            aria-label={open.favorite ? m.notes_view_unstar() : m.notes_view_star()}
            aria-pressed={open.favorite}
            onclick={toggleFavorite}
          >
            <Icon name="star" size={18} />
          </button>
          <button class="uk-ib" title={m.notes_view_move_to_folder()} aria-label={m.notes_view_move_to_folder()} onclick={() => startMoveNote(open)}>
            <Icon name="move-to-folder" size={18} />
          </button>
          <button class="uk-ib d" title={m.notes_view_delete_note()} aria-label={m.notes_view_delete_note()} onclick={deleteSelected}>
            <Icon name="trash" size={18} />
          </button>
        </div>
        <NotesMarkdownEditor
          bind:value={draft.values.content}
          {showPreview}
          accountId={mailAccountId}
          {onopenmail}
          noteId={selectedId}
          {autoLoadRemoteImages}
        >
          {#snippet heading()}
            {#if draft}
              <input
                class="uk-bare h-9 text-[23px] font-semibold"
                placeholder={m.notes_view_title_placeholder()}
                aria-label={m.notes_view_title_placeholder()}
                bind:value={draft.values.title}
              />
            {/if}
          {/snippet}
        </NotesMarkdownEditor>
      {/if}
    {:else}
      <p class="uk-empty">{m.notes_view_editor_empty()}</p>
    {/if}
  </section>
</main>

{#if movingNote}
  {const currentCat = $derived(movingNote.category)}
  {const q = $derived(moveFilter.trim().toLowerCase())}
  <!-- svelte-ignore a11y_click_events_have_key_events a11y_no_static_element_interactions -->
  <div
    class="uk-veil dim"
    role="dialog"
    aria-modal="true"
    aria-label={m.notes_view_move_to_folder()}
    tabindex="-1"
    onclick={(e) => {
      if (e.target === e.currentTarget) movingNote = null
    }}
  >
    <div class="uk-dlg max-h-[min(640px,80vh)] gap-3! p-0! pt-5!">
      <header class="uk-r pl-6 pr-4">
        <h2 class="uk-h2 uk-grow">{m.notes_view_move_to_folder()}</h2>
        <button class="uk-ib" title={m.notes_view_close()} aria-label={m.notes_view_close()} onclick={() => (movingNote = null)}>
          <Icon name="close" size={18} />
        </button>
      </header>
      <div class="px-6"><SearchInput bind:value={moveFilter} placeholder={m.notes_view_filter_folders()} /></div>
      <div class="uk-scr flex flex-col gap-0.5 px-3.5 pb-4">
        {#if !q}
          <button
            class="uk-nr disabled:opacity-55"
            disabled={currentCat === ''}
            title={currentCat === '' ? m.notes_view_already_uncategorized() : m.notes_view_move_to_uncategorized()}
            onclick={() => pickMoveTarget('')}
          >
            <Icon name="save-draft" size={18} />
            <span class="uk-el">{m.notes_view_uncategorized()}</span>
          </button>
        {/if}
        {#each allFolderPaths.filter((path) => path.toLowerCase().includes(q)) as path (path)}
          <button
            class="uk-nr disabled:opacity-55"
            disabled={path === currentCat}
            title={path === currentCat ? m.notes_view_already_in_folder() : m.notes_view_move_to_path({ path })}
            onclick={() => pickMoveTarget(path)}
          >
            <Icon name="files" size={18} />
            <span class="uk-el">{path}</span>
          </button>
        {:else}
          <p class="uk-m px-2.5 py-2">{q ? m.notes_view_move_no_match() : m.notes_view_move_no_folders()}</p>
        {/each}
      </div>
    </div>
  </div>
{/if}

{#if folderMenu}
  <div
    class="uk-menu fixed! z-60! min-w-[200px]!"
    style="left: {folderMenu.x}px; top: {folderMenu.y}px"
    {@attach keepOnScreen}
    role="menu"
    tabindex="-1"
    onmousedown={(e) => e.stopPropagation()}
  >
    <button class="uk-mi d" role="menuitem" disabled={folderOpBusy} onclick={() => startRemoveFolder(folderMenu!.path)}>
      <Icon name="delete-folder" size={18} />
      {m.notes_view_remove_folder()}
    </button>
  </div>
{/if}

<!-- Confirmation modal for destructive folder removal.  Pending
     folders skip this — they have no notes attached, so dropping
     them is a no-op the user shouldn't have to confirm. -->
{#if folderDeleteConfirm}
  <div
    class="uk-veil dim"
    role="dialog"
    aria-modal="true"
    tabindex="-1"
    onmousedown={(e) => {
      if (e.target === e.currentTarget) cancelRemoveFolder()
    }}
    {@attach closeOnEscape(cancelRemoveFolder)}
  >
    <div class="uk-dlg">
      <h2 class="uk-h2">
        {m.notes_view_folder_delete_title({ path: folderDeleteConfirm.path })}
      </h2>
      <p class="uk-s2">
        {m.notes_view_folder_delete_body({ count: folderDeleteConfirm.affectedCount })}
      </p>
      <div class="uk-r justify-end">
        <button
          class="uk-btn q"
          onclick={cancelRemoveFolder}
          disabled={folderOpBusy}
        >{m.notes_view_cancel()}</button>
        <button
          class="uk-btn dng"
          onclick={confirmRemoveFolder}
          disabled={folderOpBusy}
        >{folderOpBusy ? m.notes_view_removing() : m.notes_view_remove()}</button>
      </div>
    </div>
  </div>
{/if}
