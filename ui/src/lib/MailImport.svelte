<script lang="ts">
  /**
   * MailImport — the wizard that brings mail from a file into Unkai
   * (#658): pick the file, choose folders, choose where it goes, copy.
   * The mail becomes an archive in Unkai, goes into an account, or both.
   *
   * It knows no file format.  The backend recognises the file and
   * answers with a folder list, whatever the format is.
   */

  import { onDestroy, onMount } from 'svelte'
  import * as api from './api'
  import type { Account, MailFileContents, MailImportProgress, MailImportReport } from './api'
  import { archiveNameFromPath, mailFolderRows, toggleFolder } from './archives'
  import { formatError } from './errors'
  import Icon, { type IconName } from './Icon.svelte'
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
    { title: () => m.mail_import_step_copy(), icon: 'download' },
  ]
  let step = $state(0)
  let error = $state('')

  const formatNames: Record<MailFileContents['format'], () => string> = {
    pst: () => m.mail_import_format_pst(),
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
      chosen = new Set(found.folders.filter((f) => f.kind === 'mail').map((f) => f.id))
      name = archiveNameFromPath(picked)
      folderName = name
    } catch (e) {
      error = formatError(e) || m.mail_import_read_failed()
    } finally {
      reading = false
    }
  }

  // ── Contents ────────────────────────────────────────────────
  let chosen = $state.raw<Set<number>>(new Set())
  const rows = $derived(mailFolderRows(contents?.folders ?? []))
  const mailFolders = $derived((contents?.folders ?? []).filter((f) => f.kind === 'mail'))
  const otherFolders = $derived(
    (contents?.folders ?? []).filter((f) => f.kind !== 'mail' && f.itemCount > 0),
  )
  const chosenMails = $derived(
    mailFolders.reduce((sum, f) => sum + (chosen.has(f.id) ? f.itemCount : 0), 0),
  )

  function toggle(id: number, on: boolean) {
    chosen = toggleFolder(contents?.folders ?? [], chosen, id, on)
  }
  function toggleAll() {
    const all = chosen.size === mailFolders.length
    chosen = new Set(all ? [] : mailFolders.map((f) => f.id))
  }

  // ── Destination ─────────────────────────────────────────────
  let destination = $state<'archive' | 'account' | 'both'>('archive')
  const toArchive = $derived(destination !== 'account')
  const toAccount = $derived(destination !== 'archive')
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
  let importId = ''
  let running = $state(false)
  let cancelling = $state(false)
  let progress = $state<MailImportProgress | null>(null)
  let report = $state<MailImportReport | null>(null)
  const percent = $derived(
    progress && progress.total > 0 ? Math.round((progress.done / progress.total) * 100) : 0,
  )

  async function startImport() {
    error = ''
    importId = crypto.randomUUID()
    progress = null
    report = null
    running = true
    cancelling = false
    step = 3
    let unlisten: (() => void) | undefined
    try {
      unlisten = await api.onAppEvent('mail-import-progress', (e) => {
        if (e.payload.importId === importId) progress = e.payload
      })
      report = await api.archives.importMailFile({
        request: {
          importId,
          path,
          folders: [...chosen],
          archiveName: toArchive ? name.trim() : null,
          account: toAccount
            ? { accountId, folder: placement === 'folder' ? folderName.trim() : null }
            : null,
        },
      })
    } catch (e) {
      // Nothing was kept, so go back to where it can be started again.
      step = 2
      if (!cancelling) error = formatError(e) || m.mail_import_failed()
    } finally {
      unlisten?.()
      running = false
    }
  }

  function cancelImport() {
    cancelling = true
    void api.archives
      .cancelMailImport({ importId })
      .catch((e) => console.warn('cancel_mail_import failed:', e))
  }
  // Nobody would see the result any more.
  onDestroy(() => {
    if (running) cancelImport()
  })

  const canContinue = $derived(
    step === 0
      ? !!contents && mailFolders.length > 0
      : step === 1
        ? chosen.size > 0
        : (!toArchive || name.trim() !== '') &&
          (!toAccount || (!!accountId && (placement === 'merge' || folderName.trim() !== ''))),
  )
  function next() {
    if (!canContinue) return
    if (step === 2) void startImport()
    else step++
  }
  function back() {
    error = ''
    step--
  }
  function close() {
    if (report?.archive) ondone({ archiveId: report.archive.id })
    else if (report?.upload) ondone({ accountId })
    else oncancel()
  }

  const count = (n: number) => n.toLocaleString()
  function fileSize(bytes: number): string {
    const mb = bytes / 1024 / 1024
    return mb >= 1024
      ? `${(mb / 1024).toLocaleString(undefined, { maximumFractionDigits: 1 })} GB`
      : `${mb.toLocaleString(undefined, { maximumFractionDigits: 1 })} MB`
  }
