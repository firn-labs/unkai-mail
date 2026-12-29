<script lang="ts">
  /**
   * MoveFolderPicker — modal that lists every folder for an account
   * (#89).  Used by both the "Move" toolbar button in MailView and
   * the "Move to folder…" right-click entry in MailList.  Visual
   * style mirrors the Sidebar's folder list so the user reaches for
   * the same icon they'd reach for in the tree.
   *
   * The picker is intentionally read-only — it doesn't trigger the
   * IMAP MOVE itself.  `onpicked(folderName)` hands the selection
   * back to the caller, which already has the source `{accountId,
   * folder, uid}` context to fire the `move_message` command.
   * Keeping the I/O on the caller side avoids prop drilling and
   * makes this component reusable.
   */

  import * as api from './api'
  import { formatError } from './errors'
  import { canHoldMail } from './folderTree'
  import { folderGlyph, folderRoles, roleRank } from './folderRole'
  import Icon from './Icon.svelte'
  import { m } from '../paraglide/messages'

  interface Folder {
    name: string
    delimiter: string | null
    attributes: string[]
    unread_count: number | null
  }

  interface FolderIconRule {
    keyword: string
    icon: string
  }

  interface Account {
    id: string
    folder_icons?: FolderIconRule[]
    folder_icon_overrides?: Record<string, string>
  }

  let {
    accountId,
    currentFolder,
    accounts = [],
    onpicked,
    onclose,
  }: {
    accountId: string
    /** The mail's current folder.  Disabled in the list (move-to-self
     *  is a noop) and labelled so the user knows why. */
    currentFolder: string
    /** Optional accounts list — the picker uses it to resolve
     *  per-folder icon overrides + keyword rules.  Same shape as
     *  Sidebar's `accounts` prop.  Falls back to a generic 📁 when
     *  nothing matches. */
    accounts?: Account[]
    onpicked: (folderName: string) => void
    onclose: () => void
  } = $props()

  let folders = $state<Folder[]>([])
  let loading = $state(true)
  let error = $state('')

  $effect(() => {
    void (async () => {
      loading = true
      error = ''
      try {
        folders = await api.mail.getCachedFolders({ accountId })
      } catch (e) {
        error = formatError(e) || m.folders_load_failed()
      } finally {
        loading = false
      }
    })()
  })

  const roles = $derived(folderRoles(folders))
  const account = $derived(accounts.find((a) => a.id === accountId))

  function displayName(f: Folder): string {
    if (f.name.toUpperCase() === 'INBOX') return m.folder_name_inbox()
    const delim = f.delimiter ?? '/'
    const parts = f.name.split(delim)
    return parts[parts.length - 1] || f.name
  }

  /** Indent depth — counts the path delimiters so subfolders nest
   *  visually under their parent.  E.g. `INBOX/Work/Reports` lands
   *  at depth 2.  Cheaper than building a real tree and good enough
   *  to read the hierarchy at a glance. */
  function depth(f: Folder): number {
    const delim = f.delimiter ?? '/'
    return Math.max(0, f.name.split(delim).length - 1)
  }

  // Folders with a role first, like in the sidebar, then the user's own.
  let sortedFolders = $derived.by(() => {
    const rank = (f: Folder) => {
      const role = roles.get(f.name)
      return role ? roleRank(role) : Infinity
    }
    return [...folders].sort((a, b) =>
      rank(a) === rank(b) ? a.name.localeCompare(b.name) : rank(a) - rank(b),
    )
  })

  let filterText = $state('')
  let visibleFolders = $derived.by(() => {
    const q = filterText.trim().toLowerCase()
    if (!q) return sortedFolders
    return sortedFolders.filter((f) => f.name.toLowerCase().includes(q))
  })

  function onPickFolder(name: string) {
    if (name === currentFolder) return
    onpicked(name)
    onclose()
  }
</script>

<!-- svelte-ignore a11y_click_events_have_key_events a11y_no_static_element_interactions -->
<div
  class="fixed inset-0 z-50 flex items-center justify-center bg-black/50"
  role="dialog"
  aria-modal="true"
  aria-label={m.move_folder_picker_label()}
  tabindex="-1"
  onclick={(e) => {
    if (e.target === e.currentTarget) onclose()
  }}
>
  <div class="glass-float rounded-2xl flex flex-col w-[420px] max-w-[90vw] max-h-[80vh]">
    <header class="px-5 py-3 border-b border-surface-200 dark:border-surface-700 flex items-center justify-between">
      <h2 class="text-base font-semibold">{m.move_folder_picker_title()}</h2>
      <button
        class="text-surface-500 hover:text-surface-900 dark:hover:text-surface-100"
        onclick={onclose}
        aria-label={m.move_folder_picker_close()}
      ><Icon name="close" size={18} /></button>
    </header>

    <div class="px-3 py-2 border-b border-surface-200 dark:border-surface-700">
      <input
        type="text"
        class="input w-full text-sm px-2 py-1 rounded-lg"
        placeholder={m.move_folder_picker_filter()}
        bind:value={filterText}
      />
    </div>

    <div class="flex-1 overflow-y-auto px-2 py-2">
      {#if loading}
        <p class="px-3 py-2 text-xs text-surface-500">{m.folders_loading()}</p>
      {:else if error}
        <p class="px-3 py-2 text-sm text-error-500">{error}</p>
      {:else if visibleFolders.length === 0}
        <p class="px-3 py-2 text-xs text-surface-500">
          {filterText ? m.move_folder_picker_no_match() : m.folders_empty()}
        </p>
      {:else}
        {#each visibleFolders as f (f.name)}
          {const isCurrent = $derived(f.name === currentFolder)}
          {const usable = $derived(canHoldMail(f))}
          {const glyph = $derived(folderGlyph(f.name, roles.get(f.name), account))}
          <button
            class="w-full flex items-center gap-2 px-3 py-2 rounded-lg text-sm text-left transition-colors disabled:text-surface-400 disabled:cursor-not-allowed
              {isCurrent
                ? 'bg-surface-200/50 dark:bg-surface-700/50'
                : usable
                  ? 'hover:bg-primary-500/10'
                  : ''}"
            style:padding-left={`${0.75 + depth(f) * 1.25}rem`}
            disabled={isCurrent || !usable}
            onclick={() => onPickFolder(f.name)}
            title={isCurrent
              ? m.move_folder_picker_already_here()
              : usable
                ? m.move_folder_picker_move_to({ folder: displayName(f) })
                : m.folder_only_subfolders()}
          >
            {#if glyph.kind === 'icon'}
              <Icon name={glyph.name} size={16} />
            {:else}
              <span>{glyph.value}</span>
            {/if}
            <span class="flex-1 truncate">{displayName(f)}</span>
            {#if isCurrent}
              <span class="text-[10px] text-surface-500 uppercase tracking-wider">{m.move_folder_picker_current()}</span>
            {/if}
          </button>
        {/each}
      {/if}
    </div>
  </div>
</div>
