<script lang="ts">
  /**
   * App.svelte — root component and simple view router.
   *
   * On startup, it asks the Rust backend how many accounts exist:
   *   - 0 accounts → show the AccountSetup wizard
   *   - 1+ accounts → show the main inbox (3-panel layout)
   *
   * The user can also navigate to SettingsView from the sidebar.
   * This is a simple state-based "router" — no URL routing needed
   * since this is a desktop app, not a website.
   */

  import { untrack } from 'svelte'
  import { reportFilesSetAside } from './lib/filesSetAside'
  import { answerFarewell, mayLeaveAll } from './lib/saveWork'
  import * as api from './lib/api'
  import type { Profile } from './lib/api'
  import { clampToViewport, cursorAnchor } from './lib/coords'
  import { isNextcloudSource } from './lib/ncSources'
  import type { UnlistenFn } from '@tauri-apps/api/event'
  import { joinAddressList } from './lib/fromHeader'
  import {
    answerFromOutbox,
    reopenedDraft,
  } from './lib/mailDraft'
  import { DecryptPrompt } from './lib/decryptPrompt.svelte'
  import DecryptPromptDialog from './lib/DecryptPromptDialog.svelte'
  import ForwardAttachmentsDialog from './lib/ForwardAttachmentsDialog.svelte'
  import { setMailtoHandler } from './lib/links'
  import Icon from './lib/Icon.svelte'
  import TopBar, { type ShellView } from './lib/TopBar.svelte'
  import DayHorizon from './lib/DayHorizon.svelte'
  import { dayPlace } from './lib/dayHorizon'
  import DayPanel from './lib/DayPanel.svelte'
  import { logoStyle } from './lib/logoStyle.svelte'
  import { initUpdater, type AppSettingsUpdater } from './lib/updaterStore.svelte'
  import Sidebar from './lib/Sidebar.svelte'
  import MailList from './lib/MailList.svelte'
  import MailView from './lib/MailView.svelte'
  import AccountSetup from './lib/AccountSetup.svelte'
  import SettingsView, { type SettingsCategory } from './lib/SettingsView.svelte'
  import WelcomeTour from './lib/WelcomeTour.svelte'
  import LockScreen from './lib/LockScreen.svelte'
  import FullscreenState from './lib/FullscreenState.svelte'
  import { profileWindowTitle, renderWindowIcon } from './lib/profileIcon'
  import Compose, {
    type Attachment as ComposeAttachment,
    type ComposeInitial,
    type SendFailurePayload,
  } from './lib/Compose.svelte'
  import ContactsView from './lib/ContactsView.svelte'
  import { contactsStore } from './lib/contactsStore.svelte'
  import { accountsStore } from './lib/accountsStore.svelte'
  import { archivesStore } from './lib/archivesStore.svelte'
  import { firstArchiveFolder, isArchive } from './lib/archives'
  import MailImport from './lib/MailImport.svelte'
  import MailImportsDialog from './lib/MailImportsDialog.svelte'
  import { hasProblem, mailImportsStore } from './lib/mailImportsStore.svelte'
  import { profileStore } from './lib/profileStore.svelte'
  import CalendarView from './lib/CalendarView.svelte'
  import { openMailFileInStandaloneWindow } from './lib/standaloneMailFileWindow'
  import OutboxList, { type OutboxRowDto } from './lib/OutboxList.svelte'
  import type { FilesArea } from './lib/FilesNav.svelte'
  import FilesView from './lib/FilesView.svelte'
  import SharesView from './lib/SharesView.svelte'
  import FormsView from './lib/FormsView.svelte'
  import TalkView from './lib/TalkView.svelte'
  import NotesView from './lib/NotesView.svelte'
  import TasksView from './lib/TasksView.svelte'
  import { openMailInStandaloneWindow } from './lib/standaloneMailWindow'
  import { openComposeInStandaloneWindow } from './lib/standaloneComposeWindow'
  import { openEventEditorInStandaloneWindow } from './lib/standaloneEventEditorWindow'
  import { resizableSidebar } from './lib/resizableSidebar'
  import EventEditor, { type SavedEvent } from './lib/EventEditor.svelte'
  import {
    buildForwardInitial,
    buildMeetingReplyInitial,
    buildReplyAllInitial,
    buildReplyInitial,
    type DraftMail,
    downloadForwardAttachments,
    type ForwardableMail,
    type OpenMail,
    type ReplyableMail,
  } from './lib/mailAnswers'
  import { type MeetingDraft, meetingFromIcsFile, meetingFromMail, meetingWithPerson } from './lib/meetingDraft'
  import {
    createTaskFromMail,
    type MailRefWithSubject,
    saveMailAsNote,
  } from './lib/mailToNextcloud'
  import { ExternalOpens } from './lib/externalOpens'
  import { removals } from './lib/undo.svelte'
  import {
    DesktopNotifications,
    type MessageReminder,
    type NewMail,
  } from './lib/notifications'
  import { parseMailtoUrl, type MailtoParsed } from './lib/mailtoUrl'
  import { unifiedSpecialKind } from './lib/unifiedFolders'
  import SearchPanel, {
    type SearchScope,
    type SearchFilters,
  } from './lib/SearchPanel.svelte'
  import SearchResults from './lib/SearchResults.svelte'
  import {
    applyTheme,
    installSystemModeListener,
    setCustomThemes,
    type ThemeMode,
    type ThemeOption,
  } from './lib/theme'
  import {
    applyUiScale,
    clampScale,
    effectiveScale,
    UI_SCALE_STEP,
  } from './lib/uiScale'
  import { locales } from './paraglide/runtime'
  import { m } from './paraglide/messages'
  import { changeAppSettings } from './lib/appSettings'
  import { formatError } from './lib/errors'
  import { folderRolesStore } from './lib/folderRolesStore.svelte'
  import { isSameMessage, messageKey, refOf, type MessageRef } from './lib/messageRef'
  import { setWindowProfile } from './lib/profileLocalStorage'
  import { shareSettingsSnapshot } from './lib/settingsBundle'

  // ── Window profile (#535) ───────────────────────────────────
  // `profile-*` windows carry their profile id in the URL; the
  // static main window doesn't (the backend resolves its startup
  // profile).  The seed only pre-paints profile-scoped UI — the
  // backend registry stays authoritative via profileStore.load().
  interface Props {
    initialProfileId?: string | null
  }
  let { initialProfileId = null }: Props = $props()
  // One-shot on purpose: the URL param never changes for a living
  // window, and load() takes over from the seed immediately.
  // svelte-ignore state_referenced_locally
  profileStore.seed(initialProfileId)

  // ── View state ──────────────────────────────────────────────
  // Which view is currently shown. Starts as 'loading' until we
  // check whether any accounts exist.
  type View =
    | 'loading'
    | 'setup'
    | 'inbox'
    | 'settings'
    | 'contacts'
    | 'calendar'
    | 'files'
    | 'shares'
    | 'forms'
    | 'talk'
    | 'notes'
    | 'tasks'
  let currentView = $state<View>('loading')


  // ── Inbox state ─────────────────────────────────────────────
  // All configured mail accounts and which one the user is currently
  // looking at. The list itself lives in the shared `accountsStore`
  // (#534) so Settings and this shell stop keeping duplicate copies;
  // the derived alias keeps every existing read site untouched.
  // Which account is *active* stays App-level state — that's
  // selection, not data. `activeAccountEmail` is derived from the
  // list so it stays consistent if an account's email is edited in
  // settings.
  const accounts = $derived(accountsStore.list)
  let activeAccountId = $state<string | null>(null)
  /** The mail archive on screen (#658), `null` while an account is.
   *  `activeAccountId` keeps pointing at a real account meanwhile:
   *  that one sends mail and feeds everything outside the mail view. */
  let activeArchiveId = $state<string | null>(null)
  /** Whose folders and messages the mail view shows. */
  const mailAccountId = $derived(activeArchiveId ?? activeAccountId)

  // ── Nextcloud capability snapshot (#189) ────────────────────
  // Drives which tabs (Contacts / Calendar / Files / Talk / Notes)
  // the top bar shows at all.  Aggregated from
  // every connected NC account: a feature is "available" if any
  // one account exposes it.  Refreshed on the same `loadAppPrefs`
  // tick that hydrates the rest of the shell so a user adding a
  // Nextcloud account in Settings sees the tabs update on close.
  interface NextcloudAccountWithCaps {
    id: string
    capabilities?: {
      talk?: boolean
      files?: boolean
      caldav?: boolean
      carddav?: boolean
      notes?: boolean
      tasks?: boolean
      forms?: boolean
    } | null
  }
  // Settings category persistence (#318) — lifted out of
  // SettingsView so a remount (e.g. user clicks a freshly-revealed
  // Nextcloud integration icon and then comes back to Settings) keeps
  // the user on the category they were last viewing instead of
  // snapping back to General.
  let settingsCategory = $state<SettingsCategory>('general')

  let ncCaps = $state({
    /** True when at least one NC account is connected — gates
     *  every integration icon at once.  Without this, a user
     *  who hasn't added a Nextcloud account yet would still see
     *  the integration nav, click into one, and hit a "no
     *  accounts" empty state. */
    hasAny: false,
    contacts: false,
    calendar: false,
    files: false,
    talk: false,
    notes: false,
    tasks: false,
    forms: false,
  })

  async function refreshNextcloudCapabilities() {
    try {
      const list = await api.nextcloud.getNextcloudAccounts()
      const any = (pred: (a: NextcloudAccountWithCaps) => boolean) =>
        list.some(pred)
      ncCaps = {
        hasAny: list.length > 0,
        contacts: any((a) => a.capabilities?.carddav === true),
        calendar: any((a) => a.capabilities?.caldav === true),
        files: any((a) => a.capabilities?.files === true),
        talk: any((a) => a.capabilities?.talk === true),
        notes: any((a) => a.capabilities?.notes === true),
        // Tasks reuses CalDAV under the hood, so the chip lights
        // up whenever the server has the Tasks app installed *and*
        // CalDAV is reachable.  We gate on both so a server with
        // Tasks navigation but no DAV (impossible in practice, but
        // future-proofs against partial setups) doesn't surface a
        // dead icon.
        tasks: any((a) => a.capabilities?.tasks === true && a.capabilities?.caldav === true),
        forms: any((a) => a.capabilities?.forms === true),
      }
    } catch (e) {
      console.warn('refreshNextcloudCapabilities failed', e)
      // Leave the previous snapshot in place on failure — better
      // to keep a stale "available" answer than to flicker icons
      // off because of a transient IPC error.
    }
  }

  // ── Database lock state (#164 Phase 1B) ─────────────────────
  // Cache may be in FIDO-only mode at boot; in that case the
  // lock screen mounts ahead of every other view and the rest
  // of the app stays inert until the user authenticates.
  interface DatabaseStatus {
    locked: boolean
    needsSetup: boolean
    methods: {
      kind: 'fido_prf' | 'passphrase'
      credentialId: string
      label: string
      salt: string
      createdAt: number
    }[]
    attemptsRemaining: number | null
  }
  let dbStatus = $state<DatabaseStatus | null>(null)
  let dbStatusError = $state('')
  /** (Re-)query the lock state.  Named so `switchProfile` (#535)
   *  can re-run it against the new profile's database — the lock
   *  screen is per-profile now. */
  async function refreshDatabaseStatus(): Promise<void> {
    try {
      dbStatus = await api.settings.databaseStatus()
    } catch (e) {
      console.warn('database_status failed', e)
      dbStatusError = String(e)
      // Fail-open: assume unlocked so the user isn't trapped on
      // a blank screen if the IPC went wrong.  Real lock-state
      // bugs surface as "every other IPC errors with locked".
      dbStatus = { locked: false, needsSetup: false, methods: [], attemptsRemaining: null }
    }
  }
  $effect(() => {
    void refreshDatabaseStatus()
  })
  function onUnlocked() {
    if (dbStatus) dbStatus = { ...dbStatus, locked: false }
  }
  const activeAccountEmail = $derived(
    accounts.find((a) => a.id === activeAccountId)?.email ?? '',
  )
  // Unified-inbox mode: when on, MailList aggregates INBOX across all
  // accounts. `activeAccountId` stays pointed at a real account so the
  // sidebar's folder tree, integrations, and default Compose-from
  // continue to have a sensible "current account" — the unified view
  // is an overlay on top, not a replacement for the active account.
  let unifiedMode = $state(false)
  /** The open mail.  In the unified views its account and folder are the
   *  row's own, not the ones the sidebar shows. */
  let selectedMessage = $state<MessageRef | null>(null)
  // Compose modals (#292).  Each user-triggered Compose pushes a
  // new entry; the entry with `id === activeComposeId` is the one
  // currently rendered as a full-screen modal, everyone else sits
  // dormant (display:none) so their Tiptap editor, attachments,
  // Talk-room token, and share-link bookkeeping survive the
  // minimise round-trip without re-mount.  When `activeComposeId`
  // is null every entry is minimised — the shrunken-composes bar
  // surfaces them as buttons in the mail view's bottom-right.
  interface ComposeEntry {
    id: string
    accountId: string
    initial: ComposeInitial
    initialError: string
    /** Live mirror of the Compose's subject field (#292).  Seeded
     *  from `initial.subject`, then kept in sync via Compose's
     *  `onsubjectchange` callback so the shrunken-bar tab label
     *  follows the user's typing.  Reading from `initial.subject`
     *  alone would freeze the label at open time. */
    currentSubject: string
    /** Stable handle on this Compose's internal `cancel` function
     *  (#292).  Wired up by `oncancelref` at mount.  Lets the
     *  shrunken-bar × discard a draft without restoring the modal
     *  first — `cancel` runs the Talk-room delete + share-link
     *  cleanup + draft-source expunge that a naive entry-removal
     *  would skip. */
    cancelFn?: () => void
    /** Resolved with this Compose's external "append attachments"
     *  function once it has mounted and registered via
     *  `onaddattachmentsref` (#329).  The forward-with-attachments
     *  flow downloads bytes in the background after the user picks
     *  "Include" in the post-open prompt, then `await`s this to
     *  push them into an already-mounted Compose — survives the
     *  rare race where the user picks before Compose's mount
     *  effect has fired. */
    addAttachmentsReady: Promise<(atts: ComposeAttachment[]) => void>
    /** Resolver paired with `addAttachmentsReady`. */
    resolveAddAttachments: (
      fn: (atts: ComposeAttachment[]) => void,
    ) => void
    /** Live mirror of the Compose's internal `currentDraftSource`
     *  pointer (#292 follow-up).  Seeded from `initial.draftSource`
     *  and updated via Compose's `ondraftsourcechange` after every
     *  successful save.  Lets `openCompose` dedup against existing
     *  entries when "Edit draft" is invoked on a UID that's
     *  already represented by an in-flight Compose — without this,
     *  re-opening a minimised draft from the Drafts folder pushes
     *  a second Compose for the same UID, and the next minimise
     *  on either copy creates a duplicate in IMAP. */
    currentDraftSource:
      | { accountId: string; folder: string; uid: number }
      | null
    /** Snapshot of "did this Compose start as an edit-from-outbox?"
     *  captured at open time.  Compose's `onclose` fires
     *  immediately on Send (#156's instant-close) before the async
     *  send pipeline reaches `invoke('send_email')`, so by the
     *  time `onsentenqueued` fires the entry has already been
     *  removed from `composes` via the per-instance closure — we
     *  close over this flag rather than relying on lookup. */
    openedAsEditOfOutbox: boolean
  }
  let composes = $state<ComposeEntry[]>([])
  let activeComposeId = $state<string | null>(null)
  // Default to INBOX — the Sidebar replaces this as soon as the user
  // picks a folder, or could switch it automatically if INBOX is absent.
  let selectedFolder = $state<string>('INBOX')
  /** Where the open mail is. */
  const messageFolder = $derived(selectedMessage?.folder ?? selectedFolder)
  // Bumped to force child lists to re-fetch (manual refresh, mark-as-read).
  let refreshToken = $state(0)
  /** Bumped when a bulk folder operation (clear spam / mark all as
   *  read, #483 follow-up) rewrote the *currently visible* folder's
   *  contents. Unlike `refreshToken` (merge-preserving), this makes
   *  MailList drop its rendered rows and repaint from the
   *  post-operation cache — required for deletions to disappear
   *  without a folder switch. */
  let mailListResetToken = $state(0)

  /** UIDs of every member of the thread the currently-open message
   *  belongs to (#289 follow-up), but **only when the open message
   *  is the head row** (the one carrying the count badge).  `null`
   *  for non-head rows, single-row messages, or no selection.
   *  Threaded through to MailView so its archive button can sweep
   *  the whole conversation in one batched IMAP move.  That move
   *  works in one folder of one account, so members elsewhere (the
   *  unified views can have them) stay where they are. */
  let currentThreadMemberUids = $derived.by((): number[] | null => {
    const open = selectedMessage
    if (!open) return null
    const members = (mailListThreadMembers.get(messageKey(open)) ?? []).map(refOf)
    // Only expand for the head row — opening a sibling and
    // archiving it shouldn't pull the rest of the thread along.
    if (!isSameMessage(members[0], open)) return null
    const here = members.filter((m) => m.accountId === open.accountId && m.folder === open.folder)
    return here.length > 1 ? here.map((m) => m.uid) : null
  })

  /** Synthetic local-only Outbox folder name (#276).  Mirror of
   *  the constant in Sidebar.svelte; same name means selecting
   *  the synthetic sidebar entry routes through the existing
   *  `selectedFolder` channel and the template here can branch
   *  on a string compare. */
  const OUTBOX_FOLDER = 'Outbox'
  /** Outlook archives have a normal folder with that name. */
  const onOutbox = $derived(!activeArchiveId && selectedFolder === OUTBOX_FOLDER)

  /** Queued-row counts per account (#290).  Drives the Sidebar's
   *  "render the synthetic Outbox folder?" decision *per active
   *  account* — previously a single global counter caused the
   *  Outbox folder to leak into every account's sidebar whenever
   *  any account had a pending send.  Refreshed via the
   *  `outbox-updated` Tauri event the backend fires whenever the
   *  queue changes shape; accounts with zero queued rows are
   *  omitted from the map. */
  let outboxCountByAccount = $state<Record<string, number>>({})
  /** Queued-row count for the *currently active* account.  Drives
   *  both the Sidebar prop and the "drain → bounce back to INBOX"
   *  redirect below.  Derived (rather than a separate $state) so
   *  it can never drift out of sync with the map. */
  let outboxCount = $derived(
    unifiedMode
      ? Object.values(outboxCountByAccount).reduce((sum, count) => sum + count, 0)
      : activeAccountId
        ? (outboxCountByAccount[activeAccountId] ?? 0)
        : 0,
  )
  /** Per-component re-fetch nonce for OutboxList — bumped on
   *  `outbox-updated` so the list reloads even when no other
   *  state change would have triggered its `$effect`. */
  let outboxRefreshToken = $state(0)
  // The per-Compose edit-from-outbox snapshot now lives on each
  // ComposeEntry (see `openedAsEditOfOutbox` in `composes` above),
  // captured at open time and consumed by `onsentenqueued` via a
  // per-instance closure on the mount block.

  // Bindable mirror of MailList's currently-rendered envelope rows.
  // Used by the auto-advance-after-delete flow (#99) to pick the
  // UID of the row directly below the one we just removed without
  // having to re-implement the cache fetch up here.  Shape mirrors
  // MailList's local `EmailEnvelope` interface — we only ever read
  // `uid` / `account_id` here, but the bind requires the full
  // shape to type-check both sides.
  type MailListEnvelope = {
    uid: number
    folder: string
    from: string
    subject: string
    date: string
    is_read: boolean
    is_starred: boolean
    account_id: string
    /** #414 — pin + priority state, mirrored so MailView's
     *  toggles can update the matching list row in place. */
    is_pinned?: boolean
    priority?: string | null
    priority_override?: string | null
    /** #415 — pending reminder time (unix seconds). */
    reminder_at?: number | null
    /** #644 — encryption / signature state, mirrored so opening a
     *  signed mail can recolour its list badge in place. */
    protection?: string | null
    signature_status?: string | null
  }
  let mailListEnvelopes = $state<MailListEnvelope[]>([])
  /** Mirror of MailList's post-merge thread membership map (#289
   *  follow-up).  Used to give MailView's archive button the full
   *  set of member UIDs when the open mail is a thread head, so a
   *  single archive click sweeps the whole conversation.  Keyed by
   *  `${account_id}::${folder}::${uid}`. */
  let mailListThreadMembers = $state<Map<string, MailListEnvelope[]>>(new Map())
  /** Whether the list shows a mail, or its filter hides it. */
  let mailListShows = $state.raw<(mail: MailListEnvelope) => boolean>(() => true)

  // Network-refresh state for the sync display at the bottom
  // left (#161).  Each child component (MailList,
  // MailView) flips its own flag while a post-cache fetch is
  // in flight; we OR them so a refresh in either pane lights
  // the same indicator.
  let mailListRefreshing = $state(false)
  let mailViewRefreshing = $state(false)
  // Set true while a `check_mail_now` from a click on an account
  // poll is in flight (#196 follow-up). The MailList /
  // MailView flags only flip when those panes do their own
  // fetch; clicking the *already-active* account avatar
  // doesn't re-mount them, so without this flag the spinner
  // wouldn't show on a re-click. Cleared in selectAccount's
  // `.finally`.
  let accountClickRefreshing = $state(false)
  const mailRefreshing = $derived(
    mailListRefreshing || mailViewRefreshing || accountClickRefreshing,
  )

  // ── Global right-click menu (#198) ───────────────────────────
  // The webview's default right-click menu (Reload / Inspect /
  // View source) shows on every surface that doesn't bind its
  // own `oncontextmenu` — confusing in a desktop app where the
  // user expects native-feeling actions.  Suppress that menu
  // app-wide and offer a small "Check mail now" fallback so a
  // right-click on inert space (toolbar, header, empty mail
  // list area) still has *some* utility.
  //
  // Custom row-level menus (mails, folders, calendars,
  // contacts) call e.preventDefault() inside their own handlers
  // before the event bubbles up here, so we read
  // `defaultPrevented` to detect "a row already claimed this"
  // and skip showing the fallback in that case.
  let appContextMenu = $state<{ x: number; y: number } | null>(null)

  $effect(() => {
    function onCtx(e: MouseEvent) {
      const customHandled = e.defaultPrevented
      e.preventDefault()
      if (customHandled) return
      appContextMenu = clampToViewport(cursorAnchor(e), 200, 150)
    }
    document.addEventListener('contextmenu', onCtx)
    return () => document.removeEventListener('contextmenu', onCtx)
  })

  /** Ctrl+wheel UI scale (#191).
   *  Captures the wheel event before the webview's native zoom
   *  kicks in.  Each tick adjusts by `UI_SCALE_STEP` (5 %) up
   *  or down within `[MIN_UI_SCALE, MAX_UI_SCALE]`.  The change
   *  is saved once the wheel rests, and flips `ui_scale_auto` off so
   *  the auto-derivation doesn't undo the user's choice on the next
   *  launch. */
  let scaleSaveTimer: ReturnType<typeof setTimeout> | undefined
  $effect(() => {
    function onWheel(e: WheelEvent) {
      if (!e.ctrlKey) return
      e.preventDefault()
      if (!appPrefs) return
      const current = effectiveScale(appPrefs.ui_scale, appPrefs.ui_scale_auto)
      // wheel-up (deltaY < 0) zooms in; wheel-down zooms out.
      const direction = e.deltaY < 0 ? +1 : -1
      const next = clampScale(current + direction * UI_SCALE_STEP)
      if (next === current) return
      // Optimistic local apply so the user sees the change
      // instantly; the persist roundtrip catches up.
      applyUiScale(next)
      const scale = { ui_scale: next, ui_scale_auto: false }
      appPrefs = { ...appPrefs, ...scale }
      clearTimeout(scaleSaveTimer)
      scaleSaveTimer = setTimeout(() => {
        void changeAppSettings((s) => Object.assign(s, scale)).catch((err) =>
          console.warn('saving the UI scale failed', err),
        )
      }, 400)
    }
    // `passive: false` so `preventDefault` is allowed — without
    // it the browser would also apply its own zoom on top of
    // ours, doubling the effect.
    window.addEventListener('wheel', onWheel, { passive: false })
    return () => window.removeEventListener('wheel', onWheel)
  })

  function closeAppContextMenu() {
    appContextMenu = null
  }

  /** Right-click → Refresh: poll the server and build the shown view
   *  anew.  Not a page reload: that would throw away every open and
   *  minimised Compose. */
  let viewEpoch = $state(0)
  function refreshFromContextMenu() {
    closeAppContextMenu()
    void api.mail.checkMailNow().catch((e) => {
      console.warn('check_mail_now during refresh failed', e)
    })
    void contactsStore.load()
    refreshToken++
    viewEpoch++
  }

  // ── Search state ────────────────────────────────────────────
  // What the search panel shows.  Stays when the panel closes, so that
  // the user can go on with the next hit.
  let searchQuery = $state('')
  let searchScope = $state<SearchScope>({})
  let searchFilters = $state<SearchFilters>({})
  /** The folder that "This folder" means, if there is one: the views over
   *  all accounts have names that exist on no server, except for the inbox. */
  const searchableFolder = $derived(
    onOutbox ? 'INBOX' : unifiedSpecialKind(selectedFolder) ? undefined : selectedFolder,
  )
  function onSearch(q: string, scope: SearchScope, filters: SearchFilters) {
    searchQuery = q
    searchScope = scope
    searchFilters = filters
  }

  // When a search hit is picked, follow its folder — the hit may
  // live in a different folder than the one currently selected
  // (e.g. "All folders" scope). Syncing the folder makes the
  // subsequent MailView fetch + sidebar highlight coherent.
  function onSelectSearchHit(mail: MessageRef) {
    // The unified views have no folder of their own to follow.
    if (!unifiedMode) selectedFolder = mail.folder
    selectedMessage = mail
    currentView = 'inbox'
    searchOpen = false
  }

  // ── Check for existing accounts on startup ──────────────────
  // Wait until the cache is actually unlocked before asking Rust
  // for the account list — `get_accounts` returns `Locked` while
  // the FIDO unlock screen is up, and that error path used to
  // route the user into the setup wizard even when accounts
  // existed.  Re-runs after `onUnlocked` flips `dbStatus.locked`.
  // `untrack` pins this effect's dependency set to `dbStatus` alone.
  // Without it, any reactive read in `checkAccounts`'s synchronous
  // prefix (before its first await) becomes a hidden dependency —
  // that's how the accountsStore extraction briefly made every list
  // write re-run this effect and bounce the user from Settings back
  // to the inbox (the #539 effect-tracking pitfall again).
  $effect(() => {
    if (dbStatus && !dbStatus.locked) {
      untrack(() => void checkAccounts())
    }
  })

  // Profile registry snapshot + `profiles-changed` subscription
  // (#534).  Machine-global state read straight off `profiles.json`
  // — no cache involved — so unlike `checkAccounts` this doesn't
  // wait for the FIDO unlock.  `init` self-guards against re-runs.
  $effect(() => {
    void profileStore.init()
  })

  // ── Window identity (#536) ──────────────────────────────────
  // Stamp this window's title + window/taskbar icon with its
  // profile: "🦊 Unkai Mail — Work" and the logo composited with
  // the profile's badge (rendered by `profileIcon.ts` — the
  // webview rasterizes emoji, Rust doesn't).  Re-runs on profile
  // switch, profile rename / re-icon, and logo-style changes.
  // Single-profile installs keep the plain name + logo.
  const currentProfile = $derived(
    profileStore.currentId ? profileStore.byId.get(profileStore.currentId) : undefined,
  )
  /** Monotonic guard: icon compositing is async, and a stale
   *  render must never overwrite a newer profile's identity. */
  let windowIdentitySeq = 0
  $effect(() => {
    if (appPrefs?.logo_style) logoStyle.current = appPrefs.logo_style
  })
  $effect(() => {
    const p = currentProfile
    const multi = profileStore.profiles.length > 1
    const style = appPrefs?.logo_style ?? 'storm'
    if (!p) return
    const title = profileWindowTitle(p, multi)
    const badge = multi ? { icon: p.icon, color: p.color } : null
    const seq = ++windowIdentitySeq
    void (async () => {
      let iconPng: Uint8Array | null = null
      try {
        iconPng = await renderWindowIcon(api.platform.assetUrl(style, 'unkai-logo'), badge)
      } catch (e) {
        console.warn('window icon compositing failed', e)
      }
      if (seq !== windowIdentitySeq) return
      try {
        await api.system.setWindowIdentity({ title, iconPng })
      } catch (e) {
        console.warn('set_window_identity failed', e)
      }
    })()
  })

  // ── Issue #16: background-sync events + desktop notifications ──

  type AppPrefs = {
    minimize_to_tray: boolean
    background_sync_enabled: boolean
    background_sync_interval_secs: number
    notifications_enabled: boolean
    start_minimized: boolean
    theme_name: string
    theme_mode: ThemeMode
    day_horizon_enabled?: boolean
    day_horizon_position?: 'bottom' | 'right'
    mail_html_white_background: boolean
    auto_load_remote_images: boolean
    auto_advance_after_remove: boolean
    /** #334 — when off, the MailList renders every envelope as
     *  its own flat row instead of bundling conversations under a
     *  single head with an expand chevron.  Default on. */
    conversation_view_enabled?: boolean
    /** #203: gates reminders for events that carry a meeting URL. */
    meeting_reminders_enabled: boolean
    /** #203: gates reminders for events without a meeting URL. */
    calendar_reminders_enabled: boolean
    /** #203 follow-up: when true, a meeting reminder firing at
     *  "now" (≤1 min lead) opens the meeting URL in the
     *  browser straight away instead of showing the popup.
     *  Off by default. */
    auto_open_meetings: boolean
    autostart_enabled: boolean
    /** User-imported Skeleton themes (#132 tier 2). */
    custom_themes?: CustomTheme[]
    /** #191: manual UI-scale multiplier applied via CSS `zoom`
     *  on the document root.  Range 0.7 .. 1.5. */
    ui_scale?: number
    /** #191: when true, `ui_scale` is ignored and the
     *  effective scale is derived from screen width on
     *  every launch.  User actions that pick an explicit
     *  scale (slider, Ctrl+wheel) flip this to false. */
    ui_scale_auto?: boolean
    /** #190: BCP-47 locale tag for the display language.  Empty
     *  means "follow `navigator.language`".  Currently only
     *  `"en"` and `"de"` are populated. */
    ui_locale?: string
    /** #190: when true, `ui_locale` is ignored and paraglide
     *  picks from `navigator.language` on launch. */
    ui_locale_auto?: boolean
    /** #165 master toggle for the URLhaus link checker.  When
     *  true, unsafe links in a rendered email get a red pill
     *  and clicking one asks first.  When false,
     *  links open without interception. */
    link_check_enabled?: boolean
    /** #260: when true, clicking a `mail://` link in a note
     *  flips the main view to the inbox at that message.
     *  When false (default) the link opens a standalone reader
     *  window so the user keeps their place in the Notes view. */
    notes_mail_open_in_view?: boolean
    /** Logo style id (Settings → About).  Drives the boot screen
     *  artwork and the base of the composited window icon (#536). */
    logo_style?: string
  }
  type CustomTheme = {
    id: string
    label: string
    description?: string
    path: string
  }

  /** The settings as they were last loaded. */
  let appPrefs = $state<AppPrefs | null>(null)

  /** The day is the line at the bottom of every view, or a bar at the right
   *  of the mail.  Never both. */
  const place = $derived(dayPlace(appPrefs, ncCaps.hasAny))
  const horizonOn = $derived(place === 'bottom')
  const dayPanelOn = $derived(place === 'right' && currentView === 'inbox' && !!activeAccountId && !!mailAccountId)
  /** Shown in the bar at the bottom.  With the line off, the bar is only
   *  there while it holds one of these; the page gets its place. */
  const draftsAside = $derived(
    composes.filter((c) => c.id !== activeComposeId).map((c) => ({ id: c.id, subject: c.currentSubject })),
  )

  const notifications = new DesktopNotifications(() => appPrefs)

  /** Best-effort startup cleanup for the Office viewer's temp area
   *  on every connected Nextcloud. If Unkai crashed mid-edit, or
   *  `office_close_attachment` errored on the way out last session,
   *  the user's `/Unkai Mail/temp` folder accumulates orphan
   *  uploads. The Rust sweeper scopes by mtime so a still-open
   *  edit window in a parallel Unkai instance doesn't get its
   *  file pulled out from under it. Failures are logged and
   *  swallowed — no toast, no UI block. */
  async function sweepNextcloudTempFiles() {
    try {
      // Office temp files only exist on real Nextclouds (#413).
      const accounts = (
        await api.nextcloud.getNextcloudAccounts()
      ).filter(isNextcloudSource)
      for (const a of accounts) {
        try {
          await api.system.viewerSweepTemp({ ncId: a.id })
        } catch (e) {
          console.warn('office_sweep_temp failed for', a.id, e)
        }
      }
    } catch (e) {
      console.warn('sweepNextcloudTempFiles: get_nextcloud_accounts failed', e)
    }
  }

  /** Event id the user clicked "Show event" for — passed
   *  through to CalendarView so it opens that event's editor.
   *  CalendarView clears it via `oneventfocused`.  Set by the
   *  `reminder-show-event` listener below when a popup window
   *  asks the main window to surface its event. */
  let calendarFocusEventId = $state<string | null>(null)

  function handleNewMail(payload: NewMail) {
    // Also without a toast.
    refreshToken++
    notifications.newMail(payload)
  }

  function handleMessageReminder(payload: MessageReminder) {
    // The backend cleared the reminder, so its marker goes away.
    refreshToken++
    notifications.messageReminder(payload)
  }

  async function loadAppPrefs() {
    // Refresh the Nextcloud capability snapshot in parallel with
    // the settings load (#189).  Doesn't depend on settings — it
    // queries `get_nextcloud_accounts` which has its own state —
    // so kicking it off as a side-fire keeps the tabs of
    // the top bar in sync after Settings closes,
    // without slowing the main settings round-trip.
    void refreshNextcloudCapabilities()

    try {
      /* The `as` keeps the null-excluding narrowing the old
       * `invoke<AppPrefs>` generic provided — the api layer's
       * `AppSettings` DTO is still a loose alias (#473). */
      appPrefs = (await api.settings.getAppSettings()) as AppPrefs
      // Wire the in-app updater's background schedule + progress
      // listener (#229).  Re-entrant: repeat loads (post-Settings-
      // save, profile switch) only refresh the store's mirrors of
      // the updater prefs.
      initUpdater(appPrefs as unknown as AppSettingsUpdater)
      // Tell the picker about the user's imported themes (#132).
      // Re-runs on every reload so imports/removals from another
      // window stay in sync.
      const list: CustomTheme[] = appPrefs.custom_themes ?? []
      const options: ThemeOption[] = list.map((t) => ({
        id: t.id,
        label: t.label,
        description: t.description ?? m.theme_imported(),
        custom: true,
      }))
      setCustomThemes(options)
      // Apply the chosen UI scale (#191).  Resolved every time
      // `get_app_settings` returns — covers the launch path AND
      // the post-Settings-save path.  `effectiveScale` honours
      // the auto/manual toggle.
      applyUiScale(
        effectiveScale(appPrefs.ui_scale, appPrefs.ui_scale_auto),
      )
      // Sync the paraglide localStorage pin with the persisted
      // settings (#190).  Paraglide reads localStorage at boot
      // and never re-checks; the actual UI language for *this*
      // process was therefore already decided by the time the
      // settings come back from disk.  We just make sure the
      // pin matches what's saved so a future restart picks up
      // the right value.  The Settings page's language picker
      // owns the in-process restart prompt — see the comment
      // there.
      //
      // #536 regression fix: the pin is MACHINE-global (one
      // localStorage origin, one paraglide boot key) while
      // `ui_locale` now lives in per-profile settings.  An
      // "automatic" profile must therefore leave any existing pin
      // alone — every fresh profile defaults to automatic, and
      // the old `removeItem` branch let merely opening a second
      // profile's window silently wipe the language the user had
      // pinned, flipping the whole app to the OS locale on the
      // next start.  Clearing the pin is reserved for the
      // Settings language picker, where flipping to automatic is
      // an explicit user gesture (it removes the key itself).
      try {
        if (
          appPrefs.ui_locale_auto === false &&
          appPrefs.ui_locale &&
          (locales as readonly string[]).includes(appPrefs.ui_locale)
        ) {
          window.localStorage.setItem('PARAGLIDE_LOCALE', appPrefs.ui_locale)
        }
      } catch {}
    } catch (err) {
      console.warn('get_app_settings failed', err)
    }
    // The settings backup needs what is in localStorage, per profile.
    void shareSettingsSnapshot()
  }

  /** Re-apply the theme + (re)install the OS-mode listener whenever
      the user's theme preferences change. The effect's cleanup
      function tears down the previous listener before the next run
      installs a new one, so we never leak `matchMedia` subscribers
      when the user toggles between System / Light / Dark. */
  $effect(() => {
    if (!appPrefs) return
    applyTheme(appPrefs.theme_name, appPrefs.theme_mode)
    return installSystemModeListener(appPrefs.theme_mode, appPrefs.theme_name)
  })

  $effect(() => {
    void reportFilesSetAside()
    const listening = api.onAppEvent('save-work', () => void answerFarewell())
    return () => void listening.then((stop) => stop())
  })

  $effect(() => {
    loadAppPrefs()
    // During the first setup the wizard has the screen, not a question
    // from the system.
    void notifications.start(() => currentView !== 'setup')
    void sweepNextcloudTempFiles()

    let unlistenNewMail: UnlistenFn | null = null
    let unlistenEventReminder: UnlistenFn | null = null
    let unlistenReminderShowEvent: UnlistenFn | null = null
    let unlistenCustomThemes: UnlistenFn | null = null
    let unlistenImportsChanged: UnlistenFn | null = null
    let unlistenImportProgress: UnlistenFn | null = null
    let unlistenCompose: UnlistenFn | null = null
    let unlistenComposeFromMail: UnlistenFn | null = null
    let unlistenEditDraftFromMail: UnlistenFn | null = null
    let unlistenMailtoFromMail: UnlistenFn | null = null
    let unlistenRespondWithMeetingFromMail: UnlistenFn | null = null
    let unlistenEventEditorSavedFromPopout: UnlistenFn | null = null
    let unlistenMailtoDeepLink: UnlistenFn | null = null
    let unlistenFileOpen: UnlistenFn | null = null
    let unlistenMailFlagsUpdated: UnlistenFn | null = null
    let unlistenOutboxUpdated: UnlistenFn | null = null
    let unlistenMessageReminder: UnlistenFn | null = null
    let unlistenNotificationClicked: UnlistenFn | null = null
    ;(async () => {
      unlistenNewMail = await api.onAppEvent('new-mail', (e) =>
        handleNewMail(e.payload),
      )
      // #415: a per-message reminder elapsed — toast it (with a
      // click-through back to the mail).
      unlistenMessageReminder = await api.onAppEvent(
        'message-reminder',
        (e) => handleMessageReminder(e.payload),
      )
      // #415: the user clicked a new-mail / reminder toast.  Rust
      // already focused this window (`show_main_window`) before
      // emitting; all that's left is routing to the message.
      unlistenNotificationClicked = await api.onAppEvent(
        'notification-clicked',
        (e) =>
          openMailInMainView(e.payload),
      )
      // #255: backend fires this whenever the answered / read /
      // starred flag on a cached envelope changes (Compose's
      // post-send marking, plus the cross-client catch-up the
      // poll path runs).  Bump the refresh token so MailList
      // re-reads the cache and the row picks up the new flags
      // without a manual refresh.
      unlistenMailFlagsUpdated = await api.onAppEvent(
        'mail-flags-updated',
        () => {
          refreshToken++
        },
      )
      // #276 / #290: backend fires `outbox-updated` whenever the
      // queue changes shape (enqueue / drain success / failure /
      // delete).  The payload now carries a *per-account* map so
      // the Sidebar can decide whether to show the synthetic
      // Outbox folder for the active account specifically,
      // instead of leaking it into every account's sidebar.
      unlistenOutboxUpdated = await api.onAppEvent('outbox-updated', (e) => {
        outboxCountByAccount = e.payload.byAccount ?? {}
        outboxRefreshToken++
        // If the user is sitting on the Outbox folder and the
        // queue it shows (the one of the active account, or all
        // of them) just drained empty, route them back to INBOX —
        // staying on an empty Outbox would just be a blank surface
        // they have to manually navigate away from.
        if (outboxCount === 0 && onOutbox) {
          selectedFolder = 'INBOX'
          selectedMessage = null
        }
        // OutboxList itself re-runs `list_outbox` on this same
        // event and emits `onselect(updatedRow | null)` —
        // that's where the preview row gets refreshed (so
        // attempt counts / last_error stay fresh) or cleared
        // (when the row drained or got deleted).
      })
      // Seed the per-account map once on startup so a queue
      // carried over from a previous session is reflected
      // without waiting for the first poll tick.
      try {
        outboxCountByAccount =
          (await api.compose.countOutboxByAccount()) ?? {}
      } catch (e) {
        console.warn('count_outbox_by_account at startup failed', e)
      }
      unlistenEventReminder = await api.onAppEvent(
        'event-reminder',
        (e) => notifications.eventReminder(e.payload),
      )
      // The reminder popup window emits this when the user
      // clicks "Show event".  We flip to the calendar view and
      // thread the event id into CalendarView so it opens the
      // editor.  The popup also calls `open_profile_window`
      // (Rust IPC) to actually bring its profile's window to the
      // foreground — JS-side `setFocus()` from a non-foreground
      // window is unreliable on Windows because of the
      // `SetForegroundWindow` lock, especially when the window
      // is hidden in the system tray.  Doing it from Rust avoids
      // that.
      unlistenReminderShowEvent = await api.onAppEvent(
        'reminder-show-event',
        (e) => {
          calendarFocusEventId = e.payload.eventId
          currentView = 'calendar'
        },
      )
      // #132: backend fires this whenever a custom theme is
      // imported / removed (in this window or another).  Re-pull
      // settings so the picker refreshes without a full reload.
      unlistenCustomThemes = await api.onAppEvent('custom-themes-changed', () =>
        loadAppPrefs(),
      )
      // #658: mail imports run in the background.
      unlistenImportsChanged = await api.onAppEvent('mail-imports-changed', () =>
        onMailImportsChanged(),
      )
      unlistenImportProgress = await api.onAppEvent('mail-import-progress', (e) =>
        mailImportsStore.applyProgress(e.payload),
      )
      unlistenCompose = await api.onAppEvent('open-compose', () => openCompose({}))
      // Standalone-mail windows (#104) emit these when the user
      // hits Reply / Reply All / Forward over there.  Per #304 the
      // resulting Compose opens as its own popped-out window so
      // the user stays on the surface they were already looking
      // at — building the initial here in the main window keeps
      // the reply / forward shaping logic in one place even
      // though the Compose itself mounts in a fresh window.
      // `accountId: mail.account_id` makes the From: picker
      // default to the account the original message lives on
      // rather than whatever account the main window happens to
      // have active.
      type ComposeFromMailPayload = {
        kind: 'reply' | 'reply-all' | 'forward'
        mail: ForwardableMail
        /** #341 — passphrase the popout collected when its local
         *  decrypt prompt ran.  Carries through so this main-window
         *  listener can decrypt forward attachments without
         *  re-prompting the user (the prompt already happened
         *  inside the popout where the user clicked Reply / Forward).
         *  Absent when the source was plaintext or the popout's
         *  cache already had a decrypted body. */
        pgpPassphrase?: string | null
        /** #341 — answer to the popout-local "include original
         *  attachments?" prompt.  `true` / `false` when the popout
         *  asked (forward with attachments); `null` when no question
         *  was needed (reply / no attachments) or the popout is an
         *  old build without the field.  Lets this listener skip
         *  re-prompting in the main window for popout-driven
         *  forwards. */
        includeAttachments?: boolean | null
      }

      unlistenComposeFromMail = await api.onAppEvent('compose-from-mail', (e: { payload: ComposeFromMailPayload }) => {
        const { kind, mail, pgpPassphrase, includeAttachments } = e.payload
        void (async () => {
          // #341 — the popped-out mail window owns its own decrypt
          // prompt (so the modal appears next to the popout the user
          // was looking at instead of stealing focus to the main
          // window).  When the popout sends a passphrase along, we
          // *skip* this main-window listener's own prompt entirely —
          // the popout has already decrypted the mail (body + the
          // inner-tree attachments are already overlaid on the
          // payload) and validated the user's key, so a second
          // prompt here would be a double prompt for the same
          // operation.  Without this bypass, the forward-needs-
          // attachment-key check inside `decryptPrompt.decrypt`
          // re-fires on every popout-originated forward of an
          // encrypted message and confuses the UI: a popout prompt
          // that does nothing because its resolver isn't the same
          // one the main window awaits, then a main-window prompt
          // the user has to fill in again.
          //
          // When `pgpPassphrase` is null/undefined either the source
          // was plaintext (no key needed) or the popout's body cache
          // was already populated and the kind isn't 'forward' — in
          // both cases `decryptPrompt.decrypt` would short-circuit
          // to a no-op anyway, but we call it for the safety-net
          // case of an old popout build that doesn't emit the
          // `pgpPassphrase` field.
          let composeReady: ForwardableMail
          let attachmentPassphrase: string | null
          // #341 — `pgpPassphrase != null` rather than truthy so
          // an empty-string passphrase (from the popout's
          // auto-unlock path) is treated as "popout has already
          // decrypted; the keychain will supply the value at
          // attachment-fetch time" rather than being mistaken
          // for the absent-field safety-net case.
          if (pgpPassphrase != null) {
            composeReady = mail
            attachmentPassphrase = pgpPassphrase
          } else {
            const ready = await decryptPrompt.decrypt(mail, kind)
            if (!ready) return
            composeReady = ready.mail
            attachmentPassphrase = ready.passphrase
          }
          // Forward needs the async builder so the
          // include-attachments popup (#329) and the
          // download_email_attachment fan-out can run before the
          // popped-out Compose window opens.  Reply / reply-all
          // stay synchronous — their initial doesn't depend on
          // the original attachments.
          const initial: ComposeInitial =
            kind === 'reply'
              ? buildReplyInitial(composeReady)
              : kind === 'reply-all'
                ? buildReplyAllInitial(composeReady, ownAddress(composeReady))
                : await buildForwardInitialForPopout(
                    composeReady,
                    attachmentPassphrase,
                    includeAttachments ?? null,
                  )
          void openComposeInStandaloneWindow({
            accountId: sendingAccountId(composeReady.account_id),
            initial,
          }).catch((err) =>
            console.warn('openComposeInStandaloneWindow from #304 failed', err),
          )
        })()
      })
      unlistenEditDraftFromMail = await api.onAppEvent(
        'edit-draft-from-mail',
        (e: { payload: { mail: DraftMail } }) => onEditDraft(e.payload.mail),
      )
      setMailtoHandler((init) => openCompose(init))
      unlistenMailtoFromMail = await api.onAppEvent('mailto-from-mail', (e: {
        payload: { init: MailtoParsed }
      }) => openCompose(e.payload.init))
      // #304 — "Respond with meeting" from a popped-out mail
      // window.  Both the EventEditor and the resulting Compose
      // open as their own popped-out windows, so the user stays
      // on the popout surface they were already looking at and
      // the main window is never pulled into the flow.  The
      // preparation work (NC account / calendars fetch, attendee
      // splitting) still runs here in the main window because
      // that's where `activeAccountEmail` lives.
      unlistenRespondWithMeetingFromMail = await api.onAppEvent('respond-with-meeting-from-mail', (e: {
        payload: { mail: ReplyableMail }
      }) => {
        void openMeetingEditorPopout(e.payload.mail)
      })
      // #304 — popped-out EventEditor emits this on save.  Build
      // the meeting-reply Compose initial here (we need
      // `activeAccountEmail` and the reply-shaping helpers, both
      // main-window-side) and open Compose as another popped-out
      // window.  `saved` is undefined when the editor closed
      // without saving — nothing to do in that case.
      unlistenEventEditorSavedFromPopout = await api.onAppEvent('event-editor-saved-from-popout', (e: {
        payload: { saved?: SavedEvent; replyTo: ReplyableMail }
      }) => {
        const { saved, replyTo } = e.payload
        if (!saved || !replyTo) return
        void openComposeInStandaloneWindow({
          accountId: sendingAccountId(replyTo.account_id),
          initial: buildMeetingReplyInitial(replyTo, saved, ownAddress(replyTo)),
        }).catch((err) =>
          console.warn(
            'openComposeInStandaloneWindow from #304 meeting flow failed',
            err,
          ),
        )
      })

      // #294 — OS-level `mailto:` handler.  When Unkai is the
      // registered system handler for the `mailto:` scheme the
      // Rust side forwards each URL through this event (both for
      // cold-start launches that arrive after `onMount` runs and
      // for second-instance launches relayed by the single-
      // instance plugin).  We parse the raw URL with the same RFC
      // 6068 helper the in-app body and notes handlers use, then
      // open Compose against the user's primary account.
      unlistenMailtoDeepLink = await api.onAppEvent(
        'unkai://mailto',
        (e) => {
          // The Rust side buffers every URL AND emits it to the
          // focused window (#535) — the shared drain consumes the
          // buffer alongside the event payload, deduped, so the
          // buffered copy can't be replayed as a spurious compose
          // by the next profile window's mount.
          void processPendingMailtoUrls(
            typeof e.payload === 'string' ? e.payload : undefined,
          )
        },
      )

      // #536 — OS-level `.eml` / `.ics` handler, the file twin of
      // the mailto channel above: a second launch with a file in
      // argv reaches the running instance through the single-
      // instance forward, and `external_open.rs` targets this
      // window when it was the most recently focused one.
      unlistenFileOpen = await api.onAppEvent(
        'unkai://open-file',
        (e) => {
          void processPendingFileOpens(
            typeof e.payload === 'string' ? e.payload : undefined,
          )
        },
      )

      // #254 — when Unkai is launched as the OS handler for an
      // .ics or .eml file (Windows registry / macOS UTI / Linux
      // .desktop), the backend buffers the paths during process
      // startup.  Pull them now, after the event listeners are
      // wired so an iCal "Show event" path can still race past us
      // if it ever overlaps.  Best-effort: any failure is logged
      // and dropped so a malformed handoff doesn't keep the user
      // staring at an empty app shell.
      void processPendingFileOpens()
      // #294 — same idea for cold-start `mailto:` URLs.  The
      // backend buffers every URL that arrived before this
      // listener was wired (argv scan + the deep-link plugin's
      // `get_current()` drain); we replay each one through the
      // same Compose entry point so a single user gesture in
      // another app reliably lands in Compose, regardless of how
      // the URL was delivered.
      void processPendingMailtoUrls()
    })()
    return () => {
      unlistenNewMail?.()
      unlistenEventReminder?.()
      unlistenReminderShowEvent?.()
      unlistenCustomThemes?.()
      unlistenImportsChanged?.()
      unlistenImportProgress?.()
      unlistenCompose?.()
      unlistenComposeFromMail?.()
      unlistenEditDraftFromMail?.()
      unlistenMailtoFromMail?.()
      unlistenRespondWithMeetingFromMail?.()
      unlistenEventEditorSavedFromPopout?.()
      unlistenMailtoDeepLink?.()
      unlistenFileOpen?.()
      unlistenMailFlagsUpdated?.()
      unlistenOutboxUpdated?.()
      unlistenMessageReminder?.()
      unlistenNotificationClicked?.()
      notifications.stop()
    }
  })

  /** Re-read the account list (through the shared `accountsStore`,
   *  #534) and reconcile the shell state that hangs off it
   *  (`activeAccountId`, message selection).
   *
   *  `keepView` (#421): the Settings panel calls this the moment an
   *  account is deleted so the sidebar drops the
   *  account immediately — but the user is still *in* Settings, so
   *  that path must not yank them back to the inbox the way the
   *  startup / setup-complete callers want. An empty list still
   *  routes to the setup wizard regardless — with zero accounts
   *  there is nothing left for Settings to manage. */
  async function checkAccounts(opts: { keepView?: boolean } = {}) {
    let list: api.Account[]
    try {
      list = await accountsStore.load()
    } catch (e) {
      console.warn('get_accounts failed:', e)
      // Accounts that were there a moment ago still are.
      if (accounts.length > 0) return
      alert(m.accounts_load_failed({ reason: formatError(e) }))
      activeAccountId = null
      currentView = 'setup'
      return
    }
    if (list.length > 0) {
      // Warm the shared contact cache (#305) so MailList rows
      // can render sender avatars on first paint instead of
      // waiting for the user to visit ContactsView.  Fires once
      // accounts are confirmed so we don't bother on the
      // first-launch setup path.  Failures stay silent — store
      // falls back to empty + initials.
      void contactsStore.load()
      // Keep the current selection if it still exists (e.g. after
      // adding another account); otherwise fall back to the
      // visually-first account.  `list` is in insertion order; the
      // sidebar renders by `sort_order`, so we sort
      // here to match — otherwise the auto-picked account isn't
      // the one the user sees at the top (#161).
      if (!activeAccountId || !list.some((a) => a.id === activeAccountId)) {
        const sorted = [...list].sort((a, b) => {
          const ao = a.sort_order ?? 0
          const bo = b.sort_order ?? 0
          if (ao !== bo) return ao - bo
          return a.id.localeCompare(b.id)
        })
        activeAccountId = sorted[0].id
        // The account the selection was scoped to is gone (deleted
        // from Settings, #421) — folder names, UIDs, and search
        // queries are all per-account, so reset them the same way
        // an explicit account switch does. On first launch this
        // just rewrites the defaults.
        selectedFolder = 'INBOX'
        selectedMessage = null
        searchQuery = ''
        searchScope = {}
        searchFilters = {}
      }
      void mailImportsStore.load()
      await archivesStore.load()
      // A removed archive can't stay on screen.
      if (activeArchiveId && !archivesStore.list.some((a) => a.id === activeArchiveId)) {
        activeArchiveId = null
        selectedFolder = 'INBOX'
        resetMessageSelection()
      }
      if (!opts.keepView) currentView = 'inbox'
    } else {
      activeAccountId = null
      currentView = 'setup'
    }
  }

  // ── Navigation handlers ─────────────────────────────────────
  function goToInbox() {
    currentView = 'inbox'
    // The user may have added / removed accounts in settings; re-read
    // the list so the sidebar and the active selection
    // reflect the current state.
    void checkAccounts()
  }

  /**
   * Switch the app to a different mail account. Called by the Sidebar
   * account picker. IMAP UIDs are per-account so keeping the open mail
   * would point at a message that doesn't exist in the new account;
   * resetting folder → INBOX keeps the landing experience predictable.
   * Also clears search state because the query was scoped to the old
   * account.
   *
   * The sentinel `"__all__"` toggles `unifiedMode` instead of changing
   * the active account — `activeAccountId` stays pointed at whatever
   * the user had before so the sidebar folder tree and integrations
   * still have a sensible default. Pinging back into a real account
   * id automatically turns unified mode off.
   */
  function selectAccount(id: string) {
    // Picking an account always means "show me
    // mail for this account" — even from calendar / contacts /
    // settings.  Flip the view
    // before any of the early-return paths so a click from
    // another view always lands you in the inbox (#161).
    const wasOnMail = currentView === 'inbox'
    if (currentView !== 'inbox') currentView = 'inbox'

    // Refresh on every click (#196): picking an account is an explicit "check this now" gesture,
    // even when that avatar is already selected (early-return
    // paths below skip the state reset, but the poll still
    // fires). New envelopes flow in via the existing `new-mail`
    // / `unread-count-updated` events the MailList already
    // subscribes to — no extra wiring needed.
    //
    // Wrap the invoke in a refresh flag (#196 follow-up) so the
    // active avatar's spinner ring shows for the duration of
    // the poll, even when re-clicking the already-active avatar
    // (which otherwise wouldn't trigger MailList's own
    // refreshing flag).
    accountClickRefreshing = true
    void api.mail.checkMailNow()
      .catch((e) => {
        console.warn('check_mail_now after picking an account failed', e)
      })
      .finally(() => {
        accountClickRefreshing = false
      })

    if (id === '__all__') {
      if (unifiedMode && wasOnMail) return
      unifiedMode = true
      activeArchiveId = null
      selectedFolder = 'INBOX'
      selectedMessage = null
      searchQuery = ''
      searchScope = {}
      searchFilters = {}
      refreshToken++
      return
    }
    if (!unifiedMode && !activeArchiveId && id === activeAccountId && wasOnMail) return
    unifiedMode = false
    activeArchiveId = null
    activeAccountId = id
    selectedFolder = 'INBOX'
    resetMessageSelection()
    refreshToken++
  }

  /** UIDs and searches belong to one account, so a switch drops them. */
  function resetMessageSelection() {
    selectedMessage = null
    searchQuery = ''
    searchScope = {}
    searchFilters = {}
  }

  /** A folder in the tree of an account that isn't the open one. */
  function selectAccountFolder(accountId: string, folder: string) {
    if (isArchive(accountId)) {
      activeArchiveId = accountId
    } else {
      activeArchiveId = null
      activeAccountId = accountId
    }
    unifiedMode = false
    currentView = 'inbox'
    resetMessageSelection()
    selectFolder(folder)
    refreshToken++
  }

  function setConversationView(on: boolean) {
    if (!appPrefs) return
    appPrefs = { ...appPrefs, conversation_view_enabled: on }
    void changeAppSettings((settings) => (settings.conversation_view_enabled = on)).catch((e) =>
      console.warn('saving the conversation view failed', e),
    )
  }

  /** The horizon reads the calendars again after the user was in one of
   *  the views that change them, or saved an event. */
  let horizonToken = $state(0)
  $effect(() => {
    void currentView
    untrack(() => horizonToken++)
  })

  /** Show a mail archive (#658).  Its folder names are its own, so the
   *  folder to start with has to be looked up first. */
  async function selectArchive(id: string) {
    const wasOnMail = currentView === 'inbox'
    currentView = 'inbox'
    if (activeArchiveId === id && wasOnMail) return
    const before = activeArchiveId
    const accountBefore = activeAccountId
    let folder: string | null = null
    try {
      folder = firstArchiveFolder(await api.mail.getCachedFolders({ accountId: id }))
    } catch (e) {
      console.warn('get_cached_folders for an archive failed:', e)
    }
    // The user went elsewhere in the meantime.
    if (activeArchiveId !== before || activeAccountId !== accountBefore) return
    unifiedMode = false
    activeArchiveId = id
    selectedFolder = folder ?? 'INBOX'
    resetMessageSelection()
    refreshToken++
  }

  /** The import wizard (#658).  Not a `currentView`: a clicked
   *  notification or mailto link changes that, and the choices made so
   *  far would be lost. */
  let mailImportOpen = $state(false)
  let mailImportsDialogOpen = $state(false)
  /** The same wizard, opened from the setup wizard. */
  let setupImporting = $state(false)

  async function onMailImported(target: { archiveId?: string; accountId?: string }) {
    mailImportOpen = false
    mailImportsDialogOpen = false
    await archivesStore.load()
    // It may have been removed since the import.
    if (archivesStore.list.some((a) => a.id === target.archiveId)) {
      await selectArchive(target.archiveId!)
    } else if (accounts.some((a) => a.id === target.accountId)) {
      selectAccount(target.accountId!)
    }
  }

  function onMailImportsChanged() {
    void mailImportsStore.load()
    void archivesStore.load()
  }
  mailImportsStore.onEnded = (job) => {
    // New mail in an open account shows up right away.
    refreshToken++
    if (job.state === 'done' && job.report.contacts) void contactsStore.load()
    const watching = document.hasFocus() && (mailImportOpen || mailImportsDialogOpen || setupImporting)
    if (watching || job.cancelled || !notifications.wanted) return
    void notifications.toast(
      hasProblem(job) ? m.mail_import_ended_problem() : m.mail_import_ended_well(),
      job.fileName,
    )
  }

  function openArchiveSettings() {
    settingsCategory = 'archives'
    currentView = 'settings'
  }

  /** An archive can't send, so answers to its mail leave from the
   *  active account. */
  function sendingAccountId(mailAccount: string): string {
    return isArchive(mailAccount) ? (activeAccountId ?? '') : mailAccount
  }

  /** The user's own address in a mail, in lower case.  In the unified
   *  views the mail's account is not the active one. */
  function ownAddress(mail: { account_id: string }): string {
    const id = sendingAccountId(mail.account_id)
    return (accounts.find((a) => a.id === id)?.email ?? '').toLowerCase()
  }

  /** The wizard for another account.  Like the import wizard on top of
   *  the shell, so open and minimised drafts survive. */
  let addAccountOpen = $state(false)
  function goToSetup() {
    addAccountOpen = true
  }

  // ── Switch-in-place (#535) ──────────────────────────────────
  // "Switch here" in the profile menu: the backend remaps this
  // window's registry entry to the target profile, then every
  // piece of per-profile view state is reset and the stores
  // reload against the new profile's cache.  Open composes are
  // discarded — they belonged to the old profile (pop a compose
  // out first to keep it).  The whole sequence hides behind the
  // FullscreenState transition overlay (#536).
  let profileSwitching = $state(false)
  /** The transition screen's cast (#536): set at the start of a
   *  switch-in-place, cleared by the dismissal effect below once
   *  the new profile's shell has painted. */
  let profileTransition = $state<{ from: Profile | null; to: Profile } | null>(null)
  // Dismiss the transition overlay the moment loading finishes —
  // never on an animation timer (#536): the switch itself is done
  // (`profileSwitching` false), the new profile's boot gate has
  // answered (`dbStatus`), and the shell left the loading branch —
  // or the profile is locked / needs setup, where the LockScreen /
  // wizard must become interactive immediately.  The double-rAF
  // lets that first real frame hit the screen before the fade.
  $effect(() => {
    if (!profileTransition || profileSwitching) return
    if (dbStatus === null) return
    if (!dbStatus.locked && currentView === 'loading') return
    let raf2 = 0
    const raf1 = requestAnimationFrame(() => {
      raf2 = requestAnimationFrame(() => {
        profileTransition = null
      })
    })
    return () => {
      cancelAnimationFrame(raf1)
      cancelAnimationFrame(raf2)
    }
  })
  /** Bumped on every completed remap — keys the top bar remount
   *  so its per-profile subscriptions re-seed.  A counter instead
   *  of `profileStore.currentId` so the boot-time null→id
   *  resolution doesn't remount it (double unread IPC +
   *  Talk polls) when no switch happened. */
  let profileSwitchEpoch = $state(0)
  async function switchProfile(id: string) {
    if (profileSwitching || id === profileStore.currentId) return
    const to = profileStore.byId.get(id)
    if (!to) return
    if (composes.length > 0 && !confirm(m.profiles_switch_discards_drafts())) return
    profileSwitching = true
    if (!(await mayLeaveAll())) {
      profileSwitching = false
      return
    }
    failure = ''
    // Raise the transition screen (#536) before the remap so the
    // old profile's UI never paints mid-teardown.  The dismissal
    // effect above drops it once the new shell has its first frame.
    profileTransition = {
      from: profileStore.currentId
        ? (profileStore.byId.get(profileStore.currentId) ?? null)
        : null,
      to,
    }
    try {
      await api.profiles.switchWindowProfile({ id })
    } catch (e) {
      console.warn('switch_window_profile failed', e)
      profileSwitching = false
      profileTransition = null
      return
    }
    try {
      // From here on every IPC from this window resolves to the
      // new profile.  Clear selection/view state BEFORE anything
      // re-fetches so nothing paints old-profile data.
      currentView = 'loading'
      composes = []
      activeComposeId = null
      addAccountOpen = false
      unifiedMode = false
      activeAccountId = null
      activeArchiveId = null
      accountsStore.list = []
      archivesStore.list = []
      mailImportsStore.reset()
      mailImportsDialogOpen = false
      selectedFolder = 'INBOX'
      selectedMessage = null
      searchQuery = ''
      searchScope = {}
      searchFilters = {}
      calendarFocusEventId = null
      outboxCountByAccount = {}
      mailListEnvelopes = []
      mailListThreadMembers = new Map()
      appContextMenu = null
      decryptPrompt.cancel()
      pendingForwardPrompt = null
      meetingDraft = null
      settingsCategory = 'general'
      mailListResetToken++
      refreshToken++
      outboxRefreshToken++
      profileSwitchEpoch++
      // Profile-scoped localStorage keys re-key to the new
      // profile synchronously (the id is already in hand); the
      // stores re-read through the new registry mapping.
      setWindowProfile(id)
      await profileStore.load()
      void loadAppPrefs()
      // Re-run the boot gate: `dbStatus` goes back to null (the
      // loading screen), the re-query answers for the NEW
      // profile's database — a locked profile shows LockScreen —
      // and the `dbStatus` effect re-runs `checkAccounts` once
      // unlocked, landing in the inbox or the setup wizard.
      dbStatus = null
      await refreshDatabaseStatus()
    } finally {
      profileSwitching = false
    }
  }

  /** Rail switcher "Manage profiles…" — deep-link into the
   *  Profiles settings category (#535). */
  function openProfileSettings() {
    settingsCategory = 'profiles'
    currentView = 'settings'
  }

  /** Rail version label / update badge — deep-link into the
   *  Updates settings category (#229). */
  function openUpdatesSettings() {
    settingsCategory = 'updates'
    currentView = 'settings'
  }

  /** `mail://acc/folder/uid` deep-link handler invoked from the
   *  Notes preview pane (#260).  Two behaviours gated by the
   *  user's `notes_mail_open_in_view` toggle:
   *
   *    - **Off (default)**: spawn a standalone reader window via
   *      the same helper the MailList double-click and the
   *      MailView pop-out button use.  The user stays in Notes;
   *      the referenced mail opens in its own window.
   *
   *    - **On**: flip the main view over to the inbox, scoped to
   *      the referenced account / folder / UID.  Same shape as
   *      the account switch in `selectAccount`, minus the auto-
   *      poll — we're opening a known message, not asking the
   *      server for fresh state.  `refreshToken` is bumped so
   *      MailList re-fetches even when the user was already
   *      viewing the same account / folder (the UID we want may
   *      not be in the currently-rendered window). */
  function openMailRef(mail: MessageRef): void {
    // The link can come from a shared note or task, or be older than
    // the account.
    if (!accounts.some((a) => a.id === mail.accountId) && !isArchive(mail.accountId)) {
      alert(m.mail_link_unknown_account())
      return
    }
    if (!appPrefs?.notes_mail_open_in_view) {
      void openMailInStandaloneWindow(mail.accountId, mail.folder, mail.uid)
      return
    }
    openMailInMainView(mail)
  }

  /** Flip the main window over to the inbox at a specific message.
   *  Shared by the Notes `mail://` in-view path above and the
   *  notification-click deep-link (#415) — the latter always opens
   *  in-view (Rust already focused this window; spawning a second
   *  window from a toast click would be disorienting). */
  function openMailInMainView(mail: MessageRef): void {
    currentView = 'inbox'
    unifiedMode = false
    if (isArchive(mail.accountId)) {
      activeArchiveId = mail.accountId
    } else {
      activeArchiveId = null
      activeAccountId = mail.accountId
    }
    selectedFolder = mail.folder
    resetMessageSelection()
    selectedMessage = mail
    refreshToken++
  }

  /** A tab in the top bar. */
  function onSelectView(view: ShellView) {
    calendarDay = null
    currentView = view
  }

  /** The day the calendar opens with; null is today. */
  let calendarDay = $state.raw<Date | null>(null)
  function openCalendar(day: Date | null = null) {
    onSelectView('calendar')
    calendarDay = day
  }

  /** Between files, share links and forms. */
  let newFolderAsked = $state(false)
  function goToFiles(area: FilesArea, newFolder = false) {
    newFolderAsked = newFolder
    onSelectView(area)
  }

  /** The sidebar of a view lies over it in a narrow window. */
  let sideOpen = $state(false)
  /** So does the day at the right, and it needs more room. */
  let dayOpen = $state(false)
  // It has done its job once the user picked something in it.
  $effect(() => {
    void [currentView, unifiedMode, activeArchiveId, activeAccountId, selectedFolder, activeComposeId]
    sideOpen = false
    dayOpen = false
  })

  // ── Light and dark ──────────────────────────────────────────
  let systemDark = $state(window.matchMedia?.('(prefers-color-scheme: dark)').matches ?? false)
  $effect(() => {
    const media = window.matchMedia?.('(prefers-color-scheme: dark)')
    if (!media) return
    const onChange = () => (systemDark = media.matches)
    media.addEventListener('change', onChange)
    return () => media.removeEventListener('change', onChange)
  })
  const dark = $derived(
    appPrefs?.theme_mode === 'dark' || (appPrefs?.theme_mode !== 'light' && systemDark),
  )
  /** The button in the top bar.  It pins a mode; the settings can go back
   *  to following the system. */
  function toggleMode() {
    if (!appPrefs) return
    const theme_mode: ThemeMode = dark ? 'light' : 'dark'
    appPrefs = { ...appPrefs, theme_mode }
    void changeAppSettings((settings) => (settings.theme_mode = theme_mode)).catch((e) =>
      console.warn('saving the mode failed', e),
    )
  }

  /** The key of the local store is only read at launch, so locking means
   *  starting again.  Unsaved work is saved or asked about first. */
  function lock() {
    void api.system.restartApp().catch((e) => console.warn('restart_app failed', e))
  }

  // ── When mail was last checked ──────────────────────────────
  let syncedAt = $state<Date | null>(null)
  let unreachable = $state<string[]>([])
  $effect(() => {
    let unlisten: UnlistenFn | null = null
    void api
      .onAppEvent('mail-checked', (e) => {
        unreachable = accounts
          .filter((a) => e.payload.includes(a.id))
          .map((a) => a.display_name || a.email)
        if (unreachable.length === 0) syncedAt = new Date()
      })
      .then((fn) => (unlisten = fn))
    return () => unlisten?.()
  })
  function syncNow() {
    if (accountClickRefreshing) return
    accountClickRefreshing = true
    refreshToken++
    void api.mail
      .checkMailNow()
      .catch((e) => console.warn('check_mail_now failed', e))
      .finally(() => (accountClickRefreshing = false))
  }

  // ── Search panel ────────────────────────────────────────────
  let searchOpen = $state(false)
  $effect(() => {
    // Not the webview's own page search
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === 'f') {
        e.preventDefault()
        if (currentView !== 'loading' && currentView !== 'setup') searchOpen = true
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  })

  /** Fire a `check_mail_now` whenever the user transitions into the
   *  mail view. The background sync loop already runs on its own
   *  cadence (`background_sync_interval_secs`, default 60s), but a
   *  fresh poll on view-switch matches what users expect — the
   *  mailbox you just opened should reflect the server, not whatever
   *  state the background loop last landed. The first run fires on
   *  initial load into `'inbox'`, which is redundant with the bg
   *  loop's startup poll but cheap and predictable. */
  $effect(() => {
    if (currentView === 'inbox') {
      void api.mail.checkMailNow().catch((e) =>
        console.warn('auto check_mail_now on view switch failed:', e),
      )
    }
  })

  async function onSetupComplete(imported?: { archiveId?: string; accountId?: string }) {
    setupImporting = false
    addAccountOpen = false
    // The first launch, and not a further account, which must not start
    // the tour again.  Don't ask the account list: the wizard has saved
    // the account already, and whatever loaded the list since knows it.
    const wasFirstRun = currentView === 'setup'
    // After adding an account, refresh the account list so we pick
    // up the new account's ID, then switch to the inbox.
    await checkAccounts()
    // The wizard can also connect a Nextcloud account now (#413) —
    // re-aggregate capabilities so the top bar shows the new
    // areas straight away instead of after a restart.
    await refreshNextcloudCapabilities()
    currentView = 'inbox'
    // Guided welcome tour (#420): fires once, right after the very
    // first setup completes.  Awaiting the capability refresh above
    // matters — the tour frames the tabs in the top bar, which
    // depend on `ncCaps`.
    if (wasFirstRun && !tourCompleted()) showTour = true
    if (imported) await onMailImported(imported)
  }

  // ── Guided welcome tour (#420) ──────────────────────────────
  // Completion is a machine-local `localStorage` flag on purpose:
  // one-shot "seen it" markers shouldn't ride the settings bundle
  // between machines (see the curation note in settingsBundle.ts),
  // and a fresh install showing the tour once per machine is the
  // behaviour we want anyway.
  const TOUR_COMPLETED_KEY = 'unkai.tourCompleted'
  let showTour = $state(false)

  function tourCompleted(): boolean {
    try {
      return localStorage.getItem(TOUR_COMPLETED_KEY) !== null
    } catch {
      // Storage unavailable → we couldn't remember a completion
      // either, so suppress the tour rather than replay it on
      // every launch.
      return true
    }
  }

  /** Single exit path for finish *and* skip — both remember. */
  function closeTour() {
    showTour = false
    try {
      localStorage.setItem(TOUR_COMPLETED_KEY, '1')
    } catch {
      /* storage unavailable — the tour just won't be remembered */
    }
  }

  /** Replay from Settings → General.  The tour's anchors live in
      the mail view, so hop back to the inbox before starting. */
  function replayTour() {
    currentView = 'inbox'
    showTour = true
  }

  function selectMessage(mail: MessageRef) {
    selectedMessage = mail
  }

  // Changing the folder resets the open message — the UID that was
  // selected doesn't exist in the new folder, so showing it would be
  // stale at best.
  function selectFolder(name: string) {
    sideOpen = false
    selectedFolder = name
    selectedMessage = null
  }

  // MailView fires this after it successfully marks a message \Seen
  // on the server.  Used to bump `refreshToken` to force a full
  // MailList reload, but that races against the user's next click —
  // the `fetch_envelopes` IMAP call is in flight when the next
  // optimistic action runs, then lands and overwrites the local
  // list (#174 follow-up).  Flip the matching envelope's flag in
  // the bound list directly instead; the cache row was already
  // updated by the backend, and the per-account unread badge is
  // driven by its own `unread-count-by-account-updated` event.
  function onMessageRead(mail: MessageRef, read: boolean) {
    const row = listRow(mail)
    if (row) row.is_read = read
  }

  function listRow(mail: MessageRef | null) {
    return mailListEnvelopes.find((e) => isSameMessage(refOf(e), mail)) ?? null
  }

  // Live mirror of the open message's list row (#414 follow-up).
  // MailView renders its toggle buttons from this instead of only
  // its own fetched copy, so a flag / pin / priority / read change
  // made in the mail LIST while the message is open updates the
  // reading-pane buttons immediately — without it they'd stay stale
  // until the user re-opened the message.  The objects are the same
  // ones MailList mutates optimistically, so `$derived` re-fires on
  // every toggle.
  const selectedListState = $derived(listRow(selectedMessage))
  /** The conversation of the open mail. */
  const selectedThread = $derived(
    selectedMessage ? (mailListThreadMembers.get(messageKey(selectedMessage)) ?? []) : [],
  )

  // MailView's flag / pin / priority toggles (#414).  Same shape as
  // `onMessageRead`: mutate the bound envelope in place — no
  // refreshToken bump, so nothing races the user's next click.
  // MailList re-derives its row order from the mutation, which is
  // how a pin flip from the reading pane re-sorts the list.
  function onMessageFlagChanged(mail: MessageRef, flagged: boolean) {
    const row = listRow(mail)
    if (row) row.is_starred = flagged
  }
  function onMessageReminderChanged(mail: MessageRef, when: number | null) {
    const row = listRow(mail)
    if (row) row.reminder_at = when
    horizonToken++
  }
  function onMessagePinChanged(mail: MessageRef, pinned: boolean) {
    const row = listRow(mail)
    if (row) row.is_pinned = pinned
  }
  function onMessagePriorityChanged(mail: MessageRef, priority: string | null) {
    const row = listRow(mail)
    if (row) row.priority_override = priority
  }
  /** #644: opening a signed mail verifies it; mirror the verdict onto
   *  the list row so its "Signed" badge turns green (or red) without
   *  waiting for the next list refresh. */
  function onMessageCryptoStatus(
    mail: MessageRef,
    protection: string | null,
    signatureStatus: string | null,
  ) {
    const row = listRow(mail)
    if (!row) return
    row.protection = protection
    row.signature_status = signatureStatus
  }

  /** The currently shown message has been archived or deleted on the
   *  server.  Auto-advances the reading pane to the row directly
   *  below the removed one (or the row above when the removed row
   *  was last) so triage flows don't bounce back to the empty
   *  "pick a message" placeholder after every delete / archive
   *  click.  Falls back to clearing the pane when the list is now
   *  empty, when we can't find the removed UID in the current
   *  rendered list, or when the user has explicitly opted out via
   *  `appPrefs.auto_advance_after_remove`. */
  function nextShown(from: number, step: 1 | -1) {
    let i = from + step
    while (mailListEnvelopes[i] && !mailListShows(mailListEnvelopes[i])) i += step
    return mailListEnvelopes[i]
  }

  function onMessageRemoved(removed: MessageRef) {
    const idx = mailListEnvelopes.findIndex((e) => isSameMessage(refOf(e), removed))

    // Auto-advance only fires when the removed message is the one
    // currently open in the reading pane.  For drag-and-drop moves
    // (#89) the user typically drags a non-selected row to a folder
    // — yanking the pane to that row's neighbour would be
    // disorienting, so we leave the current selection alone.
    if (isSameMessage(selectedMessage, removed)) {
      // The list is sorted newest-first, so the row "below" is the
      // next older mail; at the bottom we step up instead.
      const next =
        idx >= 0 && (appPrefs?.auto_advance_after_remove ?? true)
          ? (nextShown(idx, 1) ?? nextShown(idx, -1))
          : undefined
      selectedMessage = next ? refOf(next) : null
    }

    // Drop the row from the bound list (#174 follow-up).  Nobody else
    // does this for Sidebar's drag-and-drop, and a row that stays
    // points to a mail the cache no longer has.
    if (idx >= 0) mailListEnvelopes = mailListEnvelopes.toSpliced(idx, 1)

    // Deliberately *not* bumping `refreshToken` here.  After the
    // optimistic flow Phase 1 already dropped the row from
    // MailList's local list and Phase 2 tombstoned the cache row,
    // so any reload would just race a `fetch_envelopes` IMAP
    // call against the next click — making sequential deletes
    // feel laggy because the second click hits a list mid-
    // network-refresh.  Background sync's `new-mail` event drives
    // the genuine refresh path; this one's purely local.
  }

  // ── Undo and messages at the bottom ─────────────────────────
  /** Something that went wrong after the mail was already off screen. */
  let failure = $state('')
  $effect(() => {
    if (!failure) return
    const timer = setTimeout(() => (failure = ''), 12_000)
    return () => clearTimeout(timer)
  })

  /** Archive or delete with a moment to take it back, see
   *  `undo.svelte.ts`. */
  function removeMails(
    mails: MessageRef[],
    text: string,
    run: () => Promise<unknown>,
    failed: string,
  ) {
    const isRemoved = (e: { account_id: string; folder: string; uid: number }) =>
      mails.some((mail) => isSameMessage(refOf(e), mail))
    const rows = mailListEnvelopes.filter(isRemoved)
    const reopen = mails.find((mail) => isSameMessage(selectedMessage, mail)) ?? null
    const place = () => `${unifiedMode} ${mailAccountId} ${selectedFolder}`
    const from = place()
    for (const mail of mails) onMessageRemoved(mail)
    removals.start({
      mails,
      text,
      run,
      restore: () => {
        // Another folder reads its mails from the cache anyway.
        if (place() !== from) return
        const others = mailListEnvelopes.filter((e) => !isRemoved(e))
        mailListEnvelopes = [...others, ...rows].sort((a, b) => b.date.localeCompare(a.date))
        if (reopen) selectedMessage = reopen
      },
      done: () => {
        if (mailListEnvelopes.some(isRemoved)) {
          mailListEnvelopes = mailListEnvelopes.filter((e) => !isRemoved(e))
        }
      },
      onfailed: (e) => {
        failure = m.mail_view_remove_failed({ error: formatError(e) || failed })
        // Of several mails, some may be gone.
        refreshToken++
      },
    })
  }

  /** A Compose has told us it's about to expunge a Drafts UID —
   *  either the replaceSource path of save_draft, or the post-send
   *  draft cleanup (#292 follow-up).  Optimistically splice the
   *  row out of MailList's bound state so the user doesn't briefly
   *  see the about-to-be-deleted row alongside its successor. */
  function onDraftExpunged(src: MessageRef) {
    onMessageRemoved(src)
  }

  // Open a Compose modal.  Called with no arg for a blank new
  // message, or with a prefill for reply / reply-all / forward /
  // edit-draft / mailto / etc.  Each call pushes a new entry and
  // makes it the active (visible) modal — any previously-active
  // Compose gets auto-minimised into the shrunken-composes bar
  // (#292), preserving its draft.
  //
  // `options` covers the two paths that need to override defaults:
  //   - `accountId`: the send-failure recovery flow re-opens with
  //     the original sending account, which may differ from the
  //     current `activeAccountId` (the user could have switched
  //     accounts in the meantime);
  //   - `initialError`: same flow, surfaces the failure reason in
  //     the modal's banner the moment it re-appears.
  function openCompose(
    initial: ComposeInitial = {},
    options: { accountId?: string; initialError?: string } = {},
  ): string {
    // Dedup the "Edit draft from the Drafts folder while a Compose
    // for that exact UID is already mounted" case (#292 follow-up).
    // Without this guard the user ends up with two Compose
    // instances both pointing at the same Drafts UID; the next
    // minimise on either one APPENDs a fresh copy and the
    // server-side dedup falls apart.  We compare against each
    // entry's *live* `currentDraftSource` (post-save UID), not
    // its frozen `initial.draftSource`, so the match still works
    // after an in-flight save has assigned a new UID.
    if (initial.draftSource) {
      const existing = composes.find(
        (c) =>
          c.currentDraftSource &&
          c.currentDraftSource.accountId ===
            initial.draftSource!.accountId &&
          c.currentDraftSource.folder === initial.draftSource!.folder &&
          c.currentDraftSource.uid === initial.draftSource!.uid,
      )
      if (existing) {
        activeComposeId = existing.id
        return existing.id
      }
    }

    const id = crypto.randomUUID()
    // Deferred handle for the attachment-injection path (#329).
    // Resolved inside Compose's mount $effect — by the time any
    // caller `await`s this, it's either already settled or will
    // settle in microseconds when Svelte runs the queued effect.
    let resolveAddAttachments!: (
      fn: (atts: ComposeAttachment[]) => void,
    ) => void
    const addAttachmentsReady = new Promise<
      (atts: ComposeAttachment[]) => void
    >((resolve) => {
      resolveAddAttachments = resolve
    })
    composes.push({
      id,
      accountId: options.accountId ?? activeAccountId ?? '',
      initial,
      initialError: options.initialError ?? '',
      currentSubject: initial.subject ?? '',
      currentDraftSource: initial.draftSource ?? null,
      openedAsEditOfOutbox: initial.outboxSource != null,
      addAttachmentsReady,
      resolveAddAttachments,
    })
    activeComposeId = id
    return id
  }

  /** Shrink the given Compose into the bar — only the active one
   *  has a visible surface, so this just clears `activeComposeId`
   *  when the caller matches.  The component stays mounted so its
   *  internal state survives. */
  function minimizeCompose(id: string) {
    if (activeComposeId === id) activeComposeId = null
  }

  /** Restore a minimised Compose: make it the active one.  Any
   *  previously-active Compose flips to minimised automatically
   *  on the next render because the modal-vs-minimised state is
   *  derived from `id === activeComposeId`. */
  function restoreCompose(id: string) {
    activeComposeId = id
  }

  /** Close-from-bar (#292): hit the × on a minimised tab.  Routes
   *  through Compose's own `cancel` so Talk-room delete + share-
   *  link cleanup + draft-source expunge all run, just like the
   *  modal-header × button does.  Defensive fallback to
   *  `closeCompose` covers the rare race where the entry exists
   *  but its `cancelFn` hasn't been wired yet (component is mid-
   *  mount) — better to drop the entry than to leak the click. */
  function closeComposeFromBar(id: string) {
    const entry = composes.find((c) => c.id === id)
    if (entry?.cancelFn) {
      entry.cancelFn()
    } else {
      closeCompose(id)
    }
  }

  /** Re-open a queued Outbox message in Compose for editing
   *  (#276).  Peeks at the row without removing it: cancelling
   *  Compose leaves the original queued copy alone, sending
   *  routes through `send_email` with `outboxSource: { id }` so
   *  the backend drops the source row atomically with
   *  enqueueing the edit.
   *
   *  `skipSignatureInsert` is true so Compose doesn't stack a
   *  second signature on top of the one already embedded in
   *  the queued body. */
  function onEditOutbox(row: OutboxRowDto) {
    let outgoing: {
      from: string
      to: string[]
      cc: string[]
      bcc: string[]
      reply_to: string | null
      subject: string
      body_text: string | null
      body_html: string | null
      attachments: { filename: string; content_type: string; data: number[]; content_id?: string }[]
      encryption_mode?: string | null
      signing_enabled?: boolean
      in_reply_to?: string | null
      references?: string[]
      request_read_receipt?: boolean
      request_delivery_receipt?: boolean
    }
    try {
      outgoing = JSON.parse(row.outgoingJson)
    } catch (e) {
      alert(m.outbox_edit_unreadable({ error: formatError(e) }))
      return
    }
    let answered = null
    if (row.repliedToJson) {
      try {
        answered = JSON.parse(row.repliedToJson)
      } catch (e) {
        console.warn('outbox repliedToJson parse failed', e)
      }
    }
    openCompose({
      to: joinAddressList(outgoing.to),
      cc: joinAddressList(outgoing.cc),
      bcc: joinAddressList(outgoing.bcc),
      subject: outgoing.subject,
      bodyHtml: outgoing.body_html || undefined,
      bodyText: outgoing.body_text ?? '',
      attachments: outgoing.attachments.map((a) => ({ ...a, data: new Uint8Array(a.data) })),
      ...answerFromOutbox(outgoing, answered, row.accountId),
      outboxSource: { id: row.id },
      protection: {
        encryption_mode: outgoing.encryption_mode,
        signing_enabled: outgoing.signing_enabled,
      },
      carriedOver: {
        requestReadReceipt: outgoing.request_read_receipt,
        requestDeliveryReceipt: outgoing.request_delivery_receipt,
      },
      skipSignatureInsert: true,
    }, { accountId: row.accountId })
  }

  function closeCompose(id: string) {
    composes = composes.filter((c) => c.id !== id)
    if (activeComposeId === id) activeComposeId = null
    // Force the mail list + sidebar to re-query the server. Compose's
    // save-draft / send paths modify the Drafts and Sent folders
    // (APPEND + expunge) without touching the envelope cache, so the
    // UI would otherwise stay on the pre-compose view until the user
    // clicked another folder.
    refreshToken++
  }

  // ── Background-send failure recovery (#156) ─────────────────
  // Compose now closes the modal as soon as the user clicks Send;
  // the IMAP submission runs in the background.  When that
  // submission fails after the modal is gone we surface the
  // error here AND re-open Compose pre-filled with the user's
  // draft so they can retry without retyping.
  //
  // `failedOpenedAsEditOfOutbox` rides through from the per-instance
  // closure that wraps the original Compose's `onsendfailed` —
  // preserves the outbox-edit arming across the recovery push so a
  // successful retry still routes to the OutboxView (#276
  // follow-up).
  function onComposeSendFailed(
    failedOpenedAsEditOfOutbox: boolean,
    payload: SendFailurePayload,
  ) {
    const newId = openCompose(payload.draft, {
      accountId: payload.fromAccountId,
      initialError: payload.errorMessage,
    })
    // Re-arm the outbox-edit flag on the recovery entry when the
    // failed one was itself an outbox edit.
    if (failedOpenedAsEditOfOutbox) {
      const entry = composes.find((c) => c.id === newId)
      if (entry) entry.openedAsEditOfOutbox = true
    }
    // The user may be looking at another window by now.
    if (notifications.granted) {
      void notifications.toast(m.mail_send_failed_title(), payload.errorMessage)
    }
  }

  /** Compose has put the mail into the outbox.  One that came from there
   *  goes back there, so that the user sees whether it works this time;
   *  once the outbox is empty, `outbox-updated` leaves it. */
  function onComposeSentEnqueued(entry: ComposeEntry) {
    if (!entry.openedAsEditOfOutbox) return
    activeArchiveId = null
    selectedFolder = OUTBOX_FOLDER
    selectedMessage = null
  }

  /** Decrypts the mail the user answers, forwards or edits (#341). */
  const decryptPrompt = new DecryptPrompt()

  /** Whatever comes out of a mail leaves from the account that has it. */
  function openAnswer(mail: { account_id: string }, initial: ComposeInitial): string {
    return openCompose(initial, { accountId: sendingAccountId(mail.account_id) })
  }

  function onReply(mail: ReplyableMail) {
    void (async () => {
      const ready = await decryptPrompt.decrypt(mail, 'reply')
      if (!ready) return
      openAnswer(ready.mail, buildReplyInitial(ready.mail))
    })()
  }

  function onReplyAll(mail: ReplyableMail) {
    void (async () => {
      const ready = await decryptPrompt.decrypt(mail, 'reply-all')
      if (!ready) return
      openAnswer(ready.mail, buildReplyAllInitial(ready.mail, ownAddress(ready.mail)))
    })()
  }

  // Folder names say little about what a folder is for, so the shell
  // asks for the roles of the accounts on screen.
  $effect(() => {
    void refreshToken
    if (mailAccountId) void folderRolesStore.load(mailAccountId)
  })
  $effect(() => {
    const id = selectedMessage?.accountId
    if (id && id !== mailAccountId) void folderRolesStore.load(id)
  })
  const messageFolderRole = $derived(
    folderRolesStore.roleOf(selectedMessage?.accountId ?? mailAccountId, messageFolder),
  )
  const isDraftsFolder = $derived(messageFolderRole === 'drafts')
  /** Nobody answers their own invitations, so MailView hides the RSVP
   *  card there. */
  const isSentFolder = $derived(messageFolderRole === 'sent')

  /** Open a draft from the Drafts folder back in Compose for editing.
   *  Mirrors the reply/forward entry points but additionally:
   *    - downloads every attachment's bytes so the user can re-send
   *      or re-save without the attachments silently dropping;
   *    - records the source UID/folder in `draftSource` so Compose
   *      can expunge the server-side copy once the edit is sent or
   *      re-saved (otherwise the Drafts mailbox accumulates one
   *      copy per edit).
   *  A reply draft keeps its thread, but not `repliedTo`: the draft
   *  doesn't say in which folder the answered mail is, so the backend
   *  looks for it once the draft is sent. */
  async function onEditDraft(source: DraftMail) {
    try {
      await editDraft(source)
    } catch (e) {
      alert(m.compose_edit_draft_failed({ reason: formatError(e) }))
    }
  }

  async function editDraft(source: DraftMail) {
    const ready = await decryptPrompt.decrypt(source, 'edit-draft')
    if (!ready) return
    const { mail, passphrase } = ready
    // The attachments get new content IDs, so links to them in the old
    // body no longer work and have to be inserted again.
    const attachments = await downloadForwardAttachments(mail, passphrase)
    openAnswer(mail, reopenedDraft(mail, attachments))
  }

  /** #329 — when the user forwards a message that carries
   *  attachments, ask whether to bring them along.  Held as
   *  `{ count, resolve }` so the async forward flow below can
   *  `await` the user's choice via a promise; the modal's
   *  buttons (and the backdrop dismiss) call `resolve` and clear
   *  this state. */
  let pendingForwardPrompt = $state<{
    count: number
    resolve: (include: boolean) => void
  } | null>(null)

  function resolveForwardPrompt(include: boolean) {
    if (!pendingForwardPrompt) return
    const { resolve } = pendingForwardPrompt
    pendingForwardPrompt = null
    resolve(include)
  }

  /** #329 — show the "include original attachments?" prompt and
   *  return the user's choice.  Setting `pendingForwardPrompt`
   *  mounts the modal; the modal's buttons (and backdrop /
   *  Escape) call `resolveForwardPrompt`, which fulfils this
   *  promise and clears the state. */
  function promptIncludeForwardAttachments(count: number): Promise<boolean> {
    return new Promise((resolve) => {
      pendingForwardPrompt = { count, resolve }
    })
  }

  /** #329 — main-window forward.  Opens Compose immediately with
   *  the base initial (no attachments) so the user can already
   *  start editing the body / addressing the recipient.  If the
   *  source carries attachments, then prompts on top of the open
   *  Compose; on "include" the bytes download in the background
   *  and stream into the open Compose through the
   *  `addAttachmentsReady` handle Compose registers at mount.
   *  Dismissing the prompt is "forward without".  A download
   *  failure surfaces via `alert` and leaves the Compose
   *  attachment-less — partial-include would silently confuse
   *  the user about what's actually attached.  If the user
   *  closes the Compose before the download finishes, the
   *  injection is dropped silently (lookup misses). */
  async function onForward(mail: ForwardableMail) {
    // #341 — decrypt the source body before we build the forward
    // initial so the quoted block actually carries the original
    // content.  Without this, forwarding an unopened encrypted
    // message would put a "Forwarded message" header on top of an
    // empty body block.  The passphrase the user supplied at the
    // prompt rides through to `downloadForwardAttachments` so each
    // attachment's bytes also come from the decrypted inner tree —
    // otherwise we'd ship the outer envelope's `application/pgp-encrypted`
    // "Version: 1" header instead of the file.
    const ready = await decryptPrompt.decrypt(mail, 'forward')
    if (!ready) return
    const composeId = openAnswer(ready.mail, buildForwardInitial(ready.mail))
    if (ready.mail.attachments.length === 0) return
    const include = await promptIncludeForwardAttachments(
      ready.mail.attachments.length,
    )
    if (!include) return
    try {
      const downloaded = await downloadForwardAttachments(
        ready.mail,
        ready.passphrase,
      )
      const entry = composes.find((c) => c.id === composeId)
      if (!entry) return
      const addAttachments = await entry.addAttachmentsReady
      addAttachments(downloaded)
    } catch (e) {
      alert(
        m.compose_forward_attachments_download_failed({
          reason: formatError(e),
        }),
      )
    }
  }

  /** #329 — popped-out-window forward (#304).  Compose lives in a
   *  separate window, so the open-then-inject pattern the
   *  main-window path uses doesn't apply — we can't reach the
   *  popout's Compose state from this main-window process
   *  without a fresh IPC channel, and showing the prompt in the
   *  main window *after* the popout's Compose has appeared on
   *  potentially another screen would be easy to miss.  So this
   *  path keeps the bake-then-open ordering: prompt first
   *  (the popout-mail trigger came from the main window's
   *  listener, so focus is here already), download, then open the
   *  popout's Compose with attachments baked into the initial. */
  async function buildForwardInitialForPopout(
    mail: ForwardableMail,
    passphrase: string | null,
    includeAttachmentsDecision: boolean | null,
  ): Promise<ComposeInitial> {
    const base = buildForwardInitial(mail)
    if (mail.attachments.length === 0) return base
    // #341 — when the popout already asked the include / skip
    // question locally (so the modal stayed next to the popped-out
    // mail), trust that answer instead of mounting a second prompt
    // in the main window.  `null` means the popout couldn't decide
    // (old build that doesn't emit the field) — fall back to the
    // main-window prompt as a safety net.
    const include =
      includeAttachmentsDecision ??
      (await promptIncludeForwardAttachments(mail.attachments.length))
    if (!include) return base
    try {
      const attachments = await downloadForwardAttachments(mail, passphrase)
      return { ...base, attachments }
    } catch (e) {
      alert(
        m.compose_forward_attachments_download_failed({
          reason: formatError(e),
        }),
      )
      return base
    }
  }

  // ── "Respond with meeting" flow ────────────────────────────
  // Triggered from MailView's meeting button. Opens the full
  // EventEditor pre-filled with the email subject as the title, the
  // thread's From/To as required attendees, Cc as optional, and
  // (via `createTalkRoom: true`) auto-creates a Nextcloud Talk room
  // whose join URL lands in the event's location.  One gesture
  // turns an email into a calendar invite plus a meeting link.
  let meetingDraft = $state<MeetingDraft | null>(null)

  async function onRespondWithMeeting(mail: ReplyableMail) {
    // Defensive: if a previous flow left state behind (e.g. a
    // Compose modal whose overlay would z-index over the new
    // editor), drop the *active* one out of view so the
    // EventEditor lands on top of an empty surface.  We don't
    // tear the Compose entries down — any minimised drafts the
    // user has stashed in the shrunken-composes bar (#292)
    // remain alive and reachable once the meeting editor closes.
    meetingDraft = null
    activeComposeId = null

    const meeting = await meetingFromMail(mail, ownAddress(mail))
    if (meeting) meetingDraft = meeting
  }

  async function meetWith(person: string) {
    meetingDraft = await meetingWithPerson(person)
  }

  /** #304 — popped-out variant of `onRespondWithMeeting`.  The
   *  editor opens in its own webview window so the user stays on
   *  the popout surface they were already looking at.  The
   *  resulting Compose, once the user saves the event, also lands
   *  in its own popout (via the `event-editor-saved-from-popout`
   *  listener below) — so the main window never gets pulled into
   *  the flow. */
  async function openMeetingEditorPopout(mail: ReplyableMail) {
    const prepared = await meetingFromMail(mail, ownAddress(mail))
    if (!prepared) return
    try {
      await openEventEditorInStandaloneWindow({
        calendars: prepared.calendars,
        draft: {
          ...prepared.draft,
          // Dates aren't JSON-serialisable as Date instances —
          // the helper takes ISO strings and the popout window
          // rehydrates back to Date before mounting EventEditor.
          start: prepared.draft.start.toISOString(),
          end: prepared.draft.end.toISOString(),
        },
        replyTo: mail,
      })
    } catch (e) {
      console.warn('openEventEditorInStandaloneWindow failed', e)
    }
  }

  function onMeetingEditorClose() {
    meetingDraft = null
  }
  function onMeetingEditorSaved(saved?: SavedEvent) {
    // Keep a local snapshot before clearing — the editor is
    // dismissed first so its surface unmounts before Compose
    // mounts on top, avoiding a brief two-modal frame.
    const ctx = meetingDraft
    meetingDraft = null
    if (saved) horizonToken++
    if (!saved || !ctx) return

    // No source thread (e.g. the editor was opened from an .ics
    // file we got handed via the OS, #254) — just save the event
    // and bow out.  No reply Compose makes sense without an
    // email to reply to.
    if (!ctx.replyTo) return
    const { replyTo } = ctx
    openAnswer(replyTo, buildMeetingReplyInitial(replyTo, saved, ownAddress(replyTo)))
  }

  // ── OS file-association handoff (#254) ─────────────────────────
  // When the user launches Unkai by double-clicking an .ics /
  // .eml file (or via "Open with… → Unkai"), the OS hands the
  // path to the process as `argv[1]`.  The Rust side stashes it
  // in a one-shot slot during process startup; we drain it here
  // and dispatch by extension:
  //
  //   .eml → spawn a view-only popout window (read-only by
  //          design — no account context, no folder, so reply /
  //          archive don't make sense)
  //   .ics → load the user's calendars, parse the file into
  //          our CalendarEvent shape, prefill EventEditor in
  //          create-mode so the user can adjust the title /
  //          time / attendees and save into a calendar of their
  //          choice (per the user's directive — NOT read-only)

  const openedFiles = new ExternalOpens(api.system.takePendingFilesToOpen)
  const openedMailtoUrls = new ExternalOpens(api.system.takePendingMailtoUrls)

  /** Open the `.eml` and `.ics` files the system handed over (#254, #536).
   *  Runs at the start and for each `unkai://open-file` event.  A broken
   *  file doesn't stop the others. */
  async function processPendingFileOpens(extraPath?: string) {
    for (const path of await openedFiles.take(extraPath)) {
      const lower = path.toLowerCase()
      if (lower.endsWith('.eml')) {
        try {
          await openMailFileInStandaloneWindow(path)
        } catch (e) {
          console.warn('openMailFileInStandaloneWindow failed', e)
        }
      } else if (lower.endsWith('.ics')) {
        const meeting = await meetingFromIcsFile(path, activeAccountEmail)
        if (meeting) meetingDraft = meeting
      } else {
        console.warn('pending file has unsupported extension:', path)
      }
    }
  }

  /** The same for `mailto:` links (#294, #535), with the event
   *  `unkai://mailto`. */
  async function processPendingMailtoUrls(extraUrl?: string) {
    for (const url of await openedMailtoUrls.take(extraUrl)) {
      openComposeFromMailtoUrl(url)
    }
  }

  /** Open Compose pre-filled from an RFC 6068 `mailto:` URL,
   *  sending from the user's #1 account in
   *  the sidebar / account-settings order (#294).  We deliberately
   *  do *not* honour `activeAccountId` here: a mailto launched
   *  from another app is a fresh, top-of-funnel send and the
   *  user's "primary" identity is the right default — matching
   *  the order they curated in Settings → Accounts (drag-to-
   *  reorder writes the `sort_order` field, same one the
   *  sidebar reads). */
  function openComposeFromMailtoUrl(url: string) {
    if (accounts.length === 0) {
      // Empty-state.  We could buffer and replay after the user
      // adds their first account, but the only way to be here
      // *and* have a mailto in flight is if the user clicked a
      // mailto link in another app while Unkai was mid-setup —
      // surfacing that they need an account first is more useful
      // than silently swallowing the click.
      console.warn(
        'mailto received but no accounts configured — drop the URL',
      )
      return
    }
    const sorted = [...accounts].sort((a, b) => {
      const ao = a.sort_order ?? 0
      const bo = b.sort_order ?? 0
      if (ao !== bo) return ao - bo
      return a.id.localeCompare(b.id)
    })
    // Pull the view back to the inbox so the Compose modal opens
    // over a familiar surface rather than the Settings / Notes /
    // Calendar pane the user was sitting on when the mailto
    // arrived from another app.
    if (currentView !== 'inbox') currentView = 'inbox'
    openCompose(parseMailtoUrl(url), { accountId: sorted[0].id })
  }

  const tell = notifications.tell.bind(notifications)
  const onCreateTaskFromMail = (mail: MailRefWithSubject) => createTaskFromMail(mail, tell)
  const onSaveMailAsNote = (mail: OpenMail) => saveMailAsNote(mail, tell)
