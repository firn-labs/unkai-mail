<script lang="ts">
  /**
   * MailImportsList — every mail import of this profile with its
   * progress or result and what can be done about it (#658).  Shown by
   * `MailImportsDialog` and in the settings.
   */

  import type { MailImportJob } from './api'
  import { importTarget } from './archives'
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

{#each mailImportsStore.list as job (job.importId)}
  <div class="uk-sr">
    <div class="uk-tx gap-2!">
      <p class="uk-el" title={job.fileName}>{job.fileName}</p>
      <MailImportStatus {job} />
    </div>
    <div class="uk-r flex-none">
      {#if !hasEnded(job)}
        <button type="button" class="uk-btn sml q" disabled={job.cancelled} onclick={() => mailImportsStore.cancel(job.importId)}>
          {m.mail_import_cancel()}
        </button>
      {:else}
        <button type="button" class="uk-btn sml q" onclick={() => void dismiss(job)}>{m.mail_import_dismiss()}</button>
        {#if job.state === 'done' && (job.report.archive || job.accountId)}
          <button type="button" class="uk-btn sml" onclick={() => open(job)}>
            {job.report.archive ? m.mail_import_open_archive() : m.mail_import_open_account()}
          </button>
        {/if}
      {/if}
    </div>
  </div>
{/each}
