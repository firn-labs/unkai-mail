<script lang="ts">
  /**
   * TasksView — the tasks in Nextcloud (#92).
   *
   * They are VTODO components in CalDAV collections.  Reading comes from
   * the local cache, so the view is there at once; a change goes to the
   * server first, so that a conflict shows before anything local changes.
   *
   * A task made from a mail has a `mail://` link to it, which opens the
   * mail through the same handler as in the notes.
   */

  import * as api from './api'
  import { useNextcloudSource } from './nextcloudSource.svelte'
  import { autosave, mayLeave, OpenDraft } from './openDraft.svelte'
  import { formatError } from './errors'
  import { parseMailLink, type MessageRef } from './messageRef'
  import { m } from '../paraglide/messages'
  import { getLocale } from '../paraglide/runtime'
  import DateField from './DateField.svelte'
  import Icon from './Icon.svelte'
  import Select from './Select.svelte'
  import SearchInput from './SearchInput.svelte'
  import TimeField from './TimeField.svelte'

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
  /** `YYYY-MM-DD` and `HH:MM`, as the fields have them. */
  let newReminder = $state({ date: '', time: '' })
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
    newReminder.date = ''
    newReminder.time = ''
    newPriority = 0
    creatingInFlight = false
    creating = true
  }

  function cancelCreate() {
    if (creatingInFlight) return
    creating = false
    newSummary = ''
    newDescription = ''
    newReminder.date = ''
    newReminder.time = ''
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
        newReminder.date || (newReminder.time ? todayLocalDate() : '')
      const dueUnix = localSplitToUnixSecs(dateForSave, newReminder.time)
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
      newReminder.date = ''
      newReminder.time = ''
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
    const soon = diffDays > 0 && diffDays < 7
    return d.toLocaleDateString(getLocale(), soon ? { weekday: 'short', day: 'numeric' } : { month: 'short', day: 'numeric' })
  }

  function priorityLabel(p: number): string {
    if (p >= 1 && p <= 4) return m.tasks_view_priority_high()
    if (p === 5) return m.tasks_view_priority_medium()
    if (p >= 6 && p <= 9) return m.tasks_view_priority_low()
    return ''
  }

  function listColor(id: string): string {
    const list = lists.find((l) => l.id === id)
    return list?.color || 'var(--uk-muted)'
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

  /** Overdue, today, later, without a date, done: the heading above the
   *  first task of each. */
  const headed = $derived.by(() => {
    const group = (t: Task) => {
      if (isCompleted(t)) return m.tasks_view_completed()
      const due = dueMs(t)
      if (due == null) return m.tasks_view_group_no_date()
      if (due < startOfTodayUtcMs) return m.tasks_view_overdue()
      return due < endOfTodayUtcMs ? m.tasks_view_today() : m.tasks_view_group_later()
    }
    let last = ''
    return filteredTasks.map((task) => {
      const name = group(task)
      const heading = name === last ? null : name
      last = name
      return { task, heading }
    })
  })

  const buckets = $derived([
    { kind: 'all' as const, icon: 'tasks' as const, label: m.tasks_view_all_open(), count: allCount },
    { kind: 'today' as const, icon: 'today' as const, label: m.tasks_view_today(), count: todayCount },
    { kind: 'overdue' as const, icon: 'important' as const, label: m.tasks_view_overdue(), count: overdueCount },
    { kind: 'completed' as const, icon: 'success' as const, label: m.tasks_view_completed(), count: 0 },
  ])
  const title = $derived(
    selection.kind === 'list' ? listName(selection.listId) : (buckets.find((b) => b.kind === selection.kind)?.label ?? ''),
  )
</script>

{#snippet when(id: string, value: { date: string; time: string })}
  <div class="uk-lab">
    <span>{m.tasks_view_reminder()}</span>
    <div class="grid grid-cols-[minmax(0,1fr)_112px_auto] gap-2">
      <DateField id="{id}-date" ariaLabel={m.tasks_view_reminder_date()} bind:value={value.date} />
      <TimeField id="{id}-time" ariaLabel={m.tasks_view_reminder_time()} bind:value={value.time} />
      {#if value.date || value.time}
        <button
          type="button"
          class="uk-ib"
          title={m.tasks_view_clear_reminder()}
          aria-label={m.tasks_view_clear_reminder()}
          onclick={() => Object.assign(value, { date: '', time: '' })}
        >
          <Icon name="close" size={16} />
        </button>
      {/if}
    </div>
  </div>
{/snippet}

{#snippet check(t: Task)}
  {const done = $derived(isCompleted(t))}
  <button
    type="button"
    class="uk-cb"
    role="checkbox"
    aria-checked={done}
    title={done ? m.tasks_view_mark_not_done() : m.tasks_view_mark_done()}
    aria-label={done ? m.tasks_view_mark_not_done() : m.tasks_view_mark_done()}
    onclick={() => void toggleCompletion(t)}
  >
    <Icon name="check" size={14} />
  </button>
{/snippet}

<aside class="uk-side" aria-label={m.tasks_view_title()}>
  <button class="uk-btn pri flex-none" disabled={!accountId || lists.length === 0} onclick={startCreate}>
    <Icon name="plus" size={18} />
    {m.tasks_view_new_task()}
  </button>
  <div class="uk-col gap-1 pt-1">
    {#each buckets as b (b.kind)}
      <button class={['uk-nr', selection.kind === b.kind && 'on']} onclick={() => (selection = { kind: b.kind })}>
        <Icon name={b.icon} size={18} />
        <span class="uk-el">{b.label}</span>
        {#if b.count > 0}<span class="uk-n">{b.count}</span>{/if}
      </button>
    {/each}
  </div>

  {#if accounts.length > 1}
    <div class="pt-4">
      <Select
        size="sm"
        class="w-full"
        ariaLabel={m.tasks_view_account()}
        bind:value={() => accountId, (v) => void selectAccount(v)}
        options={accounts.map((a) => ({ value: a.id, label: a.display_name || a.username }))}
      />
    </div>
  {/if}
  <div class="uk-nh"><span>{m.tasks_view_lists()}</span></div>
  <!-- Lists hidden in the settings are left out.  The swatch only takes a
       list out of the four groups above. -->
  {#each sidebarLists as l (l.id)}
    {const muted = $derived(l.muted === true)}
    {const colour = $derived(l.color || 'var(--uk-muted)')}
    <div class="uk-nw" role="listitem">
      <button
        class={['uk-nr pl-[35px]!', selection.kind === 'list' && selection.listId === l.id && 'on', muted && 'text-(--uk-muted)!']}
        onclick={() => (selection = { kind: 'list', listId: l.id })}
      >
        <span class="uk-el">{l.display_name || l.name}</span>
        {#if listOpenCount(l.id) > 0}<span class="visible! uk-n">{listOpenCount(l.id)}</span>{/if}
      </button>
      <button
        class="absolute left-1 grid size-7 place-items-center rounded-lg"
        aria-pressed={!muted}
        title={muted ? m.tasks_view_unmute_title() : m.tasks_view_mute_title()}
        aria-label={muted ? m.tasks_view_unmute() : m.tasks_view_mute()}
        onclick={() => void toggleListMuted(l)}
      >
        <span class="uk-sq" style="background: {muted ? 'transparent' : colour}; box-shadow: inset 0 0 0 1.5px {colour}"></span>
      </button>
    </div>
  {:else}
    {#if !loading}<p class="uk-sm uk-m px-2.5">{m.tasks_view_no_lists()}</p>{/if}
  {/each}
</aside>

<main class={['uk-sheet', draft && 'uk-rd']}>
  <section class="uk-list w-auto! min-w-[320px] flex-[1.07]!" aria-label={title}>
    <div class="uk-lh">
      <h2 class="uk-grow uk-el">{title}</h2>
      <SearchInput bind:value={searchQuery} placeholder={m.tasks_view_search_placeholder()} class="w-[200px] max-w-[50%]" />
      <button
        class="uk-ib t"
        disabled={!accountId || syncing}
        title={syncing ? m.tasks_view_syncing() : m.tasks_view_sync_title()}
        aria-label={syncing ? m.tasks_view_syncing() : m.tasks_view_sync()}
        onclick={() => void manualSync()}
      >
        <Icon name={syncing ? 'loading' : 'sync'} size={16} />
      </button>
    </div>
    {#if error}
      <div class="uk-note err mx-3.5 mb-1" role="alert"><span class="uk-tx">{error}</span></div>
    {/if}
    <div class="uk-scr pb-3">
      {#if accounts.length === 0 && !loading}
        <p class="uk-empty">{m.tasks_view_no_account()}</p>
      {:else if loading && tasks.length === 0}
        <p class="uk-empty">{m.tasks_view_loading()}</p>
      {:else if tasks.length === 0}
        <p class="uk-empty">{m.tasks_view_empty()}</p>
      {:else}
        {#each headed as { task: t, heading } (taskKey(t))}
          {const mail = $derived(parseMailLink(t.url))}
          {const done = $derived(isCompleted(t))}
          {const due = $derived(dueMs(t))}
          {#if heading}<h3 class="uk-gh">{heading}</h3>{/if}
          <div class={['uk-mr min-h-12! gap-2.5 pl-3 pr-3', selectedKey === taskKey(t) && 'on']} role="listitem">
            {@render check(t)}
            <button class="uk-r min-w-0 flex-1 self-stretch gap-2.5! rounded-lg" onclick={() => openTask(t)}>
              <span class={['uk-grow uk-el', selectedKey === taskKey(t) && 'font-semibold', done && 'uk-m line-through']}>
                {t.summary || m.tasks_view_untitled()}
              </span>
              {#if t.priority >= 1 && t.priority <= 4}
                <span class="text-err" title={priorityLabel(t.priority)}><Icon name="important" size={14} /></span>
              {:else if t.priority}
                <span class="uk-sm uk-m">{priorityLabel(t.priority)}</span>
              {/if}
              {#if mail}
                <span class="uk-m" title={m.tasks_view_mail_chip()}><Icon name="email-envelope" size={16} /></span>
              {/if}
              {#if selection.kind !== 'list'}
                <span class="uk-sq size-2.5!" style="background: {listColor(t.task_list_id)}" title={listName(t.task_list_id)}></span>
              {/if}
              <span class={['uk-sm min-w-[64px] text-end', !done && due != null && due < startOfTodayUtcMs ? 'text-err' : 'uk-m']}>
                {fmtDue(t.due)}
              </span>
            </button>
            <div class="uk-qa">
              {#if mail}
                <button
                  type="button"
                  class="uk-ib t"
                  title={m.tasks_view_open_source_mail()}
                  aria-label={m.tasks_view_open_source_mail()}
                  onclick={() => openSourceMail(t)}
                >
                  <Icon name="email-envelope" size={16} />
                </button>
              {/if}
              <button type="button" class="uk-ib t d" title={m.tasks_view_delete()} aria-label={m.tasks_view_delete()} onclick={() => void deleteTask(t)}>
                <Icon name="trash" size={16} />
              </button>
            </div>
          </div>
        {:else}
          <p class="uk-empty">
            {searchQuery.trim() ? m.tasks_view_no_match({ query: searchQuery.trim() }) : m.tasks_view_empty_view()}
          </p>
        {/each}
      {/if}
    </div>
  </section>

  <section class="uk-read">
    {#if draft}
      {const open = $derived(tasks.find((t) => taskKey(t) === selectedKey))}
      {#if open}
        {const mail = $derived(parseMailLink(open.url))}
        <div class="uk-bar">
          <button class="uk-ib uk-only-s" title={m.mail_view_back()} aria-label={m.mail_view_back()} onclick={clearSelection}>
            <Icon name="arrow-left" size={18} />
          </button>
          <span class={['uk-sm uk-grow pl-1.5', draft.status === 'error' ? 'text-err' : 'uk-m']} aria-live="polite">
            {draft.status === 'saving'
              ? m.tasks_view_saving()
              : draft.status === 'saved'
                ? m.tasks_view_saved()
                : draft.status === 'error'
                  ? m.tasks_view_save_failed()
                  : ''}
          </span>
          <button class="uk-ib d" title={m.tasks_view_delete_task()} aria-label={m.tasks_view_delete_task()} onclick={deleteSelected}>
            <Icon name="trash" size={18} />
          </button>
          <button class="uk-ib uk-hide-s" title={m.tasks_view_close_editor()} aria-label={m.tasks_view_close_editor()} onclick={clearSelection}>
            <Icon name="close" size={18} />
          </button>
        </div>
        <div class="uk-scr">
          <div class="uk-col gap-4 p-7 pt-5">
            <div class="uk-r gap-3!">
              {@render check(open)}
              <input
                class={['uk-bare h-9 text-lg font-semibold', isCompleted(open) && 'uk-m line-through']}
                placeholder={m.tasks_view_title_placeholder()}
                aria-label={m.tasks_view_title_placeholder()}
                bind:value={draft.values.summary}
              />
            </div>
            {@render when('tasks-editor-reminder', draft.values)}
            <div class="grid grid-cols-2 gap-3.5">
              <div class="uk-lab">
                <span>{m.tasks_view_field_list()}</span>
                <!-- A task can't be moved to another list. -->
                <span class="uk-r h-9">
                  <span class="uk-sq" style="background: {listColor(open.task_list_id)}"></span>
                  <span class="uk-el">{listName(open.task_list_id)}</span>
                </span>
              </div>
              <div class="uk-lab">
                <span>{m.tasks_view_priority()}</span>
                <Select ariaLabel={m.tasks_view_priority()} bind:value={draft.values.priority} options={priorityOptions} />
              </div>
            </div>
            <label class="uk-lab">
              <span>{m.tasks_view_description()}</span>
              <textarea class="uk-fld min-h-[120px]" placeholder={m.tasks_view_description_placeholder()} bind:value={draft.values.description}></textarea>
            </label>
            {#if mail}
              <button class="uk-prev h-[52px]!" title={m.tasks_view_source_mail_title()} onclick={() => openSourceMail(open)}>
                <Icon name="email-envelope" size={18} />
                <span class="uk-grow uk-el">{m.tasks_view_open_source_mail()}</span>
                <Icon name="nav-forward" size={16} />
              </button>
            {:else if open.url}
              <div class="uk-lab">
                <span>{m.tasks_view_url()}</span>
                <a class="uk-lnk wrap-anywhere" href={open.url} target="_blank" rel="noopener noreferrer">{open.url}</a>
              </div>
            {/if}
          </div>
        </div>
      {/if}
    {:else}
      <p class="uk-empty">{m.tasks_view_editor_empty()}</p>
    {/if}
  </section>
</main>

{#if creating}
  <!-- svelte-ignore a11y_click_events_have_key_events a11y_no_static_element_interactions -->
  <div
    class="uk-veil dim"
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
    <form
      class="uk-dlg w-[min(520px,calc(100%-32px))]!"
      onsubmit={(e) => {
        e.preventDefault()
        if (newSummary.trim() && newTaskListId && !creatingInFlight) void commitCreate()
      }}
    >
      <h2 class="uk-h2">{m.tasks_view_new_task()}</h2>
      <label class="uk-lab">
        <span>{m.tasks_view_field_title()}</span>
        <input bind:this={newSummaryInput} bind:value={newSummary} class="uk-fld font-semibold" placeholder={m.tasks_view_new_title_placeholder()} />
      </label>
      {@render when('new-task-reminder', newReminder)}
      <div class="grid grid-cols-2 gap-3.5">
        <div class="uk-lab">
          <span>{m.tasks_view_field_list()}</span>
          <Select
            ariaLabel={m.tasks_view_field_list()}
            bind:value={newTaskListId}
            options={sidebarLists.map((l) => ({ value: l.id, label: l.display_name || l.name }))}
          />
        </div>
        <div class="uk-lab">
          <span>{m.tasks_view_priority()}</span>
          <Select ariaLabel={m.tasks_view_priority()} bind:value={newPriority} options={priorityOptions} />
        </div>
      </div>
      <label class="uk-lab">
        <span>{m.tasks_view_description()}</span>
        <textarea class="uk-fld min-h-[96px]" placeholder={m.tasks_view_description_placeholder()} bind:value={newDescription}></textarea>
      </label>
      <div class="uk-r justify-end">
        <button type="button" class="uk-btn q" disabled={creatingInFlight} onclick={cancelCreate}>{m.tasks_view_cancel()}</button>
        <button class="uk-btn pri" disabled={!newSummary.trim() || !newTaskListId || creatingInFlight}>
          {creatingInFlight ? m.tasks_view_creating() : m.tasks_view_create()}
        </button>
      </div>
    </form>
  </div>
{/if}
