<script lang="ts" module>
  /** Every place the top bar and its menus lead to.  `App.svelte` knows two
   *  more (`loading`, `setup`), which come before there is a shell. */
  export type ShellView =
    | 'inbox'
    | 'contacts'
    | 'calendar'
    | 'files'
    | 'shares'
    | 'forms'
    | 'talk'
    | 'notes'
    | 'tasks'
    | 'settings'
</script>

<script lang="ts">
  /**
   * TopBar — who I am, where I can go, search and settings.
   *
   * From left to right: the profile of this window with its menu, one tab
   * per area, the mail search, light / dark and the settings.  The accounts
   * are not here: they are the first level of the folder tree
   * (`Sidebar.svelte`).  On Windows it is also the title bar: its free area
   * moves the window, and the window buttons sit at its right end
   * (`WindowFrame.svelte`).
   *
   * Mounted once around every view, so the unread numbers and the Talk poll
   * keep running when the user changes the area.
   */

  import { isNextcloudSource } from './ncSources'
  import type { UnlistenFn } from '@tauri-apps/api/event'
  import type { Snippet } from 'svelte'
  import * as api from './api'
  import type { Profile } from './api'
  import Icon, { type IconName } from './Icon.svelte'
  import LogoMark from './LogoMark.svelte'
  import { hasEnded, hasProblem, mailImportsStore, percentDone } from './mailImportsStore.svelte'
  import ProfileGlyph from './ProfileGlyph.svelte'
  import { profileStore } from './profileStore.svelte'
  import { updater, updateBadgeVisible } from './updaterStore.svelte'
  import { dragRegion } from './windowFrame'
  import { m } from '../paraglide/messages'

  interface Props {
    currentView: ShellView | 'loading' | 'setup'
    /** What the connected Nextclouds can do (#189).  An area without a
     *  server behind it has no tab. */
    ncCaps: {
      hasAny: boolean
      contacts: boolean
      calendar: boolean
      files: boolean
      talk: boolean
      notes: boolean
      tasks: boolean
      forms: boolean
    }
    /** The mode on screen, for the button that switches it. */
    dark: boolean
    /** The local store asks for a key at launch, so it can be locked. */
    canLock: boolean
    /** The search panel, anchored to the bar. */
    search?: Snippet
    onselectview: (view: ShellView) => void
    onopensearch: () => void
    ontogglemode: () => void
    /** Show or hide the sidebar in a small window. */
    ontoggleside: () => void
    /** The same for the day at the right, if it is there. */
    ontoggleday?: () => void
    onlock: () => void
    /** Switch THIS window to the given profile in place (#535). */
    onswitchprofile: (id: string) => void
    onmanageprofiles: () => void
    onopenupdates: () => void
    /** Show the mail imports. */
    onopenimports: () => void
  }
  let {
    currentView,
    ncCaps,
    dark,
    canLock,
    search,
    onselectview,
    onopensearch,
    ontogglemode,
    ontoggleside,
    ontoggleday,
    onlock,
    onswitchprofile,
    onmanageprofiles,
    onopenupdates,
    onopenimports,
  }: Props = $props()

  // ── Tabs ────────────────────────────────────────────────────
  interface Tab {
    view: ShellView
    icon: IconName
    label: string
    /** The views that belong to this tab. */
    views: ShellView[]
    unread?: number
    /** What the number says, if not just "n unread". */
    unreadLabel?: string
  }
  const tabs = $derived.by(() => {
    const all: (Tab & { shown: boolean })[] = [
      { view: 'inbox', icon: 'email-envelope', label: m.shell_nav_mail(), views: ['inbox'], shown: true, unread: unreadMail },
      { view: 'calendar', icon: 'calendar', label: m.rail_calendar(), views: ['calendar'], shown: ncCaps.calendar },
      { view: 'contacts', icon: 'contacts', label: m.rail_contacts(), views: ['contacts'], shown: ncCaps.contacts },
      { view: 'tasks', icon: 'tasks', label: m.rail_tasks(), views: ['tasks'], shown: ncCaps.tasks },
      { view: 'notes', icon: 'notes', label: m.rail_notes(), views: ['notes'], shown: ncCaps.notes },
      {
        view: 'talk',
        icon: 'talk',
        label: m.shell_nav_talk(),
        views: ['talk'],
        shown: ncCaps.talk,
        unread: talkUnread,
        unreadLabel: talkMentioned ? m.rail_talk_mentioned() : undefined,
      },
      {
        // Files, share links and forms are one area with a sidebar.
        view: ncCaps.files ? 'files' : 'forms',
        icon: 'files',
        label: m.rail_files(),
        views: ['files', 'shares', 'forms'],
        shown: ncCaps.files || ncCaps.forms,
      },
    ]
    return all.filter((t) => t.shown)
  })

  /** How wide the name of each tab is when it is open, and how much the open
   *  one is narrower than the widest. */
  let nameWidths = $state<Record<string, number>>({})
  const nameRest = $derived.by(() => {
    const widths = tabs.map((t) => nameWidths[t.label] ?? 0)
    const open = tabs.findIndex((t) => (t.views as string[]).includes(currentView))
    return Math.max(0, ...widths) - (widths[open] ?? 0)
  })

  // ── Unread mail ─────────────────────────────────────────────
  // The backend sends the numbers after every poll (#115).
  let unreadByAccount = $state<Record<string, number>>({})
  const unreadMail = $derived(Object.values(unreadByAccount).reduce((a, b) => a + b, 0))
  $effect(() => {
    void api.mail
      .getUnreadCountsByAccount()
      .then((counts) => (unreadByAccount = counts))
      .catch((e) => console.warn('get_unread_counts_by_account failed', e))
    let unlisten: UnlistenFn | null = null
    void api
      .onAppEvent('unread-count-by-account-updated', (e) => (unreadByAccount = e.payload ?? {}))
      .then((fn) => (unlisten = fn))
      .catch((e) => console.warn('listen unread-count-by-account-updated failed', e))
    return () => unlisten?.()
  })

  // ── Unread Talk messages ────────────────────────────────────
  // Asks the first Nextcloud every 30 seconds; other DAV sources have no
  // Talk (#413).
  let talkUnread = $state(0)
  let talkMentioned = $state(false)
  const TALK_POLL_MS = 30_000

  async function pollTalk() {
    try {
      const [account] = (await api.nextcloud.getNextcloudAccounts()).filter(isNextcloudSource)
      const rooms = account ? await api.talk.listTalkRooms({ ncId: account.id }) : []
      talkUnread = rooms.reduce((sum, r) => sum + r.unread_messages, 0)
      talkMentioned = rooms.some((r) => r.unread_mention && r.unread_messages > 0)
    } catch (e) {
      console.warn('Talk unread poll failed:', e)
    }
  }
  $effect(() => {
    void pollTalk()
    const timer = window.setInterval(pollTalk, TALK_POLL_MS)
    return () => window.clearInterval(timer)
  })

  // ── Profiles ────────────────────────────────────────────────
  const currentProfile = $derived(
    profileStore.currentId ? profileStore.byId.get(profileStore.currentId) : undefined,
  )
  let profileMenuOpen = $state(false)
  $effect(() => {
    if (!profileMenuOpen) return
    const close = () => (profileMenuOpen = false)
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && close()
    // One tick later, or the click that opened the menu closes it.
    const timer = setTimeout(() => document.addEventListener('mousedown', close), 0)
    document.addEventListener('keydown', onKey)
    return () => {
      clearTimeout(timer)
      document.removeEventListener('mousedown', close)
      document.removeEventListener('keydown', onKey)
    }
  })
  function run(action: () => void) {
    profileMenuOpen = false
    action()
  }
  function openInNewWindow(p: Profile) {
    void api.profiles
      .openProfileWindow({ id: p.id })
      .catch((e) => console.warn('open_profile_window failed', e))
  }

  // ── Mail imports in the background (#658) ───────────────────
  /** The one the button stands for: one that runs, otherwise one that
   *  ended, problems first. */
  const importShown = $derived.by(() => {
    const jobs = mailImportsStore.list
    return (
      jobs.find((j) => j.state === 'running') ??
      jobs.find((j) => !hasEnded(j)) ??
      jobs.find(hasProblem) ??
      jobs[0]
    )
  })

  // ── Search ──────────────────────────────────────────────────
  // The field moves with everything to its left, and the panel opens over
  // it.  Measured in layout pixels, so the scale of the interface is in it.
  let barWidth = $state(0)
  let profileWidth = $state(0)
  /** The space that moves the tabs above the page: what is there and what
   *  it takes. */
  let spaceWidth = $state(0)
  let spaceWanted = $state(0)
  let tabsWidth = $state(0)
  let findWidth = $state(0)
  let findEl = $state<HTMLButtonElement>()
  let findMiddle = $state<number>()
  $effect(() => {
    void [barWidth, spaceWidth, tabsWidth, nameRest, findWidth, importShown && percentDone(importShown)]
    if (findEl) findMiddle = findEl.offsetLeft + findEl.offsetWidth / 2
  })

  const modeLabel = $derived(dark ? m.shell_mode_to_light() : m.shell_mode_to_dark())
  /** Smaller than elsewhere, to go with the window buttons next to them. */
  const SIDE_ICON = 15
  const isMac = navigator.userAgent.includes('Mac')
