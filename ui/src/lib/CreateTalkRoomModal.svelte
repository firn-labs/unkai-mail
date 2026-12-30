<script lang="ts">
  /**
   * CreateTalkRoomModal — modal for creating a new Nextcloud Talk room.
   *
   * Two callers today:
   *   - **TalkView's "+ New room"** — opens with empty fields.
   *   - **MailView's "Talk" action** — opens with the email's subject as
   *     the room name and the thread's participants (From + To + Cc)
   *     pre-filled, satisfying issue #13's "create a Talk room from an
   *     email thread" task.
   *
   * Participants are entered via the same `AddressAutocomplete` the
   * Compose form uses, so picking from contacts works the same way.
   * Each comma-separated address is sent to the backend as a Talk
   * `email`-source participant — Talk emails them an invite link if
   * the address doesn't match a Nextcloud account on the server, and
   * promotes them to a full participant if it does. We don't need to
   * pre-resolve which is which on the client.
   */

  import { bareAddress, splitAddressList } from './fromHeader'
  import { m } from '../paraglide/messages'
  import * as api from './api'
  import { formatError } from './errors'
  import AddressAutocomplete from './AddressAutocomplete.svelte'

  /** Mirrors the Rust `TalkRoom` Tauri-command return type. */
  export interface TalkRoom {
    token: string
    display_name: string
    room_type: 'one_to_one' | 'group' | 'public' | 'changelog' | 'other'
    unread_messages: number
    unread_mention: boolean
    last_activity: number
    web_url: string
    /** Talk 21+ "archived" flag.  Older servers default to false. */
    is_archived?: boolean
  }

  interface Props {
    /** Nextcloud account id to create the room under. */
    ncId: string
    /** Pre-fill the room name (e.g. an email subject). */
    initialName?: string
    /**
     * Pre-fill participants. Each entry is a bare email address or an
     * RFC `"Name" <addr>` string — both shapes are accepted by the
     * same parser the EventEditor / Compose use. The backend only
     * sees the bare address.
     */
    initialParticipants?: string[]
    /**
     * Compose's draft-lifecycle flow (#86) creates the room empty and
     * defers the actual invite calls to `Send` — so a discarded
     * draft can DELETE the room cleanly without ever having spammed
     * recipients.  In that mode the Talk room is minted with zero
     * participants here; the parsed address list still flows up via
     * `oncreated` so the caller can hold onto it for later.  Defaults
     * to `false` (immediate-add behaviour, matching the Talk-button
     * use case in MailView).
     */
    deferParticipants?: boolean
    onclose: () => void
    /**
     * Fires once the room is created. Carries the freshly minted room
     * plus the final bare-address list of participants the user asked
     * Talk to invite. Compose uses the participant list to copy any
     * new addresses back into the email's To field so the invite and
     * the room stay in sync both ways.
     */
    oncreated: (room: TalkRoom, participantEmails: string[]) => void
  }
  const {
    ncId,
    initialName = '',
    initialParticipants = [],
    deferParticipants = false,
    onclose,
    oncreated,
  }: Props = $props()

  /**
   * Esc handler for the modal (#192).  Wired via
   * `<svelte:window onkeydown>` in the template.  Inert while
   * `creating` is in flight so the user can't bail mid-OCS-call
   * and end up with a half-created room.
   */
  function onTalkModalKeydown(e: KeyboardEvent) {
    if (e.key !== 'Escape') return
    if (creating) return
    e.preventDefault()
    onclose()
  }

  // svelte-ignore state_referenced_locally
  let roomName = $state(initialName)
  // svelte-ignore state_referenced_locally
  let participantsText = $state(initialParticipants.join(', '))
  let creating = $state(false)
  let error = $state('')

  function buildParticipants() {
    const out: { kind: 'email'; value: string }[] = []
    const seen = new Set<string>()
    for (const piece of splitAddressList(participantsText)) {
      const addr = bareAddress(piece)
      if (!addr) continue
      const key = addr.toLowerCase()
      if (seen.has(key)) continue
      seen.add(key)
      // Talk's `emails` source covers both NC users and external
      // invitees: the server matches by email and promotes to a full
      // participant if a Nextcloud user owns that address.
      out.push({ kind: 'email', value: addr })
    }
    return out
  }

  async function create() {
    error = ''
    const name = roomName.trim()
    if (!name) {
      error = m.create_talk_room_name_required()
      return
    }
    creating = true
    try {
      const participants = buildParticipants()
      // In deferred mode (Compose's flow), mint the room empty and
      // hand the parsed list up to the caller — they'll add invites
      // once the mail actually sends, so discarding the draft can
      // tear the empty room down with no surprised recipients.
      const room = await api.talk.createTalkRoom({
        ncId,
        roomName: name,
        participants: deferParticipants ? [] : participants,
      })
      oncreated(room, participants.map((p) => p.value))
      onclose()
    } catch (e) {
      error = formatError(e) || m.create_talk_room_failed()
    } finally {
      creating = false
    }
  }
</script>

<svelte:window onkeydown={onTalkModalKeydown} />

<div class="uk-veil dim" role="dialog" aria-modal="true" aria-labelledby="talk-room-title">
  <div class="uk-dlg">
    <h2 class="uk-h2" id="talk-room-title">{m.create_talk_room_title()}</h2>
    <div class="uk-col gap-1.5">
      <label class="uk-lab" for="talk-room-name">{m.create_talk_room_name()}</label>
      <!-- svelte-ignore a11y_autofocus -->
      <input
        id="talk-room-name"
        class="uk-fld"
        bind:value={roomName}
        placeholder={m.create_talk_room_name_placeholder()}
        autocomplete="off"
        autofocus
        onkeydown={(e) => {
          if (e.key === 'Enter' && roomName.trim() && !creating) void create()
        }}
      />
    </div>
    <div class="uk-col gap-1.5">
      <label class="uk-lab" for="talk-room-participants">{m.create_talk_room_invite()}</label>
      <AddressAutocomplete
        id="talk-room-participants"
        bind:value={participantsText}
        placeholder={m.create_talk_room_invite_placeholder()}
      />
      <p class="uk-sm uk-m">{m.create_talk_room_invite_hint()}</p>
    </div>
    {#if error}
      <div class="uk-note err" role="alert"><span class="uk-tx">{error}</span></div>
    {/if}
    <div class="uk-r justify-end">
      <button class="uk-btn q" disabled={creating} onclick={onclose}>{m.create_talk_room_cancel()}</button>
      <button class="uk-btn pri" disabled={creating || !roomName.trim()} onclick={create}>
        {creating ? m.create_talk_room_creating() : m.create_talk_room_submit()}
      </button>
    </div>
  </div>
</div>
