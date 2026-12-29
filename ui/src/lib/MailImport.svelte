<script lang="ts">
  /**
   * MailImport — the wizard that brings mail, contacts, events, tasks
   * and notes from a file into Unkai (#658): pick the file, choose
   * folders, choose where they go, copy.  The mail becomes an archive in
   * Unkai, goes into an account, or both.  Everything else goes into an
   * address book, a calendar, a task list, or the notes of an account.
   * The copy runs in the backend, so closing the wizard doesn't stop it.
   *
   * It knows no file format.  The backend recognises the file and
   * answers with a folder list, whatever the format is.
   */

  import { onMount } from 'svelte'
  import * as api from './api'
  import type {
    Account,
    AddressbookSummary,
    CalendarSummary,
    MailFileContents,
    MailFileFolder,
    MailImportRequest,
    NextcloudAccount,
    TaskList,
  } from './api'
  import {
    archiveNameFromPath,
    importFolderIcon,
    importFolderRows,
    importTarget,
    isImportable,
    toggleFolder,
  } from './archives'
  import { formatError } from './errors'
  import Icon from './Icon.svelte'
  import { hasEnded, mailImportsStore } from './mailImportsStore.svelte'
  import MailImportStatus from './MailImportStatus.svelte'
  import Notice from './Notice.svelte'
  import Select from './Select.svelte'
  import WizardShell, { type WizardStep } from './WizardShell.svelte'
  import { m } from '../paraglide/messages'

  interface Props {
    /** Finished; the user wants to see the mail. */
    ondone: (target: { archiveId?: string; accountId?: string }) => void
    oncancel: () => void
  }
  let { ondone, oncancel }: Props = $props()

  const steps: ReadonlyArray<WizardStep> = [
    { title: () => m.mail_import_step_file(), icon: 'files' },
    { title: () => m.mail_import_step_contents(), icon: 'bullet-list' },
    { title: () => m.mail_import_step_destination(), icon: 'move-to-folder' },
    { title: () => m.mail_import_step_copy(), icon: 'import-mail' },
  ]
  let step = $state(0)
  let error = $state('')

  const formatNames: Record<MailFileContents['format'], () => string> = {
    pst: () => m.mail_import_format_pst(),
    ost: () => m.mail_import_format_ost(),
  }

  // ── File ────────────────────────────────────────────────────
  let path = $state('')
  let contents = $state<MailFileContents | null>(null)
  let reading = $state(false)

  async function pickFile() {
    error = ''
    try {
      const picked = await api.archives.pickMailFile()
      if (!picked) return
      path = picked
      contents = null
      reading = true
      const found = await api.archives.inspectMailFile({ path: picked })
      contents = found
      chosen = new Set(found.folders.filter(isImportable).map((f) => f.id))
      name = archiveNameFromPath(picked)
      folderName = name
      void loadPlaces(found)
    } catch (e) {
      error = formatError(e) || m.mail_import_read_failed()
    } finally {
      reading = false
    }
  }

  // ── Contents ────────────────────────────────────────────────
  let chosen = $state.raw<Set<number>>(new Set())
  const rows = $derived(importFolderRows(contents?.folders ?? []))
  const folders = $derived((contents?.folders ?? []).filter(isImportable))
  const otherFolders = $derived(
    (contents?.folders ?? []).filter((f) => !isImportable(f) && f.itemCount > 0),
  )
  /** Kind → number of items in the chosen folders of that kind. */
  const chosenItems = $derived.by(() => {
    const items: Partial<Record<MailFileFolder['kind'], number>> = {}
    for (const f of folders) {
      if (chosen.has(f.id)) items[f.kind] = (items[f.kind] ?? 0) + f.itemCount
    }
    return items
  })
  const hasMail = $derived(chosenItems.mail !== undefined)
  const itemNames: Partial<Record<MailFileFolder['kind'], () => string>> = {
    mail: () => m.mail_import_summary_mails(),
    contact: () => m.mail_import_contacts(),
    event: () => m.mail_import_events(),
    task: () => m.mail_import_tasks(),
    note: () => m.mail_import_notes(),
  }

  function toggle(id: number, on: boolean) {
    chosen = toggleFolder(contents?.folders ?? [], chosen, id, on)
  }
  function toggleAll() {
    const all = chosen.size === folders.length
    chosen = new Set(all ? [] : folders.map((f) => f.id))
  }

  // ── Destination ─────────────────────────────────────────────
  let destination = $state<'archive' | 'account' | 'both'>('archive')
  const toArchive = $derived(hasMail && destination !== 'account')
  const toAccount = $derived(hasMail && destination !== 'archive')
  let name = $state('')

  let accounts = $state<Account[]>([])
  let accountId = $state('')
  const accountOptions = $derived(
    accounts.map((a) => ({ value: a.id, label: `${a.display_name} (${a.email})` })),
  )
  /** A folder of its own is the default, because mixing old mail into
   *  a full mailbox is hard to undo. */
  let placement = $state<'folder' | 'merge'>('folder')
  let folderName = $state('')

  onMount(async () => {
    try {
      accounts = await api.archives.listImportAccounts()
      accountId = accounts[0]?.id ?? ''
    } catch (e) {
      console.warn('list_import_accounts failed:', e)
    }
  })

  interface Place {
    value: string
    label: string
  }
  /** What all accounts have for things that aren't mail. */
  let books = $state.raw<(Place & { target: NonNullable<MailImportRequest['contacts']> })[]>([])
  let bookId = $state('')
  let calendars = $state.raw<Place[]>([])
  let calendarId = $state('')
  let taskLists = $state.raw<Place[]>([])
  let taskListId = $state('')
  let notesAccounts = $state.raw<Place[]>([])
  let notesAccountId = $state('')
  let loadingPlaces = $state(false)

  /** One server that doesn't answer must not hide the others. */
  async function fromAll<T>(sources: NextcloudAccount[], get: (ncId: string) => Promise<T[]>) {
    const lists = await Promise.all(
      sources.map(async (source) => {
        try {
          return (await get(source.id)).map((item) => ({ item, source }))
        } catch (e) {
          console.warn('import: an account has no answer:', e)
          return []
        }
      }),
    )
    return lists.flat()
  }

  /** The cached lists are empty until the tasks were opened once. */
  async function loadTaskLists(ncId: string): Promise<TaskList[]> {
    try {
      return await api.tasks.syncNextcloudTaskLists({ ncId })
    } catch (e) {
      console.warn('import: task lists not refreshed:', e)
      return api.tasks.listNextcloudTaskLists({ ncId })
    }
  }

  /** Only what the file needs, because most of it is looked up on the
   *  server. */
  async function loadPlaces({ folders }: MailFileContents) {
    const has = (kind: MailFileFolder['kind']) => folders.some((f) => f.kind === kind)
    if (!folders.some((f) => isImportable(f) && f.kind !== 'mail')) return
    loadingPlaces = true
    try {
      const sources: NextcloudAccount[] = await api.nextcloud.getNextcloudAccounts()
      const account = (source: NextcloudAccount): string => source.display_name ?? source.username
      const label = (name: string, source: NextcloudAccount) =>
        sources.length > 1 ? `${name} (${account(source)})` : name
      const usable = (item: { read_only: boolean; hidden: boolean }) =>
        !item.read_only && !item.hidden
      const loadBooks = async () => {
        const found = await fromAll<AddressbookSummary>(sources, (ncId) =>
          api.contacts.listNextcloudAddressbooks({ ncId }),
        )
        books = found.map(({ item, source }) => ({
          value: `${source.id} ${item.path}`,
          label: label(item.display_name ?? item.name, source),
          target: { ncId: source.id, url: item.path, name: item.name },
        }))
        bookId = books[0]?.value ?? ''
      }
      const loadCalendars = async () => {
        const found = await fromAll<CalendarSummary>(sources, (ncId) =>
          api.calendar.getCachedCalendars({ ncId }),
        )
        calendars = found
          .filter(({ item }) => usable(item))
          .map(({ item, source }) => ({ value: item.id, label: label(item.display_name, source) }))
        calendarId = calendars[0]?.value ?? ''
      }
      const loadTasks = async () => {
        const found = await fromAll<TaskList>(
          sources.filter((s) => s.capabilities?.tasks && s.capabilities.caldav),
          loadTaskLists,
        )
        taskLists = found
          .filter(({ item }) => usable(item))
          .map(({ item, source }) => ({ value: item.id, label: label(item.display_name, source) }))
        taskListId = taskLists[0]?.value ?? ''
      }
      notesAccounts = sources
        .filter((s) => s.capabilities?.notes)
        .map((s) => ({ value: s.id, label: account(s) }))
      notesAccountId = notesAccounts[0]?.value ?? ''
      await Promise.all([
        has('contact') && loadBooks(),
        has('event') && loadCalendars(),
        has('task') && loadTasks(),
      ])
    } catch (e) {
      console.warn('import: places for contacts and the like not loaded:', e)
    } finally {
      loadingPlaces = false
    }
  }

  const destinations = [
    {
      value: 'archive',
      label: () => m.mail_import_to_archive(),
      hint: () => m.mail_import_to_archive_hint(),
    },
    {
      value: 'account',
      label: () => m.mail_import_to_account(),
      hint: () => m.mail_import_to_account_hint(),
    },
    {
      value: 'both',
      label: () => m.mail_import_to_both(),
      hint: () => m.mail_import_to_both_hint(),
    },
  ] as const

  // ── Copy ────────────────────────────────────────────────────
  /** Set once the backend has accepted the import. */
  let importId = $state('')
  let starting = $state(false)
  const job = $derived(mailImportsStore.list.find((j) => j.importId === importId))

  async function startImport() {
    error = ''
    starting = true
    const id = crypto.randomUUID()
    try {
      await api.archives.startMailImport({
        request: {
          importId: id,
          path,
          folders: [...chosen],
          archiveName: toArchive ? name.trim() : null,
          account: toAccount
            ? { accountId, folder: placement === 'folder' ? folderName.trim() : null }
            : null,
          contacts:
            chosenItems.contact !== undefined
              ? (books.find((b) => b.value === bookId)?.target ?? null)
              : null,
          calendarId: chosenItems.event !== undefined ? calendarId : null,
          taskListId: chosenItems.task !== undefined ? taskListId : null,
          notesAccountId: chosenItems.note !== undefined ? notesAccountId : null,
        },
      })
      await mailImportsStore.load()
      importId = id
      step = 3
    } catch (e) {
      error = formatError(e) || m.mail_import_failed()
    } finally {
      starting = false
    }
  }

  // Cancelled or failed before anything was kept: back to where it can
  // be started again.
  $effect(() => {
    if (!importId || (job && job.state !== 'failed')) return
    if (job?.state === 'failed') {
      error = job.error || m.mail_import_failed()
      void mailImportsStore.dismiss(importId)
    }
    importId = ''
    step = 2
  })

  const canContinue = $derived(
    step === 0
      ? !!contents && folders.length > 0
      : step === 1
        ? chosen.size > 0
        : (!toArchive || name.trim() !== '') &&
          (!toAccount || (!!accountId && (placement === 'merge' || folderName.trim() !== ''))) &&
          (chosenItems.contact === undefined || !!bookId) &&
          (chosenItems.event === undefined || !!calendarId) &&
          (chosenItems.task === undefined || !!taskListId) &&
          (chosenItems.note === undefined || !!notesAccountId),
  )
  function next() {
    if (!canContinue || starting) return
    if (step === 2) void startImport()
    else step++
  }
  function back() {
    error = ''
    step--
  }
  function close() {
    if (job?.state !== 'done') return oncancel()
    void mailImportsStore.seen(job)
    ondone(importTarget(job))
  }

  const count = (n: number) => n.toLocaleString()
  function fileSize(bytes: number): string {
    const mb = bytes / 1024 / 1024
    return mb >= 1024
      ? `${(mb / 1024).toLocaleString(undefined, { maximumFractionDigits: 1 })} GB`
      : `${mb.toLocaleString(undefined, { maximumFractionDigits: 1 })} MB`
  }