</script>

{#snippet notice(icon: IconName, text: string, tone: 'neutral' | 'warning' = 'neutral')}
  <div
    class="mb-4 p-3 rounded-lg border text-xs text-surface-600 dark:text-surface-400 flex items-start gap-2 {tone ===
    'warning'
      ? 'border-warning-500/40 bg-warning-500/5'
      : 'border-surface-300 dark:border-surface-600'}"
  >
    <span class="mt-0.5"><Icon name={icon} size={14} /></span>
    <span>{text}</span>
  </div>
{/snippet}

{#snippet done(text: string)}
  <div
    class="mb-4 p-3 rounded-lg border border-success-500/30 bg-success-500/5 text-sm text-surface-700 dark:text-surface-300 flex items-start gap-2"
  >
    <span class="text-success-500 mt-0.5"><Icon name="success" size={16} /></span>
    <span>{text}</span>
  </div>
{/snippet}

{#snippet fact(label: string, value: string)}
  <div class="flex justify-between gap-4 py-1.5">
    <dt class="text-surface-500 shrink-0">{label}</dt>
    <dd class="truncate" title={value}>{value}</dd>
  </div>
{/snippet}

<WizardShell
  title={m.mail_import_title()}
  subtitle={m.mail_import_subtitle()}
  {steps}
  {step}
  oncancel={running ? undefined : close}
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
    {#if contents && mailFolders.length === 0}
      {@render notice('warning', m.mail_import_no_mail(), 'warning')}
    {/if}
    {@render notice('lock', m.mail_import_file_untouched())}
  {:else if step === 1}
    <p class="text-sm text-surface-500 mb-4">{m.mail_import_contents_explainer()}</p>
    <div class="flex items-center justify-between mb-2 text-xs text-surface-500">
      <span>
        {m.mail_import_selected({ folders: count(chosen.size), mails: count(chosenMails) })}
      </span>
      <button type="button" class="text-primary-600 dark:text-primary-300 hover:underline" onclick={toggleAll}>
        {chosen.size === mailFolders.length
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
          {#if folder.kind === 'mail'}
            <input
              type="checkbox"
              class="checkbox"
              checked={chosen.has(folder.id)}
              onchange={(e) => toggle(folder.id, e.currentTarget.checked)}
            />
          {:else}
            <span class="w-4"></span>
          {/if}
          <Icon name="files" size={16} />
          <span class="flex-1 truncate">{folder.name}</span>
          {#if folder.kind === 'mail'}
            <span class="text-xs text-surface-500 tabular-nums">{count(folder.itemCount)}</span>
          {/if}
        </label>
      {/each}
    </div>
    {#if otherFolders.length > 0}
      {@render notice('info', m.mail_import_other_folders({ folders: count(otherFolders.length) }))}
    {/if}
    {#if contents && contents.unreadableFolders > 0}
      {@render notice(
        'warning',
        m.mail_import_unreadable_folders({ folders: count(contents.unreadableFolders) }),
        'warning',
      )}
    {/if}
  {:else if step === 2}
    <p class="text-sm text-surface-500 mb-4">{m.mail_import_destination_explainer()}</p>
    <div class="space-y-2 mb-4">
      {#each destinations as option (option.value)}
        {@const disabled = option.value !== 'archive' && accounts.length === 0}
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
      {@render notice('info', m.mail_import_no_accounts())}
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
    <dl class="mb-4 p-3 rounded-lg bg-surface-200/50 dark:bg-surface-700/40 text-sm">
      {@render fact(m.mail_import_summary_file(), path.split(/[\\/]/).pop() ?? path)}
      {@render fact(m.mail_import_summary_folders(), count(chosen.size))}
      {@render fact(m.mail_import_summary_mails(), count(chosenMails))}
    </dl>
    {#if toArchive}
      {@render notice('info', m.mail_import_space_hint())}
    {/if}
    {#if toAccount}
      {@render notice('info', m.mail_import_upload_hint())}
    {/if}
  {:else if !report}
    <p class="text-sm text-surface-500 mb-4">{m.mail_import_copy_explainer()}</p>
    <div class="mb-4">
      <div class="h-1.5 rounded-full bg-surface-200 dark:bg-surface-700 overflow-hidden">
        <div
          class="h-full rounded-full bg-primary-500 transition-[width] duration-300 ease-out"
          style="width: {percent}%"
        ></div>
      </div>
      <div class="flex justify-between gap-4 text-xs text-surface-500 mt-1 tabular-nums">
        <span class="truncate">
          {#if progress}
            {progress.stage === 'upload'
              ? m.mail_import_stage_upload({ folder: progress.folder })
              : m.mail_import_stage_read({ folder: progress.folder })}
          {/if}
        </span>
        {#if progress}
          <span class="shrink-0">
            {m.mail_import_progress({ done: count(progress.done), total: count(progress.total) })}
          </span>
        {/if}
      </div>
    </div>
  {:else}
    {#if report.archive}
      {@render done(m.mail_import_done({ mails: count(report.imported) }))}
    {/if}
    {#if report.upload}
      {@const upload = report.upload}
      {#if upload.complete}
        {@render done(m.mail_import_uploaded({ mails: count(upload.uploaded) }))}
      {:else}
        {@render notice(
          'warning',
          cancelling
            ? m.mail_import_upload_stopped({ mails: count(upload.uploaded) })
            : m.mail_import_upload_failed({
                mails: count(upload.uploaded),
                error: upload.error ?? '',
              }),
          'warning',
        )}
      {/if}
      {#if upload.alreadyThere > 0}
        {@render notice(
          'info',
          m.mail_import_already_there({ mails: count(upload.alreadyThere) }),
        )}
      {/if}
      {#if upload.complete && upload.refused > 0}
        {@render notice(
          'warning',
          m.mail_import_refused({ mails: count(upload.refused), error: upload.error ?? '' }),
          'warning',
        )}
      {/if}
    {/if}
    {#if report.failed > 0}
      {@render notice('warning', m.mail_import_done_failed({ items: count(report.failed) }), 'warning')}
    {/if}
    {#if report.skipped > 0}
      {@render notice('info', m.mail_import_done_skipped({ items: count(report.skipped) }))}
    {/if}
    {#if report.missingAttachments > 0}
      {@render notice(
        'info',
        m.mail_import_done_missing_attachments({ items: count(report.missingAttachments) }),
      )}
    {/if}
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
        disabled={!canContinue}
        onclick={next}
      >
        <Icon name="download" size={14} />
        {m.mail_import_start()}
      </button>
    {:else if !report}
      <button
        class="btn preset-outlined-surface-500 flex items-center gap-1"
        disabled={cancelling}
        onclick={cancelImport}
      >
        <Icon name={cancelling ? 'loading' : 'close'} size={14} />
        {m.mail_import_cancel()}
      </button>
    {:else}
      <button class="btn preset-filled-primary-500 flex items-center gap-1" onclick={close}>
        <Icon name={report.archive ? 'archive' : 'email-envelope'} size={14} />
        {report.archive ? m.mail_import_open_archive() : m.mail_import_open_account()}
      </button>
    {/if}
  </div>
</WizardShell>
