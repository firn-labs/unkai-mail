<script lang="ts">
  /**
   * ArchivesSettings — Settings → Imports & Archives (#658): bring in
   * mail from a file, follow the imports, rename and remove archives.
   */

  import * as api from './api'
  import type { Account } from './api'
  import { archivesStore } from './archivesStore.svelte'
  import { formatError } from './errors'
  import Icon from './Icon.svelte'
  import { mailImportsStore } from './mailImportsStore.svelte'
  import MailImportsList from './MailImportsList.svelte'
  import { m } from '../paraglide/messages'

  interface Props {
    /** Open the import wizard. */
    onadd: () => void
    /** Show the mail an import brought in. */
    onopen: (target: { archiveId?: string; accountId?: string }) => void
    /** An archive was renamed or removed. */
    onchanged: () => void | Promise<void>
  }
  let { onadd, onopen, onchanged }: Props = $props()

  let renaming = $state<{ id: string; value: string } | null>(null)
  let busy = $state(false)
  let error = $state('')

  async function change(action: () => Promise<void>) {
    if (busy) return
    busy = true
    error = ''
    try {
      await action()
      await onchanged()
      renaming = null
    } catch (e) {
      error = formatError(e)
    } finally {
      busy = false
    }
  }

  function commitRename() {
    if (!renaming) return
    const { id, value } = renaming
    const name = value.trim()
    const current = archivesStore.list.find((a) => a.id === id)?.display_name
    if (!name || name === current) {
      renaming = null
      return
    }
    void change(() => api.archives.renameArchive({ accountId: id, name }))
  }

  function remove(archive: Account) {
    if (!confirm(m.archives_remove_confirm({ name: archive.display_name }))) return
    void change(() => api.archives.removeArchive({ accountId: archive.id }))
  }
</script>

<section class="space-y-6">
  <header>
    <h2 class="text-xl font-semibold">{m.settings_archives_title()}</h2>
    <p class="text-sm text-surface-500 mt-1 max-w-xl">{m.settings_archives_intro()}</p>
  </header>

  <div class="rounded-lg border border-surface-200 dark:border-surface-700 p-4">
    <div class="flex items-center gap-3">
      <div class="flex-1 min-w-0">
        <h3 class="font-medium leading-tight">{m.mail_import_title()}</h3>
        <p class="text-sm text-surface-500 mt-0.5">{m.settings_archives_import_hint()}</p>
      </div>
      <button
        class="btn btn-sm preset-filled-primary-500 inline-flex items-center gap-1.5 shrink-0"
        onclick={onadd}
      >
        <Icon name="import-mail" size={14} />
        <span>{m.settings_archives_import_button()}</span>
      </button>
    </div>
    {#if mailImportsStore.list.length > 0}
      <div class="mt-4 pt-4 border-t border-surface-200 dark:border-surface-700">
        <MailImportsList {onopen} />
      </div>
    {/if}
  </div>

  <div class="rounded-lg border border-surface-200 dark:border-surface-700 p-4">
    <h3 class="font-medium leading-tight">{m.archives_title()}</h3>
    <p class="text-sm text-surface-500 mt-0.5 mb-3">{m.archives_explainer()}</p>

    {#if error || archivesStore.error}
      <p class="text-sm text-error-500 mb-3 wrap-break-word">{error || archivesStore.error}</p>
    {/if}

    {#if archivesStore.list.length === 0}
      <p class="text-sm text-surface-500">{m.archives_empty()}</p>
    {:else}
      <div class="space-y-0.5">
        {#each archivesStore.list as archive (archive.id)}
          <div class="flex items-center gap-3 py-2">
            <Icon name="archive" size={16} />
            {#if renaming?.id === archive.id}
              <!-- svelte-ignore a11y_autofocus -->
              <input
                type="text"
                class="input flex-1 text-sm px-2 py-1 rounded-lg"
                bind:value={renaming.value}
                disabled={busy}
                autofocus
                aria-label={m.archives_rename()}
                onkeydown={(e) => {
                  if (e.key === 'Enter') commitRename()
                  else if (e.key === 'Escape') renaming = null
                }}
                onblur={commitRename}
              />
            {:else}
              <span class="flex-1 text-sm truncate">{archive.display_name}</span>
              <button
                class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center"
                disabled={busy}
                onclick={() => (renaming = { id: archive.id, value: archive.display_name })}
                title={m.archives_rename()}
                aria-label={m.archives_rename()}
              >
                <Icon name="compose" size={14} />
              </button>
              <button
                class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center hover:bg-error-500/15 hover:text-error-500 hover:border-error-500/40"
                disabled={busy}
                onclick={() => remove(archive)}
                title={m.archives_remove()}
                aria-label={m.archives_remove()}
              >
                <Icon name="trash" size={14} />
              </button>
            {/if}
          </div>
        {/each}
      </div>
    {/if}
  </div>
</section>
