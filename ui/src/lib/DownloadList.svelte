<script lang="ts">
  /** How far each file of a `NextcloudDownloads` is (#160). */
  import Icon from './Icon.svelte'
  import { basename } from './names'
  import type { NextcloudDownloads } from './nextcloudDownloads.svelte'
  import { m } from '../paraglide/messages'

  let { downloads }: { downloads: NextcloudDownloads } = $props()
</script>

{#if downloads.visible}
  <!-- No scrollbar: it grows, so that every file stays visible. -->
  <div class="px-5 py-2 border-t border-surface-200 dark:border-surface-700 space-y-1.5">
    {#each downloads.rows as [path, status] (path)}
      <div class="text-xs">
        <div class="flex items-center gap-2">
          <span class="shrink-0 w-4 h-4 flex items-center justify-center">
            {#if status.kind === 'pending'}
              <span class="w-2 h-2 rounded-full bg-surface-400"></span>
            {:else if status.kind === 'downloading'}
              <span class="text-primary-500"><Icon name="loading" size={14} /></span>
            {:else if status.kind === 'done'}
              <span class="text-success-500"><Icon name="success" size={14} /></span>
            {:else}
              <span class="text-error-500"><Icon name="error" size={14} /></span>
            {/if}
          </span>
          <span class="flex-1 truncate text-surface-700 dark:text-surface-300">{basename(path)}</span>
          {#if status.kind === 'failed'}
            <span class="shrink-0 text-error-500 truncate max-w-[180px]" title={status.message}>{status.message}</span>
          {:else if status.kind === 'done'}
            <span class="shrink-0 text-success-500">{m.nextcloud_file_picker_done()}</span>
          {:else if status.kind === 'downloading'}
            <span class="shrink-0 text-primary-500">{m.files_view_send_attachment_downloading()}</span>
          {:else}
            <span class="shrink-0 text-surface-500">{m.nextcloud_file_picker_queued()}</span>
          {/if}
        </div>
        <!-- The backend returns a file in one piece, so there is no
             percentage to show. -->
        <div class="mt-1 ml-6 h-1 rounded-full overflow-hidden bg-surface-200 dark:bg-surface-700 relative">
          {#if status.kind === 'downloading'}
            <span class="nc-indeterminate absolute inset-y-0 left-0 w-1/3 bg-primary-500 rounded-full"></span>
          {:else if status.kind === 'done'}
            <span class="absolute inset-0 bg-success-500"></span>
          {:else if status.kind === 'failed'}
            <span class="absolute inset-0 bg-error-500"></span>
          {/if}
        </div>
      </div>
    {/each}
  </div>
{/if}

<style>
  /* `transform` and not `left`: it keeps moving while the main thread is
     busy with the bytes of a finished file. */
  @keyframes nc-indeterminate {
    0% { transform: translateX(-100%); }
    100% { transform: translateX(400%); }
  }
  .nc-indeterminate {
    animation: nc-indeterminate 1.2s linear infinite;
    will-change: transform;
  }
</style>
