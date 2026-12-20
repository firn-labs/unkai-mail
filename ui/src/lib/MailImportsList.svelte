<script lang="ts">
  /**
   * MailImportsList — every mail import of this profile with its
   * progress or result and what can be done about it (#658).  Shown by
   * `MailImportsDialog` and in Settings → Imports & Archives.
   */

  import type { MailImportJob } from './api'
  import { importTarget } from './archives'
  import Icon from './Icon.svelte'
  import { hasEnded, mailImportsStore } from './mailImportsStore.svelte'
  import MailImportStatus from './MailImportStatus.svelte'
  import { m } from '../paraglide/messages'

  interface Props {
    /** The user wants to see the imported mail. */
    onopen: (target: { archiveId?: string; accountId?: string }) => void
    /** The last import was dismissed. */
    onempty?: () => void
  }
  let { onopen, onempty }: Props = $props()

  function open(job: MailImportJob) {
    const target = importTarget(job)
    void mailImportsStore.seen(job)
    onopen(target)
  }
  async function dismiss(job: MailImportJob) {
    await mailImportsStore.dismiss(job.importId)
    if (mailImportsStore.list.length === 0) onempty?.()
  }
</script>

{#each mailImportsStore.list as job, i (job.importId)}
  {#if i > 0}
    <div class="my-4 h-px bg-surface-300 dark:bg-surface-600" aria-hidden="true"></div>
  {/if}
  <p class="text-sm font-medium truncate mb-2" title={job.fileName}>{job.fileName}</p>
  <MailImportStatus {job} />
  <div class="flex justify-end gap-2">
    {#if !hasEnded(job)}
      <button
        type="button"
        class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center gap-1.5"
        disabled={job.cancelled}
        onclick={() => mailImportsStore.cancel(job.importId)}
      >
        <Icon name={job.cancelled ? 'loading' : 'close'} size={14} />
        {m.mail_import_cancel()}
      </button>
    {:else}
      <button
        type="button"
        class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center gap-1.5"
        onclick={() => void dismiss(job)}
      >
        <Icon name="success" size={14} />
        {m.mail_import_dismiss()}
      </button>
      {#if job.state === 'done' && (job.report.archive || job.accountId)}
        <button
          type="button"
          class="btn btn-sm preset-filled-primary-500 inline-flex items-center justify-center gap-1.5"
          onclick={() => open(job)}
        >
          <Icon name={job.report.archive ? 'archive' : 'email-envelope'} size={14} />
          {job.report.archive ? m.mail_import_open_archive() : m.mail_import_open_account()}
        </button>
      {/if}
    {/if}
  </div>
{/each}
