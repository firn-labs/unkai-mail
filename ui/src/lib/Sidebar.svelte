<script lang="ts">
  /**
   * Sidebar — the mail side of the window: "Compose" and one tree with all
   * accounts, their folders and the local archives.
   *
   * With more than one account the first entry is "All accounts" with the
   * unified views.  Which trees are open is remembered per profile; the
   * one with the open folder is never closed by itself.
   */

  import { untrack } from 'svelte'
  import type { UnlistenFn } from '@tauri-apps/api/event'
  import * as api from './api'
  import type { Account } from './api'
  import { clampToViewport, cursorAnchor } from './coords'
  import FolderTree from './FolderTree.svelte'
  import Icon, { type IconName } from './Icon.svelte'
  import type { MessageRef } from './messageRef'
  import { profileScopedKey } from './profileLocalStorage'
  import { resizableSidebar } from './resizableSidebar'
  import {
    UNIFIED_ARCHIVE_FOLDER,
    UNIFIED_DRAFTS_FOLDER,
    UNIFIED_JUNK_FOLDER,
    UNIFIED_SENT_FOLDER,
    UNIFIED_TRASH_FOLDER,
  } from './unifiedFolders'
  import { m } from '../paraglide/messages'

  interface Props {
    accounts: Account[]
    /** Local mail archives (#658), below the accounts. */
    archives: Account[]
    /** The account or archive on screen. */
    accountId: string
    selectedFolder: string
    refreshToken: number
    /** One of the views over all accounts is on screen. */
    unified: boolean
    /** Queued mails per account (#276).  An account without any has no
     *  Outbox. */
    outboxCounts: Record<string, number>
    /** Mail is being fetched. */
    refreshing: boolean
    /** `'__all__'` stands for all accounts. */
    onselectaccount: (id: string) => void
    onselectarchive: (id: string) => void
    onaddarchive: () => void
    onmanagearchives: () => void
    /** A folder of the open account. */
    onselectfolder: (name: string) => void
    /** A folder of any other one. */
    onselectaccountfolder: (accountId: string, name: string) => void
    oncompose: () => void
    onaccountschanged: () => void
    onmessagemoved: (moved: MessageRef) => void
    onmovesfailed: () => void
    onfolderbulkchanged: (folderName: string, kind: 'cleared' | 'allread') => void
  }
  let {
    accounts,
    archives,
    accountId,
    selectedFolder,
    refreshToken,
    unified,
    outboxCounts,
    refreshing,
    onselectaccount,
    onselectarchive,
    onaddarchive,
    onmanagearchives,
    onselectfolder,
    onselectaccountfolder,
    oncompose,
    onaccountschanged,
    onmessagemoved,
    onmovesfailed,
    onfolderbulkchanged,
  }: Props = $props()

  /** In the order the user gave them (#115). */
  const sortedAccounts = $derived(
    [...accounts].sort(
      (a, b) => (a.sort_order ?? 0) - (b.sort_order ?? 0) || a.id.localeCompare(b.id),
    ),
  )

  // ── Which trees are open ────────────────────────────────────
  const ALL = '__all__'
  const ARCHIVES = '__archives__'

  function savedOpen(): string[] {
    const key = profileScopedKey('mail.openTrees')
    try {
      const saved = JSON.parse((key && localStorage.getItem(key)) || '[]')
      return Array.isArray(saved) ? saved : []
    } catch {
      return []
    }
  }
  let openTrees = $state(new Set<string>(savedOpen()))

  function setOpen(id: string, open: boolean) {
    const next = new Set(openTrees)
    if (open) next.add(id)
    else next.delete(id)
    openTrees = next
    const key = profileScopedKey('mail.openTrees')
    try {
      if (key) localStorage.setItem(key, JSON.stringify([...next]))
    } catch {
      // Without storage the trees start closed next time.
    }
  }

  // Whatever is on screen is visible in the tree.
  $effect(() => {
    const ids = unified ? [ALL] : archives.some((a) => a.id === accountId) ? [ARCHIVES, accountId] : [accountId]
    untrack(() => {
      for (const id of ids) if (!openTrees.has(id)) setOpen(id, true)
    })
  })

  // ── Unread mail ─────────────────────────────────────────────
  let unreadByAccount = $state<Record<string, number>>({})
  $effect(() => {
    void api.mail
      .getUnreadCountsByAccount()
      .then((counts) => (unreadByAccount = counts))
      .catch((e) => console.warn('get_unread_counts_by_account failed', e))
    let unlisten: UnlistenFn | null = null
    void api
      .onAppEvent('unread-count-by-account-updated', (e) => (unreadByAccount = e.payload ?? {}))
      .then((fn) => (unlisten = fn))
    return () => unlisten?.()
  })
  const totalUnread = $derived(Object.values(unreadByAccount).reduce((a, b) => a + b, 0))
  const totalQueued = $derived(Object.values(outboxCounts).reduce((a, b) => a + b, 0))

  // ── The views over all accounts (#322) ──────────────────────
  // Same order as the folders of one account.
  const unifiedViews = $derived<{ folder: string; label: string; icon: IconName; count?: number }[]>([
    { folder: 'INBOX', label: m.sidebar_unified_inbox_label(), icon: 'inbox', count: totalUnread },
    ...(totalQueued > 0
      ? [{ folder: 'Outbox', label: m.sidebar_unified_outbox_label(), icon: 'time' as const, count: totalQueued }]
      : []),
    { folder: UNIFIED_DRAFTS_FOLDER, label: m.sidebar_unified_drafts_label(), icon: 'drafts' },
    { folder: UNIFIED_SENT_FOLDER, label: m.sidebar_unified_sent_label(), icon: 'sent' },
    { folder: UNIFIED_ARCHIVE_FOLDER, label: m.sidebar_unified_archive_label(), icon: 'archive' },
    { folder: UNIFIED_JUNK_FOLDER, label: m.sidebar_unified_junk_label(), icon: 'spam' },
    { folder: UNIFIED_TRASH_FOLDER, label: m.sidebar_unified_trash_label(), icon: 'trash' },
  ])
  function selectUnified(folder: string) {
    if (!unified) onselectaccount(ALL)
    onselectfolder(folder)
  }

  function selectIn(id: string, folder: string) {
    if (!unified && id === accountId) onselectfolder(folder)
    else onselectaccountfolder(id, folder)
  }

  // ── Archive menu (#658) ─────────────────────────────────────
  let archiveMenu = $state<{ x: number; y: number } | null>(null)
  $effect(() => {
    if (!archiveMenu) return
    const close = () => (archiveMenu = null)
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && close()
    document.addEventListener('mousedown', close)
    document.addEventListener('keydown', onKey)
    return () => {
      document.removeEventListener('mousedown', close)
      document.removeEventListener('keydown', onKey)
    }
  })
  function openArchiveMenu(e: MouseEvent) {
    e.preventDefault()
    archiveMenu = clampToViewport(cursorAnchor(e), 236, 90)
  }