</script>

{#snippet fact(label: string, value: string)}
  <div class="flex justify-between gap-4 py-1.5">
    <dt class="text-surface-500 shrink-0">{label}</dt>
    <dd class="truncate" title={value}>{value}</dd>
  </div>
{/snippet}

<!-- Where one kind of item goes. -->
{#snippet place(p: {
  label: string
  hint: string
  /** Shown if there is nothing to choose. */
  missing: string
  options: Place[]
  get: () => string
  set: (value: string) => void
})}
  <div class="mb-4">
    <span class="block text-sm font-medium text-surface-700 dark:text-surface-300 mb-1">
      {p.label}
    </span>
    {#if p.options.length > 0 || loadingPlaces}
      <Select
        bind:value={p.get, p.set}
        options={p.options}
        ariaLabel={p.label}
        disabled={loadingPlaces}
      />
      <span class="block text-xs text-surface-500 mt-1">{p.hint}</span>
    {:else}
      <Notice tone="warning" text={p.missing} />
    {/if}
  </div>
{/snippet}

<WizardShell
  title={m.mail_import_title()}
  subtitle={m.mail_import_subtitle()}
  {steps}
  {step}
  oncancel={close}
>
  {#if step === 0}
    <p class="text-sm text-surface-500 mb-4">{m.mail_import_file_explainer()}</p>
    <div class="flex items-center gap-3 mb-4 p-3 rounded-lg bg-surface-200/50 dark:bg-surface-700/40">
      <div class="min-w-0 flex-1">
        {#if path}
          <p class="text-sm font-medium truncate" title={path}>{path.split(/[\\/]/).pop()}</p>
          <p class="text-xs text-surface-500">
            {#if reading}
              {m.mail_import_reading()}
            {:else if contents}
              {m.mail_import_file_summary({
                format: formatNames[contents.format](),
                size: fileSize(contents.size),
              })}
            {/if}
          </p>
        {:else}
          <p class="text-sm text-surface-500">{m.mail_import_no_file()}</p>
        {/if}
      </div>
      <button
        type="button"
        class="btn btn-sm preset-tonal-surface inline-flex items-center justify-center gap-1.5 shrink-0"
        disabled={reading}
        onclick={() => void pickFile()}
      >
        <Icon name={reading ? 'loading' : 'files'} size={14} />
        {m.mail_import_pick_file()}
      </button>
    </div>
    {#if contents && folders.length === 0}
      <Notice tone="warning" text={m.mail_import_no_mail()} />
    {/if}
    {#if contents?.format === 'ost'}
      <Notice text={m.mail_import_offline_copy()} />
    {/if}
    <Notice icon="lock" text={m.mail_import_file_untouched()} />
  {:else if step === 1}
    <p class="text-sm text-surface-500 mb-4">{m.mail_import_contents_explainer()}</p>
    <div class="flex items-center justify-between mb-2 text-xs text-surface-500">
      <span>
        {m.mail_import_selected({ folders: chosen.size, items: Object.values(chosenItems).reduce((sum, n) => sum + n, 0) })}
      </span>
      <button type="button" class="text-primary-600 dark:text-primary-300 hover:underline" onclick={toggleAll}>
        {chosen.size === folders.length
          ? m.mail_import_select_none()
          : m.mail_import_select_all()}
      </button>
    </div>
    <div
      class="max-h-80 overflow-y-auto mb-4 p-1 rounded-lg border border-surface-300 dark:border-surface-600"
    >
      {#each rows as { folder, depth } (folder.id)}
        <label
          class="flex items-center gap-2 pr-3 py-1.5 rounded-lg text-sm cursor-pointer hover:bg-primary-500/10 transition-colors duration-150 ease-out"
          style:padding-left={`${0.75 + depth}rem`}
        >
          {#if isImportable(folder)}
            <input
              type="checkbox"
              class="checkbox"
              checked={chosen.has(folder.id)}
              onchange={(e) => toggle(folder.id, e.currentTarget.checked)}
            />
          {:else}
            <span class="w-4"></span>
          {/if}
          <Icon name={importFolderIcon(folder)} size={16} />
          <span class="flex-1 truncate">{folder.name}</span>
          {#if isImportable(folder)}
            <span class="text-xs text-surface-500 tabular-nums">{count(folder.itemCount)}</span>
          {/if}
        </label>
      {/each}
    </div>
    {#if otherFolders.length > 0}
      <Notice text={m.mail_import_other_folders({ folders: count(otherFolders.length) })} />
    {/if}
    {#if contents && contents.unreadableFolders > 0}
      <Notice tone="warning" text={m.mail_import_unreadable_folders({ folders: count(contents.unreadableFolders) })} />
    {/if}
  {:else if step === 2}
    {#if hasMail}
      <p class="text-sm text-surface-500 mb-4">{m.mail_import_destination_explainer()}</p>
      <div class="space-y-2 mb-4">
        {#each destinations as option (option.value)}
          {const disabled = $derived(option.value !== 'archive' && accounts.length === 0)}
          <label
            class="flex items-start gap-2 p-3 rounded-lg border transition-colors {disabled
              ? 'opacity-50 cursor-not-allowed'
              : 'cursor-pointer'} {destination === option.value
              ? 'border-primary-500/60 bg-primary-500/5'
              : 'border-surface-300 dark:border-surface-600 hover:bg-surface-200/40 dark:hover:bg-surface-700/30'}"
          >
            <input
              type="radio"
              class="radio mt-0.5"
              name="mail-import-destination"
              value={option.value}
              {disabled}
              bind:group={destination}
            />
            <span class="min-w-0">
              <span class="block text-sm font-medium text-surface-700 dark:text-surface-200">
                {option.label()}
              </span>
              <span class="block text-xs text-surface-500">{option.hint()}</span>
            </span>
          </label>
        {/each}
      </div>
      {#if accounts.length === 0}
        <Notice text={m.mail_import_no_accounts()} />
      {/if}
    {/if}

    {#if toArchive}
      <label class="block mb-4">
        <span class="text-sm font-medium text-surface-700 dark:text-surface-300">
          {m.mail_import_name_label()}
        </span>
        <div class="relative mt-1">
          <span
            class="absolute left-2.5 top-1/2 -translate-y-1/2 text-surface-400 pointer-events-none flex items-center"
            aria-hidden="true"
          >
            <Icon name="archive" size={14} />
          </span>
          <input
            type="text"
            bind:value={name}
            class="input w-full pl-8 pr-3 py-2 rounded-lg"
            onkeydown={(e) => {
              if (e.key === 'Enter') next()
            }}
          />
        </div>
        <span class="block text-xs text-surface-500 mt-1">{m.mail_import_name_hint()}</span>
      </label>
    {/if}

    {#if toAccount}
      <div class="mb-4">
        <span class="block text-sm font-medium text-surface-700 dark:text-surface-300 mb-1">
          {m.mail_import_account_label()}
        </span>
        <Select
          bind:value={accountId}
          options={accountOptions}
          ariaLabel={m.mail_import_account_label()}
        />
      </div>
      <div class="mb-4">
        <span class="block text-sm font-medium text-surface-700 dark:text-surface-300 mb-1">
          {m.mail_import_placement_label()}
        </span>
        <Select
          bind:value={placement}
          options={[
            { value: 'folder', label: m.mail_import_placement_folder() },
            { value: 'merge', label: m.mail_import_placement_merge() },
          ]}
          ariaLabel={m.mail_import_placement_label()}
        />
        <span class="block text-xs text-surface-500 mt-1">
          {placement === 'folder'
            ? m.mail_import_placement_folder_hint()
            : m.mail_import_placement_merge_hint()}
        </span>
      </div>
      {#if placement === 'folder'}
        <label class="block mb-4">
          <span class="text-sm font-medium text-surface-700 dark:text-surface-300">
            {m.mail_import_folder_name_label()}
          </span>
          <input
            type="text"
            bind:value={folderName}
            class="input w-full mt-1 px-3 py-2 rounded-lg"
            onkeydown={(e) => {
              if (e.key === 'Enter') next()
            }}
          />
        </label>
      {/if}
    {/if}
    {#if chosenItems.contact !== undefined}
      {@render place({
        label: m.mail_import_addressbook_label(),
        hint: m.mail_import_addressbook_hint(),
        missing: m.mail_import_no_addressbook(),
        options: books,
        get: () => bookId,
        set: (id) => (bookId = id),
      })}
    {/if}
    {#if chosenItems.event !== undefined}
      {@render place({
        label: m.mail_import_calendar_label(),
        hint: m.mail_import_calendar_hint(),
        missing: m.mail_import_no_calendar(),
        options: calendars,
        get: () => calendarId,
        set: (id) => (calendarId = id),
      })}
    {/if}
    {#if chosenItems.task !== undefined}
      {@render place({
        label: m.mail_import_task_list_label(),
        hint: m.mail_import_task_list_hint(),
        missing: m.mail_import_no_task_list(),
        options: taskLists,
        get: () => taskListId,
        set: (id) => (taskListId = id),
      })}
    {/if}
    {#if chosenItems.note !== undefined}
      {@render place({
        label: m.mail_import_notes_label(),
        hint: m.mail_import_notes_hint(),
        missing: m.mail_import_no_notes(),
        options: notesAccounts,
        get: () => notesAccountId,
        set: (id) => (notesAccountId = id),
      })}
    {/if}
    <dl class="mb-4 p-3 rounded-lg bg-surface-200/50 dark:bg-surface-700/40 text-sm">
      {@render fact(m.mail_import_summary_file(), path.split(/[\\/]/).pop() ?? path)}
      {@render fact(m.mail_import_summary_folders(), count(chosen.size))}
      {#each Object.entries(itemNames) as [kind, label] (kind)}
        {const items = $derived(chosenItems[kind as MailFileFolder['kind']])}
        {#if items !== undefined}
          {@render fact(label(), count(items))}
        {/if}
      {/each}
    </dl>
    {#if toArchive}
      <Notice text={m.mail_import_space_hint()} />
    {/if}
    {#if toAccount}
      <Notice text={m.mail_import_upload_hint()} />
    {/if}
  {:else if job}
    {#if !hasEnded(job)}
      <p class="text-sm text-surface-500 mb-4">{m.mail_import_copy_explainer()}</p>
    {/if}
    <MailImportStatus {job} />
  {/if}

  {#if error}
    <div class="mb-4 p-3 rounded-lg bg-error-500/10 text-sm text-error-500 wrap-break-word" role="alert">
      {error}
    </div>
  {/if}

  <div class="flex justify-between mt-6">
    {#if step > 0 && step < 3}
      <button class="btn preset-outlined-surface-500 flex items-center gap-1" onclick={back}>
        <Icon name="arrow-left" size={14} />
        {m.account_setup_button_back()}
      </button>
    {:else}
      <div></div>
    {/if}

    {#if step < 2}
      <button
        class="btn preset-filled-primary-500 flex items-center gap-1"
        disabled={!canContinue}
        onclick={next}
      >
        {m.account_setup_button_next()}
        <Icon name="arrow-right" size={14} />
      </button>
    {:else if step === 2}
      <button
        class="btn preset-filled-primary-500 flex items-center gap-1"
        disabled={!canContinue || starting}
        onclick={next}
      >
        <Icon name={starting ? 'loading' : 'import-mail'} size={14} />
        {m.mail_import_start()}
      </button>
    {:else if job?.state === 'done'}
      <button class="btn preset-filled-primary-500 flex items-center gap-1" onclick={close}>
        {#if job.report.archive}
          <Icon name="archive" size={14} />
          {m.mail_import_open_archive()}
        {:else if job.accountId}
          <Icon name="email-envelope" size={14} />
          {m.mail_import_open_account()}
        {:else}
          <Icon name="success" size={14} />
          {m.mail_import_finish()}
        {/if}
      </button>
    {:else if job}
      <div class="flex gap-2">
        <button
          class="btn preset-outlined-surface-500"
          disabled={job.cancelled}
          onclick={() => mailImportsStore.cancel(importId)}
        >
          {m.mail_import_cancel()}
        </button>
        <button class="btn preset-filled-primary-500" onclick={close}>
          {m.mail_import_background()}
        </button>
      </div>
    {/if}
  </div>
</WizardShell>