</script>

{#snippet count(n: number, text: string | undefined)}
  <span class="uk-cnt" title={text} aria-label={text}>{n > 99 ? '99+' : n}</span>
{/snippet}

<header
  class="uk-top"
  {@attach dragRegion}
  bind:clientWidth={barWidth}
  style:--uk-prof-w={profileWidth ? `${profileWidth}px` : undefined}
  style:--uk-find-mid={findMiddle === undefined ? undefined : `${findMiddle}px`}
>
  <button
    class="uk-ib uk-only-s"
    title={m.shell_show_side()}
    aria-label={m.shell_show_side()}
    onclick={ontoggleside}
  >
    <Icon name="menu" size={18} />
  </button>

  <button
    class="uk-prof"
    bind:clientWidth={profileWidth}
    aria-haspopup="menu"
    aria-expanded={profileMenuOpen}
    aria-label={m.profiles_switcher_label()}
    data-tour="profile"
    onmousedown={(e) => profileMenuOpen && e.stopPropagation()}
    onclick={() => (profileMenuOpen = !profileMenuOpen)}
    oncontextmenu={(e) => {
      e.preventDefault()
      profileMenuOpen = true
    }}
  >
    <LogoMark size={28} />
    <span class="uk-grow uk-col">
      <span class="uk-el font-semibold leading-[18px]">{currentProfile?.name ?? 'Unkai Mail'}</span>
      <!-- i18n-ignore: the name of the app -->
      <span class="uk-el uk-sm uk-m leading-4!">Unkai Mail</span>
    </span>
    <span class="uk-m"><Icon name="caret-down" size={16} /></span>
  </button>

  {#if profileMenuOpen}
    <div
      class="uk-menu left-3 top-[52px] w-[300px]"
      role="menu"
      tabindex="-1"
      onmousedown={(e) => e.stopPropagation()}
    >
      {#each profileStore.profiles as p (p.id)}
        {const current = $derived(p.id === profileStore.currentId)}
        <div class="flex items-center gap-0.5">
          <button
            class="uk-mi"
            role="menuitem"
            title={current ? undefined : m.profiles_switcher_switch_here({ name: p.name })}
            onclick={() => run(() => !current && onswitchprofile(p.id))}
          >
            <span class="uk-av xs"><ProfileGlyph icon={p.icon} size={14} /></span>
            <span class="uk-grow uk-el">{p.name}</span>
            {#if current}<Icon name="check" size={16} class="text-accent-text!" />{/if}
          </button>
          {#if !current}
            <button
              class="uk-ib t"
              title={m.profiles_switcher_open_window({ name: p.name })}
              aria-label={m.profiles_switcher_open_window({ name: p.name })}
              onclick={() => run(() => openInNewWindow(p))}
            >
              <Icon name="open-on-desktop" size={16} />
            </button>
          {/if}
        </div>
      {/each}
      <div class="uk-ms"></div>
      <button class="uk-mi" role="menuitem" onclick={() => run(onmanageprofiles)}>
        <Icon name="group" size={18} />
        {m.profiles_switcher_manage()}
      </button>
      {#if canLock}
        <button class="uk-mi" role="menuitem" onclick={() => run(onlock)}>
          <Icon name="lock" size={18} />
          {m.shell_lock()}
        </button>
      {/if}
    </div>
  {/if}

  <!-- An area is its icon; the open one is a tab with its name, part of the
       page below.  With a large interface not all tabs fit, and their
       scrollbar is hidden. -->
  <span class="uk-tabs-at" aria-hidden="true" bind:clientWidth={spaceWidth}>
    <span bind:clientWidth={spaceWanted}></span>
  </span>
  <nav
    class={['uk-tabs', spaceWidth < spaceWanted - 1 && 'loose']}
    aria-label={m.shell_nav_label()}
    data-tour="tabs"
    bind:clientWidth={tabsWidth}
    onwheel={(e) => {
      if (!e.ctrlKey) e.currentTarget.scrollLeft += e.deltaY
    }}
  >
    {#each tabs as tab (tab.label)}
      {const active = $derived((tab.views as string[]).includes(currentView))}
      {const unreadText = $derived(tab.unread ? (tab.unreadLabel ?? m.shell_unread({ count: tab.unread })) : undefined)}
      <button
        class={['uk-tab', active && 'on']}
        title={active ? undefined : tab.label}
        aria-label={active ? undefined : [tab.label, unreadText].filter(Boolean).join(', ')}
        aria-current={active ? 'page' : undefined}
        onclick={() => onselectview(tab.view)}
      >
        <Icon name={tab.icon} size={18} class="shrink-0" />
        {#if tab.unread && !active}{@render count(tab.unread, unreadText)}{/if}
        <span class="uk-tab-l" style:--w={nameWidths[tab.label] ? `${nameWidths[tab.label]}px` : undefined}>
          <span bind:offsetWidth={nameWidths[tab.label]}>
            {tab.label}
            {#if tab.unread}{@render count(tab.unread, unreadText)}{/if}
          </span>
        </span>
      </button>
    {/each}
  </nav>
  <span class="uk-tabs-rest" aria-hidden="true" style:--rest="{nameRest}px"></span>

  {#if importShown}
    {const ended = $derived(hasEnded(importShown))}
    {const problem = $derived(hasProblem(importShown))}
    {const label = $derived(
      !ended
        ? m.rail_import_running({ percent: percentDone(importShown) })
        : problem
          ? m.mail_import_ended_problem()
          : m.mail_import_ended_well(),
    )}
    <button
      class={['uk-btn sml q', ended && (problem ? 'text-warn!' : 'text-ok!')]}
      title={label}
      aria-label={label}
      onclick={onopenimports}
    >
      <Icon name={!ended ? 'import-mail' : problem ? 'warning' : 'success'} size={18} />
      {#if !ended}{percentDone(importShown)} %{/if}
    </button>
  {/if}

  <button bind:this={findEl} bind:clientWidth={findWidth} class="uk-find" aria-label={m.shell_search_label()} data-tour="search" onclick={onopensearch}>
    <Icon name="search" size={18} class="shrink-0" />
    <span class="uk-grow">{m.shell_search()}</span>
    <span class="uk-kbd">{isMac ? '⌘ F' : m.shell_search_key()}</span>
  </button>

  {#if ontoggleday}
    <button class="uk-ib uk-only-d" title={m.shell_show_day()} aria-label={m.shell_show_day()} onclick={ontoggleday}>
      <Icon name="calendar" size={SIDE_ICON} />
    </button>
  {/if}
  <button class="uk-ib" title={modeLabel} aria-label={modeLabel} onclick={ontogglemode}>
    <Icon name={dark ? 'sun' : 'moon'} size={SIDE_ICON} />
  </button>
  <button
    class={['uk-ib', currentView === 'settings' && 'on']}
    title={updateBadgeVisible() && updater.available?.version
      ? m.rail_update_available_tooltip({ version: updater.available.version })
      : m.rail_settings()}
    aria-label={updateBadgeVisible() ? m.shell_settings_update() : m.rail_settings()}
    data-tour="settings"
    onclick={() => (updateBadgeVisible() && currentView !== 'settings' ? onopenupdates() : onselectview('settings'))}
  >
    <Icon name="settings" size={SIDE_ICON} />
    {#if updateBadgeVisible()}<span class="uk-dot absolute right-[5px] top-[5px]"></span>{/if}
  </button>

  {@render search?.()}
</header>
