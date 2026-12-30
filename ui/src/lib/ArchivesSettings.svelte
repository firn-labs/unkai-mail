<script lang="ts">
  /**
   * ArchivesSettings — Settings → Imports & Archives (#658): bring in
   * mail from a file, follow the imports, rename and remove archives.
   */

  import * as api from './api'
  import type { Account } from './api'
  import { archivesStore } from './archivesStore.svelte'
  import { formatError } from './errors'
  import SettingRow from './SettingRow.svelte'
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

{#if mailImportsStore.list.length > 0}
  <section>
    <h2>{m.mail_imports_title()}</h2>
    <MailImportsList {onopen} />
    <p class="uk-hint pt-2">{m.settings_archives_running_hint()}</p>
  </section>
{/if}

<section>
  <h2>{m.settings_archives_new_title()}</h2>
  <SettingRow label={m.settings_archives_import_label()} hint={m.settings_archives_import_hint()}>
    <button class="uk-btn sml" onclick={onadd}>{m.settings_archives_import_button()}</button>
  </SettingRow>
</section>

<section>
  <h2>{m.archives_title()}</h2>
  {#if error || archivesStore.error}
    <div class="uk-note err my-2" role="alert"><span class="uk-tx">{error || archivesStore.error}</span></div>
  {/if}
  {#each archivesStore.list as archive (archive.id)}
    {#if renaming?.id === archive.id}
      <div class="uk-sr">
        <!-- svelte-ignore a11y_autofocus -->
        <input
          type="text"
          class="uk-fld"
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
      </div>
    {:else}
      <SettingRow label={archive.display_name} hint={m.archives_row_hint()}>
        <button
          class="uk-btn sml"
          disabled={busy}
          title={m.archives_rename()}
          onclick={() => (renaming = { id: archive.id, value: archive.display_name })}
        >
          {m.settings_rename()}
        </button>
        <button class="uk-btn sml dng" disabled={busy} title={m.archives_remove()} onclick={() => remove(archive)}>
          {m.settings_remove()}
        </button>
      </SettingRow>
    {/if}
  {:else}
    <p class="uk-hint pt-1">{m.archives_empty()}</p>
  {/each}
</section>