</script>

<!-- Lock screen (#164 Phase 1B) — when the cache is in FIDO-only
     mode at boot, the lock screen owns the whole viewport until
     the user authenticates.  Everything else (loading, setup,
     mail / calendar / contacts views) stays unmounted so no IPC
     fires with the cache still locked. -->
<!-- Locale changes require a full app restart (#190): paraglide
     resolves the active locale once at boot from its strategy
     chain (localStorage → preferredLanguage → baseLocale) and
     never re-reads.  In-place reactivity attempts (page
     reload, `{#key}` remount, etc.) all had visible
     side-effects — the language picker in Settings now shows
     a "restart required" prompt instead. -->
{#if dbStatus && dbStatus.locked}
  <LockScreen
    methods={dbStatus.methods}
    attemptsRemaining={dbStatus.attemptsRemaining}
    onattemptschange={(n) => {
      if (dbStatus) dbStatus = { ...dbStatus, attemptsRemaining: n }
    }}
    onunlock={onUnlocked}
  />
{:else if dbStatus === null}
  <!-- Brief flash while we wait for `database_status` to land —
       prevents the loading view from poking the cache before we
       know whether it's locked. -->
  <FullscreenState label={m.shell_starting()} />
{:else if currentView === 'loading'}
  <!-- Loading / Setup both run before the user has an account, so
       the shell isn't mounted. -->
  <FullscreenState label={m.shell_loading()} />
{:else if currentView === 'setup'}
  <!-- First launch: there is no way around the wizard. -->
  <AccountSetup oncomplete={onSetupComplete} bind:importing={setupImporting} />
{:else}
  <!-- The shell: top bar, one view, day horizon.  Both bars are mounted
       *once* around the views, so changing the area never remounts them.
       A view brings its own sidebar (`uk-side`) and its page
       (`uk-sheet`). -->
  <div
    class={['uk-app', sideOpen && 'uk-side-open', dayPanelOn && 'uk-with-day', dayOpen && 'uk-day-open', !horizonOn && draftsAside.length === 0 && 'flat']}
    inert={mailImportOpen || addAccountOpen}
  >
    <!-- Keyed on the switch epoch (#535): a switch-in-place remounts the
         bar so its per-profile subscriptions (unread mail, Talk poll)
         start again with the new profile. -->
    {#key profileSwitchEpoch}
      <TopBar
        {currentView}
        {ncCaps}
        {dark}
        canLock={(dbStatus?.methods.length ?? 0) > 0}
        onselectview={onSelectView}
        onopensearch={() => (searchOpen = true)}
        ontogglemode={toggleMode}
        ontoggleside={() => (sideOpen = !sideOpen)}
        ontoggleday={dayPanelOn ? () => (dayOpen = !dayOpen) : undefined}
        onlock={lock}
        onswitchprofile={(id) => void switchProfile(id)}
        onmanageprofiles={openProfileSettings}
        onopenupdates={openUpdatesSettings}
        onopenimports={() => (mailImportsDialogOpen = true)}
      >
        {#snippet search()}
          {#if searchOpen && mailAccountId}
            <SearchPanel
              accountId={unifiedMode ? undefined : mailAccountId}
              currentFolder={searchableFolder}
              initialQuery={searchQuery}
              initialAllFolders={!searchScope.folder && !!searchQuery}
              onsearch={onSearch}
              onclose={() => (searchOpen = false)}
            >
              {#snippet results()}
                <SearchResults
                  accountIds={unifiedMode ? accounts.map((a) => a.id) : [mailAccountId]}
                  currentFolder={searchScope.folder}
                  query={searchQuery}
                  scope={searchScope}
                  filters={searchFilters}
                  selected={selectedMessage}
                  onselect={onSelectSearchHit}
                />
              {/snippet}
            </SearchPanel>
          {/if}
        {/snippet}
      </TopBar>
    {/key}

    <div class="uk-main">
    {#if sideOpen}
      <button
        class="uk-side-veil"
        aria-label={m.shell_close_sidebar()}
        onclick={() => (sideOpen = false)}
        {@attach () => {
          const onKey = (e: KeyboardEvent) => e.key === 'Escape' && (sideOpen = false)
          document.addEventListener('keydown', onKey)
          return () => document.removeEventListener('keydown', onKey)
        }}
      ></button>
    {/if}
    {#key viewEpoch}
    {#if !activeAccountId || !mailAccountId}
      <main class="uk-sheet ml-3 items-center justify-center">
        <p class="uk-m">{m.mail_no_account()}</p>
      </main>
    {:else if currentView === 'settings'}
      <SettingsView
        onclose={goToInbox}
        onaddaccount={goToSetup}
        onaddarchive={() => (mailImportOpen = true)}
        onopenimported={(target) => void onMailImported(target)}
        onarchiveschanged={() => checkAccounts({ keepView: true })}
        onaccountschanged={() => void checkAccounts({ keepView: true })}
        onappprefschanged={(p) => (appPrefs = p)}
        outside={appPrefs}
        onnextcloudchanged={refreshNextcloudCapabilities}
        onreplaytour={replayTour}
        bind:activeCategory={settingsCategory}
      />
    {:else if currentView === 'contacts'}
      <ContactsView onmail={(to) => openCompose({ to })} onmeet={(person) => void meetWith(person)} />
    {:else if currentView === 'calendar'}
      <CalendarView
        focusEventId={calendarFocusEventId}
        oneventfocused={() => (calendarFocusEventId = null)}
        startDay={calendarDay}
      />
    {:else if currentView === 'files'}
      <FilesView oncompose={openCompose} areas={ncCaps} ongo={goToFiles} newFolder={newFolderAsked} />
    {:else if currentView === 'shares'}
      <SharesView areas={ncCaps} ongo={goToFiles} />
    {:else if currentView === 'forms'}
      <FormsView oncompose={openCompose} areas={ncCaps} ongo={goToFiles} />
    {:else if currentView === 'talk'}
      <TalkView oncompose={openCompose} />
    {:else if currentView === 'notes'}
      <NotesView
        oncompose={openCompose}
        mailAccountId={activeAccountId}
        onopenmail={openMailRef}
        autoLoadRemoteImages={appPrefs?.auto_load_remote_images ?? false}
      />
    {:else if currentView === 'tasks'}
      <TasksView onopenmail={openMailRef} />
    {:else}
      <!-- Mail: the folder tree, and on the sheet the list and the reader. -->
      <Sidebar
        {accounts}
        archives={archivesStore.list}
        accountId={mailAccountId}
        {selectedFolder}
        {refreshToken}
        unified={unifiedMode}
        outboxCounts={outboxCountByAccount}
        refreshing={mailRefreshing}
        onselectaccount={selectAccount}
        onselectarchive={(id) => void selectArchive(id)}
        onaddarchive={() => (mailImportOpen = true)}
        onmanagearchives={openArchiveSettings}
        onselectfolder={selectFolder}
        onselectaccountfolder={selectAccountFolder}
        onaccountschanged={checkAccounts}
        onmessagemoved={onMessageRemoved}
        onmovesfailed={() => refreshToken++}
        onfolderbulkchanged={(name, kind) => {
          // Only the on-screen folder needs the hard reset — for any
          // other folder the next visit re-reads the cache anyway,
          // and resetting would needlessly throw away the pagination
          // state of the list the user is looking at.
          if (selectedFolder !== name) return
          // A cleared folder destroyed its messages, so an open one
          // from it no longer exists — close the reading pane the
          // same way a folder switch does.
          if (kind === 'cleared') selectedMessage = null
          mailListResetToken++
        }}
      />
      <main class={['uk-sheet', selectedMessage && !onOutbox && 'uk-rd']}>
      {#if onOutbox}
        <OutboxList
          accountId={activeAccountId ?? ''}
          unified={unifiedMode}
          accounts={accounts}
          refreshToken={outboxRefreshToken}
          onedit={onEditOutbox}
          autoLoadRemoteImages={appPrefs?.auto_load_remote_images ?? false}
          linkCheckEnabled={appPrefs?.link_check_enabled ?? true}
        />
      {:else}
      <section
        class="uk-list"
        aria-label={m.maillist_label()}
        data-tour="mail-list"
        {@attach resizableSidebar({ key: 'shell.mailList', defaultWidth: 384, min: 280, max: 600 })}
      >
            <MailList
              accounts={accounts}
              accountId={mailAccountId}
              folder={selectedFolder}
              unified={unifiedMode}
              selected={selectedMessage}
              refreshToken={refreshToken}
              resetToken={mailListResetToken}
              conversationView={appPrefs?.conversation_view_enabled ?? true}
              onconversationview={setConversationView}
              folderRole={folderRolesStore.roleOf(mailAccountId, selectedFolder)}
              onselect={selectMessage}
              bind:envelopes={mailListEnvelopes}
              bind:refreshing={mailListRefreshing}
              bind:threadMembersByEnv={mailListThreadMembers}
              bind:shows={mailListShows}
              onmessagemoved={onMessageRemoved}
              onremove={removeMails}
              onreminderchanged={() => horizonToken++}
            />
      </section>
        <MailView
          accountId={selectedMessage?.accountId ?? mailAccountId}
          folder={messageFolder}
          uid={selectedMessage?.uid ?? null}
          forceWhiteBackground={appPrefs?.mail_html_white_background ?? true}
          autoLoadRemoteImages={appPrefs?.auto_load_remote_images ?? false}
          linkCheckEnabled={appPrefs?.link_check_enabled ?? true}
          threadMemberUids={currentThreadMemberUids}
          listState={selectedListState}
          threadMembers={selectedThread}
          onopenthreadmail={(mail) => (selectedMessage = mail)}
          onreminderchanged={onMessageReminderChanged}
          onread={onMessageRead}
          onflagchanged={onMessageFlagChanged}
          onpinchanged={onMessagePinChanged}
          onprioritychanged={onMessagePriorityChanged}
          oncryptostatus={onMessageCryptoStatus}
          onreply={onReply}
          onreplyall={onReplyAll}
          onforward={onForward}
          onrespondwithmeeting={onRespondWithMeeting}
          onsavenote={onSaveMailAsNote}
          oncreatetask={ncCaps.tasks ? onCreateTaskFromMail : undefined}
          onback={() => (selectedMessage = null)}
          isDraftsFolder={isDraftsFolder}
          isSentFolder={isSentFolder}
          oneditdraft={onEditDraft}
          onmessageremoved={onMessageRemoved}
          onremove={removeMails}
          bind:refreshing={mailViewRefreshing}
        />
      {/if}
      <!-- An open Compose lies on top of it. -->
      {#if !activeComposeId}
        <button
          class="uk-fab"
          title={m.sidebar_compose_button()}
          aria-label={m.sidebar_compose_button()}
          onclick={() => openCompose()}
        >
          <Icon name="compose" size={22} />
        </button>
      {/if}
      </main>
      <!-- Next to the page and not in it, so that what sits in a corner of
           the page stays clear of it. -->
      {#if dayPanelOn}
        {#if dayOpen}
          <button
            class="uk-day-veil"
            aria-label={m.day_panel_close()}
            onclick={() => (dayOpen = false)}
            {@attach () => {
              const onKey = (e: KeyboardEvent) => e.key === 'Escape' && (dayOpen = false)
              document.addEventListener('keydown', onKey)
              return () => document.removeEventListener('keydown', onKey)
            }}
          ></button>
        {/if}
        <DayPanel refreshToken={horizonToken} onopencalendar={openCalendar} />
      {/if}
    {/if}
    {/key}
    </div>

    {#key profileSwitchEpoch}
      <DayHorizon
        enabled={horizonOn}
        syncing={mailRefreshing}
        {syncedAt}
        {unreachable}
        drafts={draftsAside}
        refreshToken={horizonToken}
        onsync={syncNow}
        onopencalendar={() => openCalendar()}
        onopentasks={() => onSelectView('tasks')}
        onopenmail={openMailInMainView}
        onrestoredraft={restoreCompose}
        ondiscarddraft={closeComposeFromBar}
      />
    {/key}

    <!-- Compose overlays (#292).  Every open Compose stays mounted —
         the one with `id === activeComposeId` is visible, the rest
         render with `display:none` so their Tiptap editor and
         in-flight state survive the minimise round-trip.  Per-
         instance closures wrap the callbacks so each Compose's
         outbox-edit snapshot and recovery-push routing stay tied
         to *that* instance, not whoever happens to be active when
         the async send pipeline resolves. -->
    {#each composes as c (c.id)}
      <Compose
        accounts={accounts}
        accountId={c.accountId}
        initial={c.initial}
        initialError={c.initialError}
        minimized={c.id !== activeComposeId}
        onminimize={() => minimizeCompose(c.id)}
        onclose={() => closeCompose(c.id)}
        onsendfailed={(p) => onComposeSendFailed(c.openedAsEditOfOutbox, p)}
        onsentenqueued={() => onComposeSentEnqueued(c)}
        onsubjectchange={(s) => (c.currentSubject = s)}
        oncancelref={(fn) => (c.cancelFn = fn)}
        onaddattachmentsref={(fn) => c.resolveAddAttachments(fn)}
        ondraftsourcechange={(src) => (c.currentDraftSource = src)}
        ondraftexpunged={onDraftExpunged}
      />
    {/each}

    <!-- Guided welcome tour (#420).  Mounted inside the post-setup
         shell so its anchors (tabs, sidebar, mail list, ...) are
         guaranteed to exist while it's up.  It covers the viewport
         and swallows pointer events, so the app is inert until the
         user finishes or skips. -->
    {#if showTour}
      <WelcomeTour onclose={closeTour} />
    {/if}

    {#if mailImportsDialogOpen}
      <MailImportsDialog
        onopen={(target) => void onMailImported(target)}
        onclose={() => (mailImportsDialogOpen = false)}
      />
    {/if}
  </div>

  <!-- On top of the shell and not instead of it, so minimised drafts
       survive. -->
  {#if mailImportOpen}
    <div class="fixed inset-0 z-50">
      <MailImport
        ondone={(target) => void onMailImported(target)}
        oncancel={() => (mailImportOpen = false)}
      />
    </div>
  {/if}
  {#if addAccountOpen}
    <div class="fixed inset-0 z-50 bg-chrome">
      <AccountSetup
        oncomplete={onSetupComplete}
        bind:importing={setupImporting}
        canCancel
        oncancel={() => (addAccountOpen = false)}
      />
    </div>
  {/if}
{/if}

<!-- Forward-with-attachments confirm modal (#329).  Driven
     entirely by `pendingForwardPrompt`: setting it opens the
     prompt; either button (or the backdrop click) resolves the
     awaited promise of `promptIncludeForwardAttachments`
     with the user's choice and clears the state.  Backdrop /
     Escape dismiss is treated as "Forward without" — matches
     the UX choice locked in when this feature shipped.  Sized
     and styled after the language-restart prompt in
     SettingsView so the visual treatment of confirm-style
     overlays stays consistent across the app. -->
{#if pendingForwardPrompt}
  <ForwardAttachmentsDialog
    count={pendingForwardPrompt.count}
    onanswer={resolveForwardPrompt}
  />
{/if}

<DecryptPromptDialog prompt={decryptPrompt} />

{#if failure || removals.waiting}
  <div class="uk-toast" role="status">
    <span class="uk-el">{failure || removals.waiting?.text}</span>
    {#if !failure}
      <button onclick={() => removals.undo()}>{m.undo_button()}</button>
    {/if}
    <button
      title={m.undo_close()}
      aria-label={m.undo_close()}
      onclick={() => {
        if (failure) failure = ''
        else void removals.flush()
      }}
    >
      <Icon name="close" size={16} />
    </button>
  </div>
{/if}

<!-- "Respond with meeting" event editor — mounted at the app level
     so it can overlay any view. Driven entirely by `meetingDraft`:
     setting it opens the editor pre-filled (subject as title,
     From/To as required attendees, Cc as optional, auto-created
     Talk room), clearing it dismisses. -->
{#if meetingDraft}
  <EventEditor
    mode="create"
    calendars={meetingDraft.calendars}
    draft={meetingDraft.draft}
    onclose={onMeetingEditorClose}
    onsaved={onMeetingEditorSaved}
  />
{/if}

<!-- App-level right-click fallback menu (#198).  Mounted at the
     root so it floats over every view; only opens when no
     row-level oncontextmenu handler claimed the click. -->
{#if appContextMenu}
  <button
    type="button"
    class="fixed inset-0 z-40 cursor-default"
    aria-label={m.menu_close()}
    onclick={closeAppContextMenu}
    onkeydown={(e) => e.key === 'Escape' && closeAppContextMenu()}
  ></button>
  <div
    role="menu"
    tabindex="-1"
    class="uk-menu fixed!"
    style="left: {appContextMenu.x}px; top: {appContextMenu.y}px"
    onmousedown={(e) => e.stopPropagation()}
  >
    <button
      type="button"
      role="menuitem"
      class="uk-mi"
      onclick={refreshFromContextMenu}
    >
      <Icon name="sync" size={16} />
      <span>{m.files_view_refresh()}</span>
    </button>
  </div>
{/if}

<!-- Profile-switch transition screen (#536).  Rendered last so it
     paints over every sibling at the top of the z-ladder; the
     dismissal effect near `switchProfile` removes it once the new
     profile's shell has its first frame (the underlying loading /
     lock / inbox branches keep rendering beneath it meanwhile). -->
{#if profileTransition}
  <FullscreenState
    label={m.profiles_transition_switching({ name: profileTransition.to.name })}
    fromIcon={profileTransition.from?.icon ?? null}
    toIcon={profileTransition.to.icon}
  />
{/if}
