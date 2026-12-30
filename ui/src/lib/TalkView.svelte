<script lang="ts">
  /**
   * TalkView: the rooms of a Nextcloud account in a table, to open them,
   * to mail their link, to delete and to create them.
   *
   * # Why we don't cache rooms
   *
   * Talk's `/room` endpoint is cheap (few KB) and unread counts go
   * stale the second a colleague sends a message. We refetch on a
   * 30s timer plus on focus, and on demand via the refresh button.
   * No SQLite layer — the room list is purely a UI cache.
   */

  import * as api from './api'
  import { useNextcloudSource } from './nextcloudSource.svelte'
  import { formatDay } from './relativeTime'
  import { formatError } from './errors'
  import CreateTalkRoomModal, { type TalkRoom } from './CreateTalkRoomModal.svelte'
  import type { ComposeInitial } from './Compose.svelte'
  import Icon, { type IconName } from './Icon.svelte'
  import NcAccountNav from './NcAccountNav.svelte'
  import SearchInput from './SearchInput.svelte'
  import { m } from '../paraglide/messages'

  interface Props {
    /** Open Compose with the given prefill (used for "Share link"). */
    oncompose: (initial: ComposeInitial) => void
  }
  const { oncompose }: Props = $props()

  const source = useNextcloudSource({
    everyMs: 30_000,
    clear: () => (rooms = []),
    refresh: (background) => refresh({ silent: background }),
    onerror: (e) => (error = formatError(e) || m.talk_view_load_accounts_error()),
  })
  const accounts = $derived(source.accounts)
  const accountId = $derived(source.accountId)
  let rooms = $state<TalkRoom[]>([])
  let loading = $state(false)
  let error = $state('')
  let showCreate = $state(false)
  /** Filters by name. */
  let searchQuery = $state('')
  const filteredRooms = $derived.by(() => {
    const q = searchQuery.trim().toLowerCase()
    if (!q) return rooms
    return rooms.filter((r) => r.display_name.toLowerCase().includes(q))
  })
  /** Archived rooms come last. */
  const shownRooms = $derived([
    ...filteredRooms.filter((r) => !r.is_archived),
    ...filteredRooms.filter((r) => r.is_archived),
  ])

  async function refresh(opts: { silent?: boolean } = {}) {
    if (!accountId) return
    const sameAccount = source.watch()
    const isCurrent = source.watchList()
    if (!opts.silent) loading = true
    if (!opts.silent) error = ''
    try {
      const list = await api.talk.listTalkRooms({ ncId: accountId })
      list.sort((a, b) => b.last_activity - a.last_activity)
      if (isCurrent()) rooms = list
    } catch (e) {
      if (!opts.silent && sameAccount()) error = formatError(e) || m.talk_view_load_error()
    } finally {
      if (!opts.silent && sameAccount()) loading = false
    }
  }

  function openRoom(room: TalkRoom) {
    void api.system.openUrl({ url: room.web_url })
  }

  /**
   * Open Compose with a "Join the Talk room: <link>" block in the
   * body. Reuses the same `ComposeInitial.talkLink` field that the
   * MailView "Talk" action populates — the rendered HTML lives in
   * Compose's `initialBodyHtml` so the format stays consistent.
   */
  function shareRoom(room: TalkRoom) {
    oncompose({
      // Compose changes it along with the language of the card.
      subject: m.invite_card_talk_subject({ name: room.display_name }),
      talkLink: { name: room.display_name, url: room.web_url },
    })
  }

  /** Confirm + delete a room.  Talk's API tears the room down server-
      side for everyone — there's no per-user "leave" semantic for an
      owner — so we gate behind a confirm prompt to keep accidental
      clicks from nuking a busy conversation.  Optimistically remove
      from the list on success; the next periodic refresh reconciles
      any drift. */
  let deletingToken = $state<string | null>(null)
  async function deleteRoom(room: TalkRoom) {
    if (!accountId) return
    const ok = window.confirm(m.talk_view_delete_confirm({ name: room.display_name }))
    if (!ok) return
    deletingToken = room.token
    try {
      await api.talk.deleteTalkRoom({ ncId: accountId, roomToken: room.token })
      source.wrote()
      rooms = rooms.filter((r) => r.token !== room.token)
    } catch (e) {
      error = formatError(e) || m.talk_view_delete_error()
    } finally {
      deletingToken = null
    }
  }

  function onRoomCreated(room: TalkRoom) {
    // Optimistically prepend the new room — the next periodic refresh
    // (or the user's manual refresh) will reconcile any drift.
    source.wrote()
    rooms = [room, ...rooms.filter((r) => r.token !== room.token)]
  }

  function kindOf(room: TalkRoom): string {
    if (room.is_archived) return m.talk_view_archived()
    if (room.room_type === 'one_to_one') return m.talk_view_kind_direct()
    if (room.room_type === 'public') return m.talk_view_kind_open()
    if (room.room_type === 'changelog') return m.talk_view_kind_changelog()
    return m.talk_view_kind_group()
  }
  function iconOf(room: TalkRoom): IconName {
    if (room.is_archived) return 'archive'
    if (room.room_type === 'one_to_one') return 'contacts'
    if (room.room_type === 'changelog') return 'info'
    return 'meetings'
  }
