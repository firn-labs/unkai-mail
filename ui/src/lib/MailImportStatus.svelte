<script lang="ts">
  /**
   * MailImportStatus — how far one mail import is, or how it went
   * (#658).  The wizard's last step and `MailImportsDialog` show it.
   */

  import type { ImportUploadReport, MailImportJob } from './api'
  import Icon from './Icon.svelte'
  import { canResume, mailImportsStore, percentDone } from './mailImportsStore.svelte'
  import Notice from './Notice.svelte'
  import { m } from '../paraglide/messages'

  let { job }: { job: MailImportJob } = $props()

  const percent = $derived(percentDone(job))
  const count = (n: number) => n.toLocaleString()
</script>

<!-- Anything but mail; `what` is the plural. -->
{#snippet added(upload: ImportUploadReport, what: string)}
  {#if upload.complete}
    <Notice tone="success" text={m.mail_import_added({ what, items: count(upload.uploaded) })} />
  {:else}
    <Notice
      tone="warning"
      text={job.cancelled
        ? m.mail_import_add_stopped({ what, items: count(upload.uploaded) })
        : m.mail_import_add_failed({
            what,
            items: count(upload.uploaded),
            error: upload.error ?? '',
          })}
    />
  {/if}
  {#if upload.alreadyThere > 0}
    <Notice text={m.mail_import_add_duplicates({ what, items: count(upload.alreadyThere) })} />
  {/if}
  {#if upload.complete && upload.refused > 0}
    <Notice
      tone="warning"
      text={m.mail_import_add_refused({
        what,
        items: count(upload.refused),
        error: upload.error ?? '',
      })}
    />
  {/if}
{/snippet}

{#if job.state === 'waiting'}
  <Notice icon="time" text={m.mail_import_waiting()} />
{:else if job.state === 'running'}
  {const progress = $derived(job.progress)}
  <div class="mb-4">
    <div class="h-1.5 rounded-full bg-surface-200 dark:bg-surface-700 overflow-hidden">
      <div
        class="h-full rounded-full bg-primary-500 transition-[width] duration-300 ease-out"
        style="width: {percent}%"
      ></div>
    </div>
    <div class="flex justify-between gap-4 text-xs text-surface-500 mt-1 tabular-nums">
      <span class="truncate">
        {#if progress.stage === 'contacts'}
          {m.mail_import_stage_contacts()}
        {:else if progress.stage === 'events'}
          {m.mail_import_stage_events()}
        {:else if progress.stage === 'tasks'}
          {m.mail_import_stage_tasks()}
        {:else if progress.stage === 'notes'}
          {m.mail_import_stage_notes()}
        {:else if progress.folder}
          {progress.stage === 'upload'
            ? m.mail_import_stage_upload({ folder: progress.folder })
            : m.mail_import_stage_read({ folder: progress.folder })}
        {/if}
      </span>
      {#if progress.total > 0}
        <span class="shrink-0">
          {m.mail_import_progress({ done: count(progress.done), total: count(progress.total) })}
        </span>
      {/if}
    </div>
  </div>
{:else if job.state === 'failed'}
  <Notice tone="warning" text={job.error || m.mail_import_failed()} />
{:else}
  {const report = $derived(job.report)}
  {#if report.archive}
    <Notice tone="success" text={m.mail_import_done({ mails: count(report.imported) })} />
  {/if}
  {#if report.contacts}
    {@render added(report.contacts, m.mail_import_contacts())}
  {/if}
  {#if report.events}
    {@render added(report.events, m.mail_import_events())}
  {/if}
  {#if report.tasks}
    {@render added(report.tasks, m.mail_import_tasks())}
  {/if}
  {#if report.notes}
    {@render added(report.notes, m.mail_import_notes())}
  {/if}
  {#if report.upload}
    {const upload = $derived(report.upload)}
    {#if upload.complete}
      <Notice tone="success" text={m.mail_import_uploaded({ mails: count(upload.uploaded) })} />
    {:else}
      <Notice
        tone="warning"
        text={job.cancelled
          ? m.mail_import_upload_stopped({ mails: count(upload.uploaded) })
          : m.mail_import_upload_failed({
              mails: count(upload.uploaded),
              error: upload.error ?? '',
            })}
      />
    {/if}
    {#if upload.alreadyThere > 0}
      <Notice text={m.mail_import_already_there({ mails: count(upload.alreadyThere) })} />
    {/if}
    {#if upload.complete && upload.refused > 0}
      <Notice tone="warning" text={m.mail_import_refused({ mails: count(upload.refused), error: upload.error ?? '' })} />
    {/if}
  {/if}
  {#if canResume(job)}
    <button
      type="button"
      class="btn btn-sm preset-tonal-surface inline-flex items-center justify-center gap-1.5 mb-4"
      onclick={() => void mailImportsStore.resume(job.importId)}
    >
      <Icon name="sync" size={14} />
      {m.mail_import_resume()}
    </button>
  {/if}
  {#if report.failed > 0}
    <Notice tone="warning" text={m.mail_import_done_failed({ items: count(report.failed) })} />
  {/if}
  {#if report.skipped > 0}
    <Notice text={m.mail_import_done_skipped({ items: count(report.skipped) })} />
  {/if}
  {#if report.missingAttachments > 0}
    <Notice text={m.mail_import_done_missing_attachments({ items: count(report.missingAttachments) })} />
  {/if}
{/if}