</script>

{#snippet header(id: string, label: string, count = 0)}
  <button class="uk-r uk-el gap-1.5!" aria-expanded={openTrees.has(id)} onclick={() => setOpen(id, !openTrees.has(id))}>
    <Icon
      name="caret-right"
      size={14}
      class="shrink-0 transition-transform {openTrees.has(id) ? 'rotate-90' : ''}"
    />
    <span class="uk-el">{label}</span>
  </button>
  {#if count > 0 && !openTrees.has(id)}
    <span class="uk-n" title={m.shell_unread({ count })}>{count}</span>
  {/if}
{/snippet}

{#snippet tree(account: Account, isArchive: boolean)}
  <FolderTree
    {account}
    open={openTrees.has(account.id)}
    ontoggle={() => {
      const open = !openTrees.has(account.id)
      setOpen(account.id, open)
      if (open && isArchive) onselectarchive(account.id)
    }}
    selectedFolder={!unified && account.id === accountId ? selectedFolder : null}
    unread={unreadByAccount[account.id] ?? 0}
    refreshing={refreshing && !unified && account.id === accountId}
    {refreshToken}
    outboxCount={outboxCounts[account.id] ?? 0}
    onselectfolder={(name) => selectIn(account.id, name)}
    onheadermenu={isArchive ? openArchiveMenu : undefined}
    {onaccountschanged}
    {onmessagemoved}
    {onmovesfailed}
    onfolderbulkchanged={(name, kind) => {
      if (!unified && account.id === accountId) onfolderbulkchanged(name, kind)
    }}
  />
{/snippet}

<aside
  class="uk-side"
  data-tour="folders"
  aria-label={m.sidebar_label()}
  {@attach resizableSidebar({ key: 'shell.side', defaultWidth: 236, min: 188, max: 420 })}
>
  <button class="uk-btn pri mb-1 w-full" data-tour="compose" onclick={oncompose}>
    <Icon name="compose" size={18} />
    {m.sidebar_compose_button()}
  </button>

  {#if accounts.length > 1}
    <section class="uk-col gap-0.5">
      <div class="uk-nh">{@render header(ALL, m.sidebar_all_accounts(), totalUnread)}</div>
      {#if openTrees.has(ALL)}
        {#each unifiedViews as view (view.folder)}
          {const current = $derived(unified && selectedFolder === view.folder)}
          <button class={['uk-nr', current && 'on']} aria-current={current} onclick={() => selectUnified(view.folder)}>
            <Icon name={view.icon} size={18} class="shrink-0" />
            <span class="uk-el">{view.label}</span>
            {#if view.count}<span class="uk-n">{view.count}</span>{/if}
          </button>
        {/each}
      {/if}
    </section>
  {/if}

  {#each sortedAccounts as account (account.id)}
    {@render tree(account, false)}
  {/each}

  {#if archives.length > 0}
    <section class="uk-col gap-0.5">
      <div class="uk-nh">
        {@render header(ARCHIVES, m.sidebar_archives())}
        {#if openTrees.has(ARCHIVES)}
          <button class="uk-ib t" title={m.archives_add()} aria-label={m.archives_add()} onclick={onaddarchive}>
            <Icon name="plus" size={16} />
          </button>
        {/if}
      </div>
      {#if openTrees.has(ARCHIVES)}
        <div class="pl-2.5 [&_.uk-nh]:mt-0!">
          {#each archives as archive (archive.id)}
            {@render tree(archive, true)}
          {/each}
        </div>
      {/if}
    </section>
  {/if}
</aside>

{#if archiveMenu}
  <div
    class="uk-menu fixed! z-60!"
    style="left: {archiveMenu.x}px; top: {archiveMenu.y}px;"
    role="menu"
    tabindex="-1"
    onmousedown={(e) => e.stopPropagation()}
  >
    <button
      class="uk-mi"
      role="menuitem"
      onclick={() => {
        archiveMenu = null
        onmanagearchives()
      }}
    >
      <Icon name="archive" size={18} />
      {m.archives_manage()}
    </button>
    <button
      class="uk-mi"
      role="menuitem"
      onclick={() => {
        archiveMenu = null
        onaddarchive()
      }}
    >
      <Icon name="import-mail" size={18} />
      {m.archives_add()}
    </button>
  </div>
{/if}