</script>

<aside class="uk-side" aria-label={m.shell_nav_talk()}>
  <button class="uk-btn pri flex-none" disabled={!accountId} title={m.talk_view_new_room_title()} onclick={() => (showCreate = true)}>
    <Icon name="plus" size={18} />
    {m.talk_view_new_room()}
  </button>
  <NcAccountNav {accounts} {accountId} onselect={(id) => void source.select(id)} />
</aside>

<main class="uk-sheet flex-col">
  <div class="uk-bar">
    <h1 class="uk-h2 uk-grow uk-el">{m.shell_nav_talk()}</h1>
    <SearchInput bind:value={searchQuery} placeholder={m.talk_view_search_placeholder()} class="uk-hide-s w-[220px]" />
    <button
      class="uk-ib"
      disabled={!accountId || loading}
      title={loading ? m.talk_view_refreshing() : m.talk_view_refresh_title()}
      aria-label={loading ? m.talk_view_refreshing() : m.talk_view_refresh_title()}
      onclick={() => refresh()}
    >
      <Icon name={loading ? 'loading' : 'refresh'} size={18} />
    </button>
  </div>
  {#if error}
    <div class="uk-note err mx-5 mt-4" role="alert"><span class="uk-tx">{error}</span></div>
  {/if}
  <div class="uk-scr uk-tw">
    {#if accounts.length === 0}
      <p class="uk-empty">{@html m.talk_view_no_account_html()}</p>
    {:else if loading && rooms.length === 0}
      <p class="uk-empty">{m.talk_view_loading()}</p>
    {:else if rooms.length === 0}
      <p class="uk-empty">{m.talk_view_empty({ button: m.talk_view_new_room() })}</p>
    {:else if shownRooms.length === 0}
      <p class="uk-empty">{m.talk_view_no_matches()}</p>
    {:else}
      <table class="uk-tb min-w-[680px]">
        <thead>
          <tr>
            <th scope="col" class="w-[44%]">{m.talk_view_col_room()}</th>
            <th scope="col" class="w-[14%]">{m.talk_view_col_active()}</th>
            <th scope="col" class="w-[20%]">{m.talk_view_col_new()}</th>
            <th scope="col" class="w-[22%]"><span class="uk-vh">{m.table_actions()}</span></th>
          </tr>
        </thead>
        <tbody>
          {#each shownRooms as room (room.token)}
            <tr>
              <th scope="row">
                <span class="uk-r gap-3!">
                  <span class="uk-av" style="width: 34px; height: 34px"><Icon name={iconOf(room)} size={16} /></span>
                  <span class="uk-col min-w-0">
                    <span class={['uk-el', room.unread_messages > 0 && 'font-semibold']}>{room.display_name}</span>
                    <span class="uk-sm uk-m">{kindOf(room)}</span>
                  </span>
                </span>
              </th>
              <td><span class="uk-sm uk-s2">{formatDay(new Date(room.last_activity * 1000))}</span></td>
              <td>
                {#if room.unread_messages > 0}
                  <span class="uk-r">
                    <span class="uk-cnt">{room.unread_messages}</span>
                    <span class="uk-sm uk-s2">{room.unread_mention ? m.talk_view_mentioned() : m.talk_view_unread()}</span>
                  </span>
                {/if}
              </td>
              <td>
                <span class="uk-r justify-end gap-1!">
                  <button class="uk-btn sml" title={m.talk_view_open_title()} onclick={() => openRoom(room)}>{m.talk_view_open()}</button>
                  <button class="uk-ib" title={m.talk_view_share_link_title()} aria-label={m.talk_view_share_link()} onclick={() => shareRoom(room)}>
                    <Icon name="email-envelope" size={18} />
                  </button>
                  <button
                    class="uk-ib d"
                    disabled={deletingToken === room.token}
                    title={m.talk_view_delete_title()}
                    aria-label={m.talk_view_delete()}
                    onclick={() => void deleteRoom(room)}
                  >
                    <Icon name={deletingToken === room.token ? 'loading' : 'trash'} size={18} />
                  </button>
                </span>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
  </div>
</main>

{#if showCreate && accountId}
  <CreateTalkRoomModal ncId={accountId} onclose={() => (showCreate = false)} oncreated={onRoomCreated} />
{/if}
