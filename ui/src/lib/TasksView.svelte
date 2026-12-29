<script lang="ts">
  /**
   * TasksView — rail-routed Nextcloud Tasks browser + editor (#92).
   *
   * Stacked view header (#522/#525): title above the icon-only
   * New task + Sync actions, docked left per the integration-view
   * shell.  Below it, a three-column layout mirroring NotesView:
   *
   *   Sidebar → virtual buckets (All / Today / Overdue / Completed)
   *             plus one row per task list (CalDAV collection that
   *             supports VTODO).  Counts live on the rows.
   *   List    → tasks filtered by the sidebar selection AND the
   *             search query, sorted by due (asc) then modified
   *             (desc).  Each row: checkbox + summary + due chip
   *             + optional priority + optional source-mail chip.
   *   Editor  → summary + description + due + priority +
   *             completion + source-mail link.  Inline auto-save
   *             with a "Saving / Saved / Save failed" status.
   *
   * # Backend model
   *
   * Tasks are VTODO components stored in CalDAV collections.  Reads
   * are served from the local cache (`list_nextcloud_tasks`,
   * `list_nextcloud_task_lists`) so the view paints instantly;
   * writes go to the server first (so a 412 etag mismatch surfaces
   * before we touch local state) and then upsert the cache.
   *
   * # mail:// source links
   *
   * When the user creates a task from a mail (Compose header
   * button), the task's `URL` property is set to
   * `mail://<account>/<folder>/<uid>`.  Clicking the "Source mail"
   * chip on a task row routes through the same `onopenmail`
   * handler NotesView uses, so the two integration views share one
   * mail-ref handler.
   */

  import * as api from './api'
  import { useNextcloudSource } from './nextcloudSource.svelte'
  import { autosave, mayLeave, OpenDraft } from './openDraft.svelte'
  import { formatError } from './errors'
  import { parseMailLink, type MessageRef } from './messageRef'
  import { m } from '../paraglide/messages'
  import DateField from './DateField.svelte'
  import Icon from './Icon.svelte'
  import Select from './Select.svelte'
  import SearchInput from './SearchInput.svelte'
  import TimeField from './TimeField.svelte'
  import { resizableSidebar } from './resizableSidebar'

  /** Mirrors `unkai_core::models::TaskList`. */
  interface TaskList {
    id: string
    nextcloud_account_id: string
    path: string
    name: string
    display_name: string
    color?: string | null
    read_only: boolean
    /** Layer-1 local toggle set via NextcloudSettings → Task
     *  lists visibility.  `true` drops the row from the sidebar
     *  and filters its tasks out of the All / Today / Overdue /
     *  Completed virtuals — same shape as the per-calendar
     *  `hidden` toggle. */
    hidden?: boolean
    /** Layer-2 local toggle controlled by the per-row colour
     *  swatch in the sidebar.  `true` keeps the list visible
     *  (greyed out) but suppresses its tasks from the virtual
     *  buckets — mirrors the calendar's mute swatch. */
    muted?: boolean
  }

  /** Mirrors `unkai_core::models::Task`. */
  interface Task {
    uid: string
    task_list_id: string
    href: string
    etag: string
    summary: string
    description?: string | null
    status: string
    priority: number
    /** RFC 3339 / ISO 8601 (serde DateTime<Utc>). */
    due?: string | null
    completed?: string | null
    created?: string | null
    last_modified?: string | null
    url?: string | null
    categories: string[]
    ics_raw: string
  }

  type Selection =
    | { kind: 'all' }
    | { kind: 'today' }
    | { kind: 'overdue' }
    | { kind: 'completed' }
    | { kind: 'list'; listId: string }

  interface Props {
    /** `mail://acc/folder/uid` link handler — the same handler
     *  NotesView uses for inline mail references.  Clicking a
     *  task's source-mail chip routes through this. */
    onopenmail?: (mail: MessageRef) => void
  }
  const { onopenmail }: Props = $props()

  const source = useNextcloudSource({
    everyMs: 120_000,
    clear: () => {
      lists = []
      tasks = []
      closeTask()
      selection = { kind: 'all' }
      searchQuery = ''
    },
    refresh: async (background) => {
      if (!background) await loadFromCache()
      await syncNow()
    },
    onerror: (e) => (error = formatError(e) || m.tasks_view_err_load_accounts()),
  })
  const accounts = $derived(source.accounts)
  const accountId = $derived(source.accountId)
  let lists = $state<TaskList[]>([])
  let tasks = $state<Task[]>([])
  let loading = $state(false)
  let error = $state('')
  /** True while a header-triggered sync round-trip is in flight —
   *  drives the sync button's `loading` icon swap (CLAUDE.md
   *  header-action idiom).  The background polling timer stays
   *  silent and never touches this flag. */
  let syncing = $state(false)
  let selection = $state<Selection>({ kind: 'all' })

  /** What the editor changes.  Date and time are local; no date means
   *  no reminder. */
  interface TaskDraft {
    summary: string
    description: string
    priority: number
    date: string
    time: string
  }

  /** The open task.  Two lists can hold a task with the same UID. */
  let selectedKey = $state<string | null>(null)
  let draft = $state.raw<OpenDraft<TaskDraft> | null>(null)
  autosave(() => draft)

  function taskKey(t: Task): string {
    return `${t.task_list_id}\n${t.uid}`
  }

  /** Search query for the list pane — independent of sidebar
   *  selection so the user can search "within Personal" or
   *  "across all tasks" without switching. */
  let searchQuery = $state('')

  async function manualSync() {
    if (syncing) return
    syncing = true
    try {
      await syncNow(true)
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
      const [tl, ts] = await Promise.all([
        api.tasks.listNextcloudTaskLists({ ncId: accountId }),
        api.tasks.listNextcloudTasks({ ncId: accountId }),
      ])
      if (!isCurrent()) return
      lists = tl
      tasks = ts
    } catch (e) {
      if (isCurrent()) error = formatError(e) || m.tasks_view_err_load()
    } finally {
      if (isCurrent()) loading = false
    }
  }

  /** Sync the lists, then the tasks of each.  One broken list doesn't
   *  stop the others. */
  async function syncNow(askAgain = false) {
    if (!accountId) return
    const ncId = accountId
    const sameAccount = source.watch()
    const isCurrent = source.watchList()
    try {
      const tl = await api.tasks.syncNextcloudTaskLists({ ncId, askAgain })
      if (!sameAccount()) return
      lists = tl
      // Every answer holds the tasks of all lists.
      let latest: Task[] | null = null
      for (const list of tl) {
        try {
          latest = await api.tasks.syncNextcloudTasks({ ncId, listId: list.id })
        } catch (e) {
          console.warn(`sync_nextcloud_tasks failed for ${list.id}`, e)
        }
        if (!sameAccount()) return
      }
      if (latest && isCurrent()) showSynced(latest)
    } catch (e) {
      if (sameAccount() && tasks.length === 0) {
        error = formatError(e) || m.tasks_view_err_sync()
      } else {
        console.warn('background tasks sync failed', e)
      }
    }
  }

  /** The tasks as a sync found them, and the open one with them. */
  function showSynced(found: Task[]) {
    const open = found.find((t) => taskKey(t) === selectedKey)
    if (open) draft?.refresh(draftOf(open), open.etag)
    // Deleted elsewhere, but there is text that isn't saved.
    const kept = !open && draft?.dirty ? tasks.filter((t) => taskKey(t) === selectedKey) : []
    if (!open && kept.length === 0) closeTask()
    tasks = [...found, ...kept]
  }

  // ── Selection-driven filtering ───────────────────────────────
  const startOfTodayUtcMs = $derived.by(() => {
    const d = new Date()
    d.setHours(0, 0, 0, 0)
    return d.getTime()
  })
  const endOfTodayUtcMs = $derived(startOfTodayUtcMs + 24 * 60 * 60 * 1000)

  function dueMs(t: Task): number | null {
    return t.due ? new Date(t.due).getTime() : null
  }

  /** Lists rendered in the sidebar — anything not `hidden`.  The
   *  Settings → Task lists visibility toggle controls this set;
   *  muted lists still appear (just greyed out). */
  const sidebarLists = $derived(lists.filter((l) => !l.hidden))

  /** Ids of lists whose tasks should land in the virtual
   *  buckets.  Drops both Layer-1 hidden lists and Layer-2 muted
   *  lists — clicking the sidebar swatch on a list mutes it,
   *  which is exactly the "stop counting these in the virtuals"
   *  knob the user reaches for when one project is noisy. */
  const activeListIds = $derived(
    new Set(lists.filter((l) => !l.hidden && !l.muted).map((l) => l.id)),
  )

  /** Tasks scoped to active (non-hidden, non-muted) lists.  Feeds
   *  every virtual-bucket count and filter below; pulled into its
   *  own derived so the per-bucket expressions stay readable. */
  const visibleTasks = $derived(
    tasks.filter((t) => activeListIds.has(t.task_list_id)),
  )

  const filteredTasks = $derived.by((): Task[] => {
    let list: Task[]
    switch (selection.kind) {
      case 'today':
        list = visibleTasks.filter((t) => {
          if (isCompleted(t)) return false
          const d = dueMs(t)
          return d != null && d >= startOfTodayUtcMs && d < endOfTodayUtcMs
        })
        break
      case 'overdue':
        list = visibleTasks.filter((t) => {
          if (isCompleted(t)) return false
          const d = dueMs(t)
          return d != null && d < startOfTodayUtcMs
        })
        break
      case 'completed':
        list = visibleTasks.filter((t) => isCompleted(t))
        break
      case 'list': {
        // Capture the listId locally so TypeScript narrows
        // `selection` inside the filter closure (the discriminated-
        // union narrowing on `selection.kind` doesn't survive a
        // function boundary).  Honours an explicit click into a
        // hidden list — visibility filters the virtuals + sidebar,
        // not a direct drill-in.
        const listId = selection.listId
        list = tasks.filter((t) => t.task_list_id === listId)
        break
      }
      case 'all':
      default:
        list = visibleTasks.filter((t) => !isCompleted(t))
    }
    const q = searchQuery.trim().toLowerCase()
    if (q) {
      list = list.filter(
        (t) =>
          t.summary.toLowerCase().includes(q)
          || (t.description ?? '').toLowerCase().includes(q),
      )
    }
    return list.sort(compareTasks)
  })

  function compareTasks(a: Task, b: Task): number {
    // Open before completed, then by due (asc — nulls last),
    // then by last-modified (desc) as a tiebreaker.
    const aDone = isCompleted(a) ? 1 : 0
    const bDone = isCompleted(b) ? 1 : 0
    if (aDone !== bDone) return aDone - bDone
    const ad = dueMs(a)
    const bd = dueMs(b)
    if (ad == null && bd == null) {
      const am = a.last_modified ? new Date(a.last_modified).getTime() : 0
      const bm = b.last_modified ? new Date(b.last_modified).getTime() : 0
      return bm - am
    }
    if (ad == null) return 1
    if (bd == null) return -1
    return ad - bd
  }

  function isCompleted(t: Task): boolean {
    return t.status.toUpperCase() === 'COMPLETED'
  }

  // ── Sidebar counts ──────────────────────────────────────────
  // Counts are scoped to visible lists so the virtual badges match
  // what the user actually sees when they click in (a hidden list's
  // tasks aren't surfaced via the All / Today / Overdue / Completed
  // buckets — they only appear when the user explicitly drills into
  // that list from elsewhere, e.g. the visibility checkbox UI in
  // Settings).
  const allCount = $derived(visibleTasks.filter((t) => !isCompleted(t)).length)
  const todayCount = $derived(
    visibleTasks.filter((t) => {
      if (isCompleted(t)) return false
      const d = dueMs(t)
      return d != null && d >= startOfTodayUtcMs && d < endOfTodayUtcMs
    }).length,
  )
  const overdueCount = $derived(
    visibleTasks.filter((t) => {
      if (isCompleted(t)) return false
      const d = dueMs(t)
      return d != null && d < startOfTodayUtcMs
    }).length,
  )
  const completedCount = $derived(visibleTasks.filter((t) => isCompleted(t)).length)
  function listOpenCount(id: string): number {
    return tasks.filter((t) => t.task_list_id === id && !isCompleted(t)).length
  }

  function selectionMatches(s: Selection, candidate: Selection): boolean {
    if (s.kind !== candidate.kind) return false
    if (s.kind === 'list' && candidate.kind === 'list') return s.listId === candidate.listId
    return true
  }

  let opening = 0
  async function openTask(t: Task) {
    if (taskKey(t) === selectedKey) return
    const mine = ++opening
    if ((await mayLeave(draft)) && mine === opening) showTask(t)
  }

  function showTask(t: Task) {
    const ncId = accountId
    const { uid, task_list_id: listId } = t
    const mine = new OpenDraft(draftOf(t), t.etag, {
      save: async (changes, etag) => {
        const { date, time, ...rest } = changes
        const due = date === undefined && time === undefined ? {} : dueOf(mine.values)
        const updated = await api.tasks.updateNextcloudTask({
          ncId,
          listId,
          uid,
          etag,
          ...rest,
          ...due,
        })
        putTask(updated)
        return updated.etag
      },
      onconflict: async () => {
        const all: Task[] = await api.tasks.syncNextcloudTasks({ ncId, listId })
        const newer = all.find((x) => taskKey(x) === taskKey(t))
        if (!newer) throw new Error(m.tasks_view_err_gone())
        if (confirm(m.draft_conflict_confirm())) return newer.etag
        putTask(newer)
        if (draft === mine) showTask(newer)
        return null
      },
    })
    selectedKey = taskKey(t)
    draft = mine
  }

  function draftOf(t: Task): TaskDraft {
    return {
      summary: t.summary,
      description: t.description ?? '',
      priority: t.priority,
      ...utcIsoToLocalSplit(t.due),
    }
  }

  /** The reminder for the server.  The zone goes with it, so the task
   *  keeps its local time in other clients. */
  function dueOf({ date, time }: { date: string; time: string }) {
    const dueUnix = localSplitToUnixSecs(date || (time ? todayLocalDate() : ''), time)
    return { dueUnix, dueTz: localIanaZone(), clearDue: dueUnix === null }
  }

  /** The open task is gone, or makes room for another account. */
  function closeTask() {
    draft?.discard()
    draft = null
    selectedKey = null
  }

  /** Show a task as the server has it now. */
  function putTask(updated: Task) {
    source.wrote()
    tasks = tasks.map((t) => (taskKey(t) === taskKey(updated) ? updated : t))
  }

  async function clearSelection() {
    if (await mayLeave(draft)) closeTask()
  }

  /** Convert a UTC RFC-3339 instant to the split DateField /
   *  TimeField values the editor binds (`YYYY-MM-DD` + `HH:MM`),
   *  both in the user's local zone.  Returns empty strings when
   *  `iso` is null so the picker reads "Pick a date" rather than
   *  whatever today is.  Same idiom EventEditor uses to feed the
   *  same component pair. */
  function utcIsoToLocalSplit(
    iso: string | null | undefined,
  ): { date: string; time: string } {
    if (!iso) return { date: '', time: '' }
    const d = new Date(iso)
    if (Number.isNaN(d.getTime())) return { date: '', time: '' }
    const pad = (n: number) => String(n).padStart(2, '0')
    return {
      date: `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`,
      time: `${pad(d.getHours())}:${pad(d.getMinutes())}`,
    }
  }

  /** Combine the DateField + TimeField split values into a UTC
   *  epoch in seconds.  `null` when no date is set; an empty time
   *  defaults to midnight local (we don't model "all-day due"
   *  separately — VTODO's DUE is always a single instant).  Browsers
   *  parse `YYYY-MM-DDTHH:MM` (no offset) as local time, so the
   *  Date constructor stores it as the correct UTC instant. */
  function localSplitToUnixSecs(date: string, time: string): number | null {
    if (!date) return null
    const ms = new Date(`${date}T${time || '00:00'}`).getTime()
    if (Number.isNaN(ms)) return null
    return Math.round(ms / 1000)
  }

  let firstNewListId = $derived(sidebarLists[0]?.id ?? '')

  /** Resolved IANA timezone for the running browser session,
   *  e.g. `"Europe/Berlin"`.  Sent alongside reminder timestamps
   *  on create / update so the backend writes
   *  `DUE;TZID=<zone>:<localtime>` rather than `DUE:<utc>Z`.
   *  Falls back to the empty string if the platform's
   *  `Intl.DateTimeFormat` doesn't resolve a zone — the backend
   *  treats empty / unknown zones as "fall back to UTC-Z" so
   *  the round-trip still produces a valid VTODO body. */
  function localIanaZone(): string {
    try {
      return Intl.DateTimeFormat().resolvedOptions().timeZone ?? ''
    } catch {
      return ''
    }
  }

  /** `YYYY-MM-DD` for today in the user's local zone — same
   *  shape DateField's `value` accepts. */
  function todayLocalDate(): string {
    const d = new Date()
    const pad = (n: number) => String(n).padStart(2, '0')
    return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`
  }

  // A time without a date means today.
  $effect(() => {
    if (draft && draft.values.time && !draft.values.date) draft.values.date = todayLocalDate()
  })

  async function toggleCompletion(t: Task) {
    const completing = !isCompleted(t)
    const ncId = accountId
    const write = async (etag: string) => {
      const updated = await api.tasks.updateNextcloudTask({
        ncId,
        listId: t.task_list_id,
        uid: t.uid,
        etag,
        status: completing ? 'COMPLETED' : 'NEEDS-ACTION',
      })
      putTask(updated)
      return updated.etag
    }
    try {
      const open = selectedKey === taskKey(t) ? draft : null
      if (!open) {
        await write(t.etag)
      } else if (!(await open.change(write))) {
        error = m.draft_not_saved()
      } else if (completing && draft === open) {
        // Done: the task leaves most lists, so its editor closes too.
        await clearSelection()
      }
    } catch (e) {
      error = formatError(e) || m.tasks_view_err_update()
    }
  }

  /** Flip a task list's Layer-2 mute flag (#92).  Same optimistic-
   *  update + rollback shape `CalendarView.toggleCalendarMuted` uses
   *  for VEVENT calendars.  Muting a list greys its sidebar row
   *  and drops its tasks from the All / Today / Overdue / Completed
   *  virtual buckets, but the user can still click the row to
   *  drill in. */
  async function toggleListMuted(l: TaskList) {
    const newMuted = !l.muted
    const idx = lists.findIndex((x) => x.id === l.id)
    if (idx !== -1) lists[idx] = { ...lists[idx], muted: newMuted }
    try {
      await api.tasks.setNextcloudTaskListMuted({
        taskListId: l.id,
        muted: newMuted,
      })
    } catch (e) {
      // Rollback on failure so the swatch state matches the cache.
      const i = lists.findIndex((x) => x.id === l.id)
      if (i !== -1) lists[i] = { ...lists[i], muted: !newMuted }
      error = formatError(e) || m.tasks_view_err_visibility()
    }
  }

  async function deleteSelected() {
    const t = tasks.find((x) => taskKey(x) === selectedKey)
    if (!t) return
    const title = t.summary || m.tasks_view_untitled()
    if (confirm(m.tasks_view_delete_confirm({ title }))) await deleteTask(t)
  }

  async function deleteTask(t: Task) {
    try {
      await api.tasks.deleteNextcloudTask({
        ncId: accountId,
        listId: t.task_list_id,
        uid: t.uid,
      })
      source.wrote()
      tasks = tasks.filter((x) => taskKey(x) !== taskKey(t))
      if (selectedKey === taskKey(t)) closeTask()
    } catch (e) {
      error = formatError(e) || m.tasks_view_err_delete()
    }
  }

  // ── New task ────────────────────────────────────────────────
  //
  // `New task` opens a centered modal (CLAUDE.md modal idiom)
  // rather than an inline row at the top of the list pane.  The
  // modal collects every field the editor exposes — title,
  // description, reminder date + time, priority, target list —
  // so a freshly-created task can be filled in without a follow-
  // up edit pass.
  let creating = $state(false)
  let creatingInFlight = $state(false)
  let newTaskListId = $state('')
  let newSummary = $state('')
  let newDescription = $state('')
  /** YYYY-MM-DD — DateField bound value. */
  let newReminderDate = $state('')
  /** HH:MM — TimeField bound value. */
  let newReminderTime = $state('')
  /** Same numeric scale `Task.priority` uses: 0 = none,
   *  1 = high, 5 = medium, 9 = low.  Round-trips through
   *  `create_nextcloud_task` unchanged. */
  const priorityOptions = $derived([
    { value: 0, label: m.tasks_view_priority_none() },
    { value: 1, label: m.tasks_view_priority_high() },
    { value: 5, label: m.tasks_view_priority_medium() },
    { value: 9, label: m.tasks_view_priority_low() },
  ])
  let newPriority = $state(0)
  let newSummaryInput: HTMLInputElement | undefined = $state()

  function startCreate() {
    // Default the new task into whichever list the sidebar is
    // focused on (when the user is on a real list).  Otherwise
    // land in the first visible list — same heuristic NotesView
    // uses.
    const seed =
      selection.kind === 'list'
        ? selection.listId
        : firstNewListId
    newTaskListId = seed || ''
    if (!newTaskListId) {
      error = m.tasks_view_no_list_error()
      return
    }
    // Reset every field so the modal opens clean — without this
    // the previous create's title / description / reminder leak
    // into the next "New task" click.
    newSummary = ''
    newDescription = ''
    newReminderDate = ''
    newReminderTime = ''
    newPriority = 0
    creatingInFlight = false
    creating = true
  }

  function cancelCreate() {
    if (creatingInFlight) return
    creating = false
    newSummary = ''
    newDescription = ''
    newReminderDate = ''
    newReminderTime = ''
    newPriority = 0
  }

  async function commitCreate() {
    if (!accountId || !newTaskListId) return
    const summary = newSummary.trim()
    if (!summary) return
    creatingInFlight = true
    try {
      // Auto-fill the reminder date to today when the user picked
      // a time first — mirrors the editor's reminder $effect.  A
      // time without a date has no instant to save, so we'd drop
      // it silently otherwise.
      const dateForSave =
        newReminderDate || (newReminderTime ? todayLocalDate() : '')
      const dueUnix = localSplitToUnixSecs(dateForSave, newReminderTime)
      const created = await api.tasks.createNextcloudTask({
        ncId: accountId,
        listId: newTaskListId,
        summary,
        description: newDescription.trim() || null,
        dueUnix,
        // Sending the user's IANA zone routes the backend through
        // the TZID-anchored DUE writer (see `saveNow` for the
        // longer note on why).
        dueTz: localIanaZone(),
        priority: newPriority,
      })
      source.wrote()
      tasks = [created, ...tasks]
      void openTask(created)
      selection = { kind: 'list', listId: newTaskListId }
      creating = false
      newSummary = ''
      newDescription = ''
      newReminderDate = ''
      newReminderTime = ''
      newPriority = 0
    } catch (e) {
      error = formatError(e) || m.tasks_view_err_create()
    } finally {
      creatingInFlight = false
    }
  }

  function openSourceMail(t: Task) {
    const mail = parseMailLink(t.url)
    if (mail) onopenmail?.(mail)
  }

  // ── Display helpers ─────────────────────────────────────────
  function fmtDue(iso: string | null | undefined): string {
    if (!iso) return ''
    const d = new Date(iso)
    if (Number.isNaN(d.getTime())) return ''
    const today = new Date()
    today.setHours(0, 0, 0, 0)
    const due = new Date(d)
    due.setHours(0, 0, 0, 0)
    const dayMs = 24 * 60 * 60 * 1000
    const diffDays = Math.round((due.getTime() - today.getTime()) / dayMs)
    if (diffDays === 0) return m.tasks_view_due_today()
    if (diffDays === 1) return m.tasks_view_due_tomorrow()
    if (diffDays === -1) return m.tasks_view_due_yesterday()
    return d.toLocaleDateString([], { month: 'short', day: 'numeric' })
  }

  function dueClasses(t: Task): string {
    if (isCompleted(t)) return 'text-surface-400'
    const ms = dueMs(t)
    if (ms == null) return 'text-surface-500'
    if (ms < startOfTodayUtcMs) return 'text-error-500'
    if (ms < endOfTodayUtcMs) return 'text-warning-500'
    return 'text-surface-500'
  }

  function priorityLabel(p: number): string {
    if (p >= 1 && p <= 4) return m.tasks_view_priority_high()
    if (p === 5) return m.tasks_view_priority_medium()
    if (p >= 6 && p <= 9) return m.tasks_view_priority_low()
    return ''
  }

  function priorityClasses(p: number): string {
    if (p >= 1 && p <= 4) return 'bg-error-500/15 text-error-500'
    if (p === 5) return 'bg-warning-500/15 text-warning-500'
    if (p >= 6 && p <= 9) return 'bg-surface-200 dark:bg-surface-700 text-surface-600 dark:text-surface-300'
    return ''
  }

  function listColor(id: string): string {
    const list = lists.find((l) => l.id === id)
    return list?.color || '#6b7280'
  }

  function listName(id: string): string {
    return lists.find((l) => l.id === id)?.display_name ?? ''
  }

  // Focus the title input the moment the New-task modal opens —
  // the user is here to type a title, so we save them the click.
  $effect(() => {
    if (creating && newSummaryInput) {
      newSummaryInput.focus()
      newSummaryInput.select()
    }
  })
</script>

<div class="h-full flex flex-col bg-surface-50 dark:bg-surface-900">
  <!-- Stacked header (#522) — the standard integration-view shell:
       title above its icon-only actions, docked LEFT so the
       controls stay in the viewing angle near the columns they act
       on.  No header search — the list column carries its own
       SearchInput directly above the rows it filters (the
       master-detail variant, same as ContactsView / NotesView).
       The header renders even with zero accounts (actions just
       disable) so its height never changes. -->
  <div class="flex items-center gap-3 px-6 py-3 border-b glass-panel">
    <div class="flex-1 min-w-0 flex flex-col items-start gap-2">
      <h2 class="text-xl font-semibold truncate">{m.tasks_view_title()}</h2>
      <div class="flex items-center gap-2 shrink-0">
        <button
          class="btn btn-sm preset-filled-primary-500 inline-flex items-center justify-center"
          disabled={!accountId || lists.length === 0}
          onclick={startCreate}
          title={m.tasks_view_new_task()}
          aria-label={m.tasks_view_new_task()}
        ><Icon name="plus" size={14} /></button>
        <button
          class="btn btn-sm preset-tonal-surface inline-flex items-center justify-center"
          disabled={!accountId || syncing}
          onclick={() => void manualSync()}
          title={syncing ? m.tasks_view_syncing() : m.tasks_view_sync_title()}
          aria-label={syncing ? m.tasks_view_syncing() : m.tasks_view_sync()}
        ><Icon name={syncing ? 'loading' : 'sync'} size={14} /></button>
      </div>
    </div>
  </div>

  <div class="flex-1 min-h-0 flex">
  {#if accounts.length === 0 && !loading}
    <div class="flex-1 flex items-center justify-center text-sm text-surface-500 p-8 text-center">
      {m.tasks_view_no_account()}
    </div>
  {:else}
    <!-- Sidebar: virtuals + task lists.  The New task CTA lives in
         the view header's action slot (#522), so the column starts
         with navigation like the other integration views. -->
    <aside
      class="shrink-0 border-r glass-panel flex flex-col text-sm"
      {@attach resizableSidebar({ key: 'tasks.navSidebar', defaultWidth: 224, min: 160, max: 480 })}
    >
      <div class="flex-1 min-h-0 overflow-y-auto py-2">
        <button
          class="tasks-side-row {selectionMatches(selection, { kind: 'all' }) ? 'is-active' : ''}"
          onclick={() => (selection = { kind: 'all' })}
        >
          <span class="tasks-side-icon"><Icon name="tasks" size={16} /></span>
          <span class="flex-1 truncate text-left">{m.tasks_view_all_open()}</span>
          <span class="tasks-side-count">{allCount}</span>
        </button>
        <button
          class="tasks-side-row {selectionMatches(selection, { kind: 'today' }) ? 'is-active' : ''}"
          onclick={() => (selection = { kind: 'today' })}
        >
          <span class="tasks-side-icon text-warning-500"><Icon name="today" size={16} /></span>
          <span class="flex-1 truncate text-left">{m.tasks_view_today()}</span>
          <span class="tasks-side-count">{todayCount}</span>
        </button>
        <button
          class="tasks-side-row {selectionMatches(selection, { kind: 'overdue' }) ? 'is-active' : ''}"
          onclick={() => (selection = { kind: 'overdue' })}
        >
          <span class="tasks-side-icon text-error-500"><Icon name="warning" size={16} /></span>
          <span class="flex-1 truncate text-left">{m.tasks_view_overdue()}</span>
          <span class="tasks-side-count">{overdueCount}</span>
        </button>
        <button
          class="tasks-side-row {selectionMatches(selection, { kind: 'completed' }) ? 'is-active' : ''}"
          onclick={() => (selection = { kind: 'completed' })}
        >
          <span class="tasks-side-icon text-success-500"><Icon name="success" size={16} /></span>
          <span class="flex-1 truncate text-left">{m.tasks_view_completed()}</span>
          <span class="tasks-side-count">{completedCount}</span>
        </button>

        <div class="my-2 border-t border-surface-200 dark:border-surface-700"></div>

        <!-- Skip lists the user has flagged hidden in
             NextcloudSettings → Task lists visibility.  The cache
             row keeps its `hidden` column so a list reappears the
             moment the user re-enables it — no re-sync needed.
             Swatch on each row doubles as a Layer-2 mute toggle
             (same idiom as CalendarView's mute swatch): filled =
             counted in the virtuals, outlined = muted + greyed. -->
        {#each sidebarLists as l (l.id)}
          {const isMuted = $derived(l.muted === true)}
          <div
            class="tasks-side-row group {selectionMatches(selection, { kind: 'list', listId: l.id }) ? 'is-active' : ''}"
            role="listitem"
          >
            <button
              class="tasks-side-swatch tasks-side-swatch-button shrink-0"
              style={isMuted
                ? `background-color: transparent; border-color: ${l.color || '#6b7280'};`
                : `background-color: ${l.color || '#6b7280'}; border-color: ${l.color || '#6b7280'};`}
              title={isMuted ? m.tasks_view_unmute_title() : m.tasks_view_mute_title()}
              aria-label={isMuted ? m.tasks_view_unmute() : m.tasks_view_mute()}
              onclick={(e) => {
                e.stopPropagation()
                void toggleListMuted(l)
              }}
            ></button>
            <button
              class="flex-1 min-w-0 flex items-center gap-1 text-left {isMuted ? 'text-surface-400 dark:text-surface-500' : ''}"
              onclick={() => (selection = { kind: 'list', listId: l.id })}
            >
              <span class="flex-1 truncate">{l.display_name || l.name}</span>
              <span class="tasks-side-count">{listOpenCount(l.id)}</span>
            </button>
          </div>
        {/each}
        {#if lists.length === 0 && !loading}
          <p class="px-4 py-3 text-xs text-surface-500">
            {m.tasks_view_no_lists()}
          </p>
        {/if}
      </div>
    </aside>

    <!-- List pane: header (search + new) → optional account picker
         → task rows. -->
    <div
      class="shrink-0 border-r border-surface-200 dark:border-surface-700 flex flex-col"
      {@attach resizableSidebar({ key: 'tasks.listColumn', defaultWidth: 320, min: 240, max: 600 })}
    >
      <div class="border-b border-surface-200 dark:border-surface-700 p-2">
        <SearchInput bind:value={searchQuery} placeholder={m.tasks_view_search_placeholder()} />
      </div>

      {#if accounts.length > 1}
        <div class="px-3 py-1.5 border-b border-surface-200 dark:border-surface-700">
          <Select
            size="xs"
            class="w-full"
            bind:value={() => accountId, (v) => void selectAccount(v)}
            options={accounts.map((a) => ({ value: a.id, label: a.display_name || a.username }))}
          />
        </div>
      {/if}

      <div class="flex-1 min-h-0 overflow-y-auto">
        {#if loading && tasks.length === 0}
          <div class="p-6 text-center text-sm text-surface-500">{m.tasks_view_loading()}</div>
        {:else if error && tasks.length === 0}
          <div class="p-4 text-sm text-error-500">{error}</div>
        {:else if tasks.length === 0}
          <div class="p-6 text-center text-sm text-surface-500">
            {m.tasks_view_empty()}
          </div>
        {:else if filteredTasks.length === 0}
          <div class="p-6 text-center text-sm text-surface-500">
            {#if searchQuery.trim()}
              {m.tasks_view_no_match({ query: searchQuery.trim() })}
            {:else}
              {m.tasks_view_empty_view()}
            {/if}
          </div>
        {:else}
          {#each filteredTasks as t (taskKey(t))}
            {const completed = $derived(isCompleted(t))}
            {const sourceMail = $derived(parseMailLink(t.url))}
            <div
              class="relative group border-b border-surface-100 dark:border-surface-800"
              role="listitem"
            >
              <div class="flex items-start gap-2 px-3 py-2.5
                  {selectedKey === taskKey(t) ? 'bg-primary-500/10' : 'hover:bg-primary-500/10'}">
                <!-- Checkbox lives outside the row's main button
                     so a click on it doesn't also open the editor.
                     This is the standard pattern for task UIs:
                     the box is a separate target from the body. -->
                <button
                  type="button"
                  class="mt-0.5 w-4 h-4 rounded border border-surface-400 dark:border-surface-500
                         inline-flex items-center justify-center shrink-0
                         {completed ? 'bg-success-500 border-success-500 text-white' : 'hover:border-primary-500'}"
                  title={completed ? m.tasks_view_mark_not_done() : m.tasks_view_mark_done()}
                  aria-label={completed ? m.tasks_view_mark_not_done() : m.tasks_view_mark_done()}
                  aria-pressed={completed}
                  onclick={(e) => {
                    e.stopPropagation()
                    void toggleCompletion(t)
                  }}
                >
                  {#if completed}
                    <Icon name="success" size={12} />
                  {/if}
                </button>
                <button
                  class="flex-1 text-left min-w-0"
                  onclick={() => openTask(t)}
                >
                  <div class="flex items-center gap-2 min-w-0">
                    <span
                      class="text-sm truncate flex-1
                             {completed ? 'line-through text-surface-400' : 'text-surface-900 dark:text-surface-100'}"
                    >
                      {t.summary || m.tasks_view_untitled()}
                    </span>
                    {#if t.due}
                      <span class="text-xs shrink-0 {dueClasses(t)}">{fmtDue(t.due)}</span>
                    {/if}
                  </div>
                  <div class="mt-1 flex flex-wrap items-center gap-1.5">
                    <!-- List swatch chip: the row's list color +
                         display name, so when "All open" is the
                         active view the user can tell at a glance
                         which list each task belongs to. -->
                    {#if selection.kind !== 'list'}
                      <span class="inline-flex items-center gap-1 text-[10px] text-surface-500">
                        <span
                          class="w-2 h-2 rounded-full"
                          style:background-color={listColor(t.task_list_id)}
                          aria-hidden="true"
                        ></span>
                        <span class="truncate max-w-32">{listName(t.task_list_id)}</span>
                      </span>
                    {/if}
                    {#if priorityLabel(t.priority)}
                      <span class="text-[10px] px-1.5 py-0.5 rounded-sm {priorityClasses(t.priority)}">
                        {priorityLabel(t.priority)}
                      </span>
                    {/if}
                    {#if sourceMail}
                      <span class="text-[10px] inline-flex items-center gap-1 px-1.5 py-0.5 rounded-sm bg-primary-500/10 text-primary-500">
                        <Icon name="email-envelope" size={11} />
                        <span>{m.tasks_view_mail_chip()}</span>
                      </span>
                    {/if}
                  </div>
                </button>
              </div>

              <!-- Quick actions cluster — same shape NotesView /
                   MailList use.  Pointer-events disabled when
                   hidden so the row's primary click still hits. -->
              <div
                class="absolute right-1 top-1.5 flex items-center gap-0.5 opacity-0 pointer-events-none transition-opacity
                       group-hover:opacity-100 group-hover:pointer-events-auto
                       focus-within:opacity-100 focus-within:pointer-events-auto"
              >
                {#if sourceMail}
                  <button
                    type="button"
                    class="w-7 h-7 rounded-lg flex items-center justify-center quick-action-btn shadow-sm"
                    title={m.tasks_view_open_source_mail()}
                    aria-label={m.tasks_view_open_source_mail()}
                    onclick={(e) => {
                      e.stopPropagation()
                      openSourceMail(t)
                    }}
                  >
                    <Icon name="email-envelope" size={14} />
                  </button>
                {/if}
                <button
                  type="button"
                  class="w-7 h-7 rounded-lg flex items-center justify-center quick-action-btn quick-action-btn-danger shadow-sm"
                  title={m.tasks_view_delete()}
                  aria-label={m.tasks_view_delete()}
                  onclick={(e) => {
                    e.stopPropagation()
                    void deleteTask(t)
                  }}
                >
                  <Icon name="trash" size={14} />
                </button>
              </div>
            </div>
          {/each}
        {/if}
      </div>
    </div>

    <!-- Editor pane -->
    <div class="flex-1 min-w-0 flex flex-col">
      {#if !draft}
        <div class="flex-1 flex items-center justify-center text-sm text-surface-500">
          {m.tasks_view_editor_empty()}
        </div>
      {:else}
        {const open = $derived(tasks.find((t) => taskKey(t) === selectedKey))}
        {#if open}
          {const sourceMail = $derived(parseMailLink(open.url))}
          <div class="px-5 py-3 border-b border-surface-200 dark:border-surface-700 flex items-center gap-2">
            <input
              class="input flex-1 text-base font-semibold px-3 py-2 rounded-lg"
              placeholder={m.tasks_view_title_placeholder()}
              bind:value={draft.values.summary}
            />
            {#if draft.status === 'saving'}
              <span class="text-xs text-surface-400">{m.tasks_view_saving()}</span>
            {:else if draft.status === 'saved'}
              <span class="text-xs text-success-500">{m.tasks_view_saved()}</span>
            {:else if draft.status === 'error'}
              <span class="text-xs text-error-500">{m.tasks_view_save_failed()}</span>
            {/if}
            <button
              class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center"
              onclick={() => void toggleCompletion(open)}
              title={isCompleted(open) ? m.tasks_view_mark_not_done() : m.tasks_view_mark_done()}
              aria-label={isCompleted(open) ? m.tasks_view_mark_not_done() : m.tasks_view_mark_done()}
              aria-pressed={isCompleted(open)}
            >
              <!-- Icon shows the action the button performs.  When
                   the task is not yet done, the button reads "Mark
                   as done" and shows a plain checkmark.  Once
                   completed, the button flips to "Mark as not
                   done" and shows the same checkmark with a
                   diagonal slash through it — visually "undo this
                   check". -->
              <Icon name={isCompleted(open) ? 'not-done' : 'success'} size={14} />
            </button>
            <!-- Delete keeps the shared outlined base and turns red
                 only on hover — the destructive variant from the
                 CLAUDE.md button vocabulary. -->
            <button
              class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center hover:bg-error-500/15 hover:text-error-500 hover:border-error-500/40"
              onclick={deleteSelected}
              title={m.tasks_view_delete_task()}
              aria-label={m.tasks_view_delete_task()}
            >
              <Icon name="trash" size={14} />
            </button>
            <button
              class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center"
              onclick={clearSelection}
              title={m.tasks_view_close_editor()}
              aria-label={m.tasks_view_close_editor()}
            >
              <Icon name="close" size={14} />
            </button>
          </div>

          <!-- `.tasks-form` scopes the #522 outline-only field
               treatment (see the style block): transparent fills at
               SearchInput's slim height for the inputs, textarea,
               select, and the DateField / TimeField triggers alike.
               The editor sits on the plain canvas, so the
               transparent treatment applies — the New-task modal
               below deliberately does NOT get the class because it
               sits on glass, where the #453 contrast calibration
               depends on the translucent fill. -->
          <div class="tasks-form flex-1 min-h-0 overflow-y-auto p-5 space-y-4 text-sm">
            <div>
              <span class="block text-xs text-surface-500 mb-1">{m.tasks_view_reminder()}</span>
              <!-- Shared DateField + TimeField pair (#126) — same
                   calendar-grid + slot-list pickers EventEditor
                   renders for VEVENT start / end, so a user
                   switching between the Tasks and Calendar views
                   gets the same date/time UX in both places.
                   Native `<input type="datetime-local">` was
                   replaced for that consistency reason — the
                   browser-supplied picker varies wildly across
                   platforms and doesn't match the rest of the
                   form vocabulary.
                   Both pickers render unconditionally — the user
                   can pick a time first and we'll auto-fill the
                   date to today (handled by the auto-default
                   `$effect` further up), so the field reads as a
                   single "Reminder" unit rather than a sequential
                   date-then-time gate. -->
              <div class="flex items-center gap-2">
                <div class="flex-1 min-w-0 max-w-48">
                  <DateField
                    id="tasks-editor-reminder-date"
                    ariaLabel={m.tasks_view_reminder_date()}
                    bind:value={draft.values.date}
                  />
                </div>
                <div class="w-28">
                  <TimeField
                    id="tasks-editor-reminder-time"
                    ariaLabel={m.tasks_view_reminder_time()}
                    bind:value={draft.values.time}
                  />
                </div>
                {#if draft.values.date || draft.values.time}
                  <button
                    class="ml-1 text-xs text-surface-500 hover:text-surface-900 dark:hover:text-surface-100 underline"
                    onclick={() => Object.assign(draft!.values, { date: '', time: '' })}
                  >{m.tasks_view_clear_reminder()}</button>
                {/if}
              </div>
            </div>

            <div>
              <label class="block text-xs text-surface-500 mb-1" for="tasks-editor-priority">{m.tasks_view_priority()}</label>
              <Select
                id="tasks-editor-priority"
                size="sm"
                class="w-36"
                bind:value={draft.values.priority}
                options={priorityOptions}
              />
            </div>

            <div>
              <label class="block text-xs text-surface-500 mb-1" for="tasks-editor-desc">{m.tasks_view_description()}</label>
              <textarea
                id="tasks-editor-desc"
                class="textarea w-full text-sm px-2 py-1 rounded-lg"
                rows="6"
                placeholder={m.tasks_view_description_placeholder()}
                bind:value={draft.values.description}
              ></textarea>
            </div>

            {#if sourceMail}
              <div>
                <p class="block text-xs text-surface-500 mb-1">{m.tasks_view_source()}</p>
                <button
                  class="inline-flex items-center gap-1.5 text-sm px-2 py-1 rounded-lg
                         bg-primary-500/10 text-primary-500 hover:bg-primary-500/20"
                  onclick={() => openSourceMail(open)}
                  title={m.tasks_view_source_mail_title()}
                >
                  <Icon name="email-envelope" size={14} />
                  <span>{m.tasks_view_open_source_mail()}</span>
                </button>
              </div>
            {:else if open.url}
              <div>
                <p class="block text-xs text-surface-500 mb-1">{m.tasks_view_url()}</p>
                <a
                  class="text-sm text-primary-500 hover:underline break-all"
                  href={open.url}
                  target="_blank"
                  rel="noopener noreferrer"
                >{open.url}</a>
              </div>
            {/if}

            <div class="text-xs text-surface-500">
              <span>{m.tasks_view_list_label()}</span>
              <span
                class="inline-flex items-center gap-1 ml-1"
              >
                <span
                  class="w-2 h-2 rounded-full"
                  style:background-color={listColor(open.task_list_id)}
                  aria-hidden="true"
                ></span>
                <span>{listName(open.task_list_id)}</span>
              </span>
            </div>
          </div>
        {/if}
      {/if}
    </div>
  {/if}
  </div>
</div>

<!-- New-task modal — CLAUDE.md modal idiom: backdrop +
     centered card, Escape and outside-click dismiss.  Collects
     every field the editor exposes so a freshly-created task
     can be filled in without an immediate follow-up edit pass.
     Mounted at the document-root level (outside the view's
     flex shell) so the fixed-positioned backdrop sits over
     every column at once. -->
{#if creating}
  <!-- svelte-ignore a11y_click_events_have_key_events a11y_no_static_element_interactions -->
  <div
    class="fixed inset-0 z-50 flex items-center justify-center bg-black/50"
    role="dialog"
    aria-modal="true"
    aria-label={m.tasks_view_new_task()}
    tabindex="-1"
    onclick={(e) => {
      if (e.target === e.currentTarget) cancelCreate()
    }}
    onkeydown={(e) => {
      if (e.key === 'Escape') {
        e.preventDefault()
        cancelCreate()
      }
    }}
  >
    <div class="glass-float rounded-2xl w-lg max-w-full max-h-[90vh] overflow-y-auto p-5">
      <h2 class="text-base font-semibold mb-3">{m.tasks_view_new_task()}</h2>

      <div class="space-y-3 text-sm">
        <div>
          <label class="block text-xs text-surface-500 mb-1" for="new-task-summary">{m.tasks_view_field_title()}</label>
          <input
            id="new-task-summary"
            bind:this={newSummaryInput}
            bind:value={newSummary}
            type="text"
            class="input w-full text-sm px-3 py-2 rounded-lg"
            placeholder={m.tasks_view_new_title_placeholder()}
            onkeydown={(e) => {
              if (e.key === 'Enter' && newSummary.trim() && newTaskListId && !creatingInFlight) {
                e.preventDefault()
                void commitCreate()
              }
            }}
          />
        </div>

        {#if sidebarLists.length > 0}
          <div>
            <label class="block text-xs text-surface-500 mb-1" for="new-task-list">{m.tasks_view_field_list()}</label>
            <!-- Only non-hidden lists are offered as create
                 targets — matches the sidebar filter.  Muted
                 lists DO show: muting is "stop counting these
                 in the virtuals", not "stop using". -->
            <Select
              id="new-task-list"
              size="sm"
              class="w-full"
              bind:value={newTaskListId}
              options={sidebarLists.map((l) => ({ value: l.id, label: l.display_name || l.name }))}
            />
          </div>
        {/if}

        <div>
          <span class="block text-xs text-surface-500 mb-1">{m.tasks_view_reminder()}</span>
          <div class="flex items-center gap-2">
            <div class="flex-1 min-w-0 max-w-48">
              <DateField
                id="new-task-reminder-date"
                ariaLabel={m.tasks_view_reminder_date()}
                bind:value={newReminderDate}
              />
            </div>
            <div class="w-28">
              <TimeField
                id="new-task-reminder-time"
                ariaLabel={m.tasks_view_reminder_time()}
                bind:value={newReminderTime}
              />
            </div>
            {#if newReminderDate || newReminderTime}
              <button
                class="ml-1 text-xs text-surface-500 hover:text-surface-900 dark:hover:text-surface-100 underline"
                onclick={() => {
                  newReminderDate = ''
                  newReminderTime = ''
                }}
              >{m.tasks_view_clear()}</button>
            {/if}
          </div>
        </div>

        <div>
          <label class="block text-xs text-surface-500 mb-1" for="new-task-priority">{m.tasks_view_priority()}</label>
          <Select
            id="new-task-priority"
            size="sm"
            class="w-full"
            bind:value={newPriority}
            options={priorityOptions}
          />
        </div>

        <div>
          <label class="block text-xs text-surface-500 mb-1" for="new-task-description">{m.tasks_view_description()}</label>
          <textarea
            id="new-task-description"
            bind:value={newDescription}
            rows="4"
            class="textarea w-full text-sm px-2 py-1.5 rounded-lg"
            placeholder={m.tasks_view_description_placeholder()}
          ></textarea>
        </div>
      </div>

      <!-- Icon-only confirm / cancel — same pair AND order as the
           inline-form convention: commit (`save-draft`, with the
           `loading` swap) on the left, cancel (`close`) on the
           right, tooltips + aria carrying the labels. -->
      <div class="flex items-center justify-end gap-2 mt-5">
        <button
          class="btn btn-sm preset-filled-primary-500 inline-flex items-center justify-center"
          onclick={() => void commitCreate()}
          disabled={!newSummary.trim() || !newTaskListId || creatingInFlight}
          title={creatingInFlight ? m.tasks_view_creating() : m.tasks_view_create()}
          aria-label={creatingInFlight ? m.tasks_view_creating() : m.tasks_view_create()}
        ><Icon name={creatingInFlight ? 'loading' : 'save-draft'} size={14} /></button>
        <button
          class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center"
          onclick={cancelCreate}
          disabled={creatingInFlight}
          title={m.tasks_view_cancel()}
          aria-label={m.tasks_view_cancel()}
        ><Icon name="close" size={14} /></button>
      </div>
    </div>
  </div>
{/if}

<style>
  /* Outline-only form controls (#522, via #525).  Same treatment as
     ContactsView's `.contact-form`: inside the editor the central
     `.input` / `.textarea` / `.select` fill goes transparent — the
     1px border alone carries the "type here" signal — and
     `padding-block` unifies every control (raw inputs, textarea,
     select, and the DateField / TimeField triggers that carry the
     `.input` class) at SearchInput's slim py-1.5 height.  Being
     unlayered, these rules deliberately win over the per-control
     Tailwind padding utilities.  Scoped to the editor pane only:
     the New-task modal sits on glass, where fields keep the
     translucent fill (#453 contrast calibration). */
  :global(.tasks-form .input),
  :global(.tasks-form .textarea),
  :global(.tasks-form .select) {
    background-color: transparent;
    padding-block: 0.375rem;
  }

  /* Sidebar rows match NotesView's `.notes-side-row` shape so the
     two integration views speak the same visual language.  Defined
     here rather than imported from NotesView to keep this view
     self-contained — same trade-off NotesView itself made. */
  :global(.tasks-side-row) {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 0.5rem;
    padding: 0.375rem 0.625rem;
    color: inherit;
    background: transparent;
    border: none;
    cursor: pointer;
    text-align: left;
  }
  :global(.tasks-side-row:hover) {
    background: var(--color-surface-100);
  }
  :global([data-mode='dark'] .tasks-side-row:hover) {
    background: var(--color-surface-800);
  }
  :global(.tasks-side-row.is-active) {
    background: rgba(var(--color-primary-500) r g b / 0.15);
    color: var(--color-primary-600);
    font-weight: 500;
  }
  :global([data-mode='dark'] .tasks-side-row.is-active) {
    color: var(--color-primary-300);
  }
  :global(.tasks-side-icon) {
    flex-shrink: 0;
    width: 1.125rem;
    text-align: center;
  }
  :global(.tasks-side-count) {
    flex-shrink: 0;
    font-size: 0.6875rem;
    color: var(--color-surface-500);
    padding-left: 0.25rem;
  }
  :global(.tasks-side-swatch) {
    flex-shrink: 0;
    width: 0.875rem;
    height: 0.875rem;
    border-radius: 0.25rem;
    border: 1px solid var(--color-surface-300);
  }
  :global([data-mode='dark'] .tasks-side-swatch) {
    border-color: var(--color-surface-700);
  }
  /* Clickable variant — same shape, but rendered as a button so
     the swatch can carry the Layer-2 mute toggle.  No padding /
     no shadow so it stays visually identical to the static
     swatch; the colour state (filled vs outlined, driven inline
     via `style`) carries the on / off signal. */
  :global(.tasks-side-swatch-button) {
    padding: 0;
    cursor: pointer;
    transition: opacity 80ms ease;
  }
  :global(.tasks-side-swatch-button:hover) {
    opacity: 0.75;
  }
</style>
