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
    /** Opened from the setup wizard, where cancelling leads back. */
    fromSetup?: boolean
  }
  let { ondone, oncancel, fromSetup = false }: Props = $props()

  const steps: ReadonlyArray<WizardStep> = [
    { title: m.mail_import_title, text: m.mail_import_file_explainer },
    { title: m.mail_import_step_contents, text: m.mail_import_contents_explainer },
    { title: m.mail_import_step_destination, text: () => (hasMail ? m.mail_import_destination_explainer() : '') },
    { title: m.mail_import_step_copy, text: () => (job && !hasEnded(job) ? m.mail_import_copy_explainer() : '') },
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
  <div class="uk-lab">
    <span>{p.label}</span>
    {#if p.options.length > 0 || loadingPlaces}
      <Select class="w-full" bind:value={p.get, p.set} options={p.options} ariaLabel={p.label} disabled={loadingPlaces} />
      <span class="uk-sm uk-m">{p.hint}</span>
    {:else}
      <Notice tone="warning" text={p.missing} />
    {/if}
  </div>
{/snippet}

<WizardShell label={m.mail_import_title()} {steps} {step} oncancel={close}>
  {#if step === 0}
    <div class="uk-prev h-auto! min-h-[60px] py-2">
      <span class="uk-ft"><Icon name="import-mail" size={18} /></span>
      <span class="uk-grow uk-col">
        <span class="uk-el" title={path}>{path ? path.split(/[\\/]/).pop() : m.mail_import_no_file()}</span>
        {#if reading || contents}
          <span class="uk-sm uk-m" role="status">
            {reading
              ? m.mail_import_reading()
              : contents
                ? m.mail_import_file_summary({ format: formatNames[contents.format](), size: fileSize(contents.size) })
                : ''}
          </span>
        {/if}
      </span>
      <button type="button" class="uk-btn sml flex-none" disabled={reading} onclick={() => void pickFile()}>
        {#if reading}<Icon name="loading" size={16} />{/if}
        {m.mail_import_pick_file()}
      </button>
    </div>
    {#if contents && folders.length === 0}<Notice tone="warning" text={m.mail_import_no_mail()} />{/if}
    {#if contents?.format === 'ost'}<Notice text={m.mail_import_offline_copy()} />{/if}
    <Notice icon="lock" text={m.mail_import_file_untouched()} />
  {:else if step === 1}
    <div class="uk-col gap-2">
      <div class="uk-r">
        <span class="uk-sm uk-m uk-grow">
          {m.mail_import_selected({ folders: chosen.size, items: Object.values(chosenItems).reduce((sum, n) => sum + n, 0) })}
        </span>
        <button type="button" class="uk-lnk uk-sm" onclick={toggleAll}>
          {chosen.size === folders.length ? m.mail_import_select_none() : m.mail_import_select_all()}
        </button>
      </div>
      <div class="uk-card p-1.5!">
        <div class="max-h-[42vh] overflow-y-auto">
          {#each rows as { folder, depth } (folder.id)}
            {const importable = $derived(isImportable(folder))}
            {const on = $derived(chosen.has(folder.id))}
            <button
              type="button"
              class="uk-nr"
              role="checkbox"
              aria-checked={importable && on}
              disabled={!importable}
              style="padding-left: {10 + depth * 18}px"
              onclick={() => toggle(folder.id, !on)}
            >
              {#if importable}
                <span class={['uk-cb', on && 'y']}><Icon name="check" size={14} /></span>
              {:else}
                <span class="w-5"></span>
              {/if}
              <Icon name={importFolderIcon(folder)} size={18} />
              <span class="uk-el">{folder.name}</span>
              {#if importable}<span class="uk-n font-normal!">{count(folder.itemCount)}</span>{/if}
            </button>
          {/each}
        </div>
      </div>
    </div>
    {#if otherFolders.length > 0}
      <Notice text={m.mail_import_other_folders({ folders: count(otherFolders.length) })} />
    {/if}
    {#if contents && contents.unreadableFolders > 0}
      <Notice tone="warning" text={m.mail_import_unreadable_folders({ folders: count(contents.unreadableFolders) })} />
    {/if}
  {:else if step === 2}
    {#if hasMail}
      <div class="uk-col gap-2" role="radiogroup" aria-label={m.mail_import_step_destination()}>
        {#each destinations as option (option.value)}
          <label class={['uk-prev h-auto! min-h-[60px] py-2', option.value !== 'archive' && accounts.length === 0 ? 'opacity-50' : 'cursor-pointer']}>
            <input
              type="radio"
              class="uk-rb"
              name="mail-import-destination"
              value={option.value}
              disabled={option.value !== 'archive' && accounts.length === 0}
              bind:group={destination}
            />
            <span class="uk-grow uk-col">
              <span>{option.label()}</span>
              <span class="uk-sm uk-m">{option.hint()}</span>
            </span>
          </label>
        {/each}
      </div>
      {#if accounts.length === 0}<Notice text={m.mail_import_no_accounts()} />{/if}
    {/if}

    {#if toArchive}
      <label class="uk-lab">
        <span>{m.mail_import_name_label()}</span>
        <input
          type="text"
          class="uk-fld"
          bind:value={name}
          onkeydown={(e) => {
            if (e.key === 'Enter') next()
          }}
        />
        <span class="uk-sm uk-m">{m.mail_import_name_hint()}</span>
      </label>
    {/if}
    {#if toAccount}
      <div class="uk-lab">
        <span>{m.mail_import_account_label()}</span>
        <Select class="w-full" bind:value={accountId} options={accountOptions} ariaLabel={m.mail_import_account_label()} />
      </div>
      <div class="uk-lab">
        <span>{m.mail_import_placement_label()}</span>
        <Select
          class="w-full"
          bind:value={placement}
          options={[
            { value: 'folder', label: m.mail_import_placement_folder() },
            { value: 'merge', label: m.mail_import_placement_merge() },
          ]}
          ariaLabel={m.mail_import_placement_label()}
        />
        <span class="uk-sm uk-m">
          {placement === 'folder' ? m.mail_import_placement_folder_hint() : m.mail_import_placement_merge_hint()}
        </span>
      </div>
      {#if placement === 'folder'}
        <label class="uk-lab">
          <span>{m.mail_import_folder_name_label()}</span>
          <input
            type="text"
            class="uk-fld"
            bind:value={folderName}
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
    <dl class="uk-kv rounded-xl bg-(--uk-raised) px-4 py-3">
      <dt>{m.mail_import_summary_file()}</dt>
      <dd class="uk-el" title={path}>{path.split(/[\\/]/).pop() ?? path}</dd>
      <dt>{m.mail_import_summary_folders()}</dt>
      <dd>{count(chosen.size)}</dd>
      {#each Object.entries(itemNames) as [kind, label] (kind)}
        {const items = $derived(chosenItems[kind as MailFileFolder['kind']])}
        {#if items !== undefined}
          <dt>{label()}</dt>
          <dd>{count(items)}</dd>
        {/if}
      {/each}
    </dl>
    {#if toArchive}<Notice text={m.mail_import_space_hint()} />{/if}
    {#if toAccount}<Notice text={m.mail_import_upload_hint()} />{/if}
  {:else if job}
    <div class="uk-col gap-3"><MailImportStatus {job} /></div>
  {/if}

  {#if error}
    <div class="uk-note err" role="alert"><span class="uk-tx wrap-break-word">{error}</span></div>
  {/if}

  {#snippet actions()}
    {#if step === 0}
      <button class="uk-btn q" onclick={close}>{fromSetup ? m.account_setup_button_back() : m.account_setup_cert_button_cancel()}</button>
    {:else if step < 3}
      <button class="uk-btn q" onclick={back}>{m.account_setup_button_back()}</button>
    {/if}
    <span class="uk-grow"></span>
    {#if step < 2}
      <button class="uk-btn pri" disabled={!canContinue} onclick={next}>{m.account_setup_button_next()}</button>
    {:else if step === 2}
      <button class="uk-btn pri" disabled={!canContinue || starting} onclick={next}>
        {#if starting}<Icon name="loading" size={18} />{/if}
        {m.mail_import_start()}
      </button>
    {:else if job?.state === 'done'}
      <button class="uk-btn pri" onclick={close}>
        {job.report.archive ? m.mail_import_open_archive() : job.accountId ? m.mail_import_open_account() : m.mail_import_finish()}
      </button>
    {:else if job}
      <button class="uk-btn q" disabled={job.cancelled} onclick={() => mailImportsStore.cancel(importId)}>{m.mail_import_cancel()}</button>
      <button class="uk-btn pri" onclick={close}>{m.mail_import_background()}</button>
    {/if}
  {/snippet}
</WizardShell>
