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
  <div class="uk-col flex-none gap-2 px-5 py-3 shadow-[inset_0_1px_0_var(--uk-line)]">
    {#each downloads.rows as [path, status] (path)}
      <div class="uk-sm uk-r">
        <span
          class={[
            'grid w-4 flex-none place-items-center',
            status.kind === 'done' ? 'text-ok' : status.kind === 'failed' ? 'text-err' : 'uk-m',
          ]}
        >
          {#if status.kind === 'done'}<Icon name="success" size={16} />
          {:else if status.kind === 'failed'}<Icon name="error" size={16} />
          {:else if status.kind === 'downloading'}<Icon name="loading" size={16} />
          {:else}<Icon name="time" size={16} />{/if}
        </span>
        <span class="uk-el w-[40%] flex-none">{basename(path)}</span>
        <!-- The backend returns a file in one piece, so there is no
             percentage to show. -->
        <span class="relative h-1.5 flex-1 overflow-hidden rounded-full bg-(--uk-raised)">
          {#if status.kind === 'downloading'}
            <span class="nc-indeterminate absolute inset-y-0 left-0 w-1/3 rounded-full bg-(--uk-acc)"></span>
          {:else if status.kind === 'done'}
            <span class="absolute inset-0 bg-(--uk-ok)"></span>
          {:else if status.kind === 'failed'}
            <span class="absolute inset-0 bg-(--uk-err)"></span>
          {/if}
        </span>
        <span class={['uk-el max-w-[220px] flex-none', status.kind === 'failed' ? 'text-err' : 'uk-m']} title={status.kind === 'failed' ? status.message : undefined}>
          {#if status.kind === 'failed'}{status.message}
          {:else if status.kind === 'done'}{m.nextcloud_file_picker_done()}
          {:else if status.kind === 'downloading'}{m.files_view_send_attachment_downloading()}
          {:else}{m.nextcloud_file_picker_queued()}{/if}
        </span>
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
