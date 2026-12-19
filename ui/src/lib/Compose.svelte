<script lang="ts">
  /**
   * Compose — a modal for writing and sending an email.
   *
   * Handles new messages, replies, reply-all, and forwards. The parent
   * opens it with an optional `initial` prefill (used for reply / forward
   * to carry over To/Subject/quoted body).
   *
   * Body is plain text for now — a rich-text/Markdown editor is a later
   * enhancement. Attachments are read in the browser via FileReader so
   * we don't need the Tauri dialog plugin; the raw bytes are shipped to
   * the backend as a byte array.
   *
   * Drafts are saved to localStorage under a per-account key. That's
   * intentionally minimal — proper "Save to Drafts folder via IMAP APPEND"
   * is tracked separately.
   */

  import * as api from './api'
  import { isNextcloudSource } from './ncSources'
  import { untrack } from 'svelte'
  import { formatError } from './errors'
  import { extractManagedShares } from './managedShares'
  import { openExternalPopout } from './standalonePopoutWindow'
  import {
    meetingInviteHtml,
    talkInviteHtml,
    formInviteHtml,
    type MeetingInvite,
  } from './inviteHtml'
  import RichTextEditor, {
    type EditorApi,
    type ContactSuggestion,
    type ExtraTab,
  } from './RichTextEditor.svelte'
  import AddressAutocomplete from './AddressAutocomplete.svelte'
  import NextcloudFilePicker from './NextcloudFilePicker.svelte'
  import { type ShareLink } from './NextcloudShareDialog.svelte'
  import Icon from './Icon.svelte'
  import Select from './Select.svelte'
  import PasswordInput from './PasswordInput.svelte'
  import FileTypeIcon from './FileTypeIcon.svelte'
  import AttachmentThumb, { prewarm as prewarmAttachmentThumb } from './AttachmentThumb.svelte'
  import { openAttachment } from './attachmentOpen'
  import { mentionsAttachment } from './attachmentMentions'
  import { m } from '../paraglide/messages'
  import CreateTalkRoomModal, { type TalkRoom } from './CreateTalkRoomModal.svelte'
  import EventEditor, { type SavedEvent } from './EventEditor.svelte'
  import { openComposeInStandaloneWindow } from './standaloneComposeWindow'
  import { isArchive } from './archives'

  /** Slim Nextcloud account row — same shape `TalkView` / `Sidebar` use.
      We only need the id to pass to the Talk + Calendar commands. */
  interface NextcloudAccount {
    id: string
  }
  /** Mail account row for the From: picker. Mirrors the public fields
      of the Rust `Account` we actually consume here. */
  interface MailAccount {
    id: string
    display_name: string
    email: string
    signature?: string | null
    /** Optional human's full name for outbound From: (#115).
     *  When set, outgoing mail goes out as
     *  `"Person Name" <email>`; when null we fall back to the
     *  account's display_name. */
    person_name?: string | null
  }
  /** Slim calendar summary — matches the Rust `CalendarSummary` Tauri
      return shape. We pass the full list to `EventEditor` so the user
      can pick which calendar the event lands in. */
  interface CalendarSummary {
    id: string
    nextcloud_account_id: string
    display_name: string
    color: string | null
    last_synced_at: string | null
    /** Local visibility flag — hidden calendars are filtered out
     *  before the event-editor dropdown sees them so the "Add
     *  event" flow matches the CalendarView sidebar. */
    hidden?: boolean
    /** CalDAV-derived read-only flag (#236).  EventEditor's
     *  picker filters these out for create-mode so the user
     *  can't pick a calendar a save would land 403 on. */
    read_only?: boolean
  }

  export interface Attachment {
    filename: string
    content_type: string
    data: number[]
    /** RFC 2392 Content-ID, assigned when the attachment is picked
     *  so the body HTML can reference it via `<a href="cid:…">`.
     *  The `/` attachment-picker shortcut in the editor inserts
     *  those links; recipients' mail clients that honour cid: get a
     *  clickable anchor, others see a plain-text link that falls
     *  through to the attachment tray below the message. */
    content_id?: string
  }

  export interface ComposeInitial {
    to?: string
    cc?: string
    bcc?: string
    subject?: string
    body?: string
    in_reply_to?: number | null
    /** Files to pre-attach. Used by `FilesView`'s "New mail with
        attachment" action so the user can pick files in the Files
        view and land in Compose with them already attached. */
    attachments?: Attachment[]
    /** Public Nextcloud share URLs to render into the body as a
        "Shared via Nextcloud" block. Used by `FilesView`'s "New mail
        with link" action — the same shape the in-Compose picker
        produces via `appendHtml`. */
    nextcloudLinks?: { filename: string; url: string }[]
    /** Nextcloud Talk room link to render into the body as a
        "Join the Talk room" block. Used by `TalkView`'s "Share link"
        action and by `MailView`'s "Create Talk room from this thread"
        action — the latter creates the room first and then opens
        Compose to invite the participants. */
    talkLink?: { name: string; url: string }
    /** Nextcloud Forms public link to render as a "Please fill out
        this form" card (#572).  Set by `FormsView`'s "Share in mail"
        action; the in-Compose "Form" button injects the same card
        through the editor instead. */
    formLink?: { title: string; url: string }
    /** Calendar-meeting invitation block (#195).  Set by
        App.svelte's "Respond with meeting" flow once the user
        saves the event in EventEditor — Compose then opens with
        a styled HTML invite card pre-filled in the body. */
    meetingInvite?: MeetingInvite
    /** When `true`, `body` is interpreted as user-authored
        content (not a quoted reply / forward history) and lands
        *above* the signature in the editor — the layout becomes
        "empty paragraphs → body → signature" instead of the
        default "empty paragraphs → signature → body".  Used by
        NotesView's "Send as mail" action so the recipient sees
        the note content with the user's signature *below* it,
        not stranded above an empty body.  Default `false`. */
    bodyAboveSignature?: boolean
    /** Original-message reference for reply / reply-all / "respond
        with meeting" flows (#255).  Threads the answer-kind
        through Compose's send invoke so the backend can flip
        `\Answered` on the original message and stamp the local
        cache row's `replied_kind` — that's what drives the small
        reply icon in front of the subject in the mail list.
        Unset for fresh composes, forwards, draft-edits, and the
        calendar-machinery sends. */
    repliedTo?: {
      accountId: string
      folder: string
      uid: number
      kind: 'reply' | 'reply-all' | 'meeting'
      /** Parent's `Message-ID:` (without angle brackets), used to
       *  set the outgoing `In-Reply-To:` header (#277).  Optional
       *  because older cached messages predate the header
       *  parsing — without it the new mail still sends but
       *  threads as an orphan in other clients. */
      parentMessageId?: string | null
      /** Parent's `References:` chain (without angle brackets),
       *  oldest-first.  The new mail's `References:` becomes
       *  `[...parentReferences, parentMessageId]` per RFC 5322
       *  §3.6.4.  Empty array for top-of-thread parents. */
      parentReferences?: string[]
    }
    /** When Compose is opened by clicking "Edit" on an existing draft
        in the Drafts folder, this points at the server-side copy we
        opened from. Once the user sends or re-saves, that copy needs
        to be expunged so the mailbox holds exactly one version of the
        message. `accountId` is snapshotted separately from the
        Compose-level `accountId` prop because the user might switch
        the From: picker mid-edit — we always want to expunge against
        the account the draft actually lives on, not whichever account
        the outgoing copy is now headed for. Unset for brand-new
        composes and replies/forwards. */
    draftSource?: { accountId: string; folder: string; uid: number }
    /** When Compose is opened by clicking "Edit" on a queued
     *  message in the local Outbox (#276 follow-up), this carries
     *  the source row id.  Sending replaces the source: the
     *  backend's `send_email` removes the old row atomically
     *  with enqueueing the edited copy so the queue holds one
     *  version.  Cancelling Compose leaves the source row
     *  alone — no send means no replacement. */
    outboxSource?: { id: number }
    /** Skip the automatic signature insertion in
     *  `initialBodyHtml` (#276 follow-up).  Set on the edit-
     *  from-outbox path because the queued body already carries
     *  the signature from the original send; without this we'd
     *  stack a second one and the user would see two. */
    skipSignatureInsert?: boolean
    /** Pre-enable the PGP encrypt + sign toggle on mount (#341).
     *  Set by App.svelte's Reply path when the user is responding
     *  to an encrypted message — the assumption is the thread
     *  stays encrypted, so saving the manual toggle click is a
     *  meaningful ergonomic win.  Forward is *not* auto-encrypted
     *  because the user is changing recipients and the new target
     *  may not have a key — they should opt in instead.  When
     *  true Compose also opens with the Encryption ribbon tab
     *  active so the passphrase input is the first thing the
     *  user sees. */
    encryptByDefault?: boolean
  }

  /** Payload handed back to the parent when a background send
   *  fails — see `onsendfailed` below.  Carries everything the
   *  parent needs to reopen Compose pre-filled with the draft so
   *  the user doesn't lose their work (#156). */
  export interface SendFailurePayload {
    errorMessage: string
    draft: ComposeInitial
    fromAccountId: string
  }

  interface Props {
    /** Every configured mail account. Drives the From: picker; with
        a single account the picker collapses to a static label. */
    accounts: MailAccount[]
    /** The account this draft starts in — usually the active inbox
        account, or the receiving account for replies. The user can
        switch via the From: picker before sending. */
    accountId: string
    initial?: ComposeInitial
    onclose: () => void
    /** Fires when the background send pipeline (#156) hits an IMAP
     *  error after the modal has already closed.  The parent should
     *  reopen Compose with `payload.draft` so the user can retry
     *  without retyping.  Optional — when omitted, send failures
     *  after close are reported via console.warn only. */
    onsendfailed?: (payload: SendFailurePayload) => void
    /** Pre-populates the in-modal error banner — used by App.svelte
     *  when re-opening Compose after a background send failure so
     *  the reason the modal came back is visible right away. */
    initialError?: string
    /** True when Compose is the root of a popped-out standalone
        window (#110).  Hides the "Pop out" button (would just spawn
        another duplicate) and removes the modal overlay so the
        component fills the whole window. */
    inStandaloneWindow?: boolean
    /** Fires after `api.compose.sendEmail(…)` resolves successfully
     *  with the id of the new Outbox row (#276 follow-up).
     *  Distinct from `onclose` because the modal closes
     *  immediately on Send (#156); this callback is the proof
     *  the user actually went through with the send rather
     *  than cancelling.  App.svelte uses the row id to look
     *  the new row up and surface it as the selected Outbox
     *  preview after an edit-from-outbox send. */
    onsentenqueued?: (newRowId: number) => void
    /** When true, the modal wrapper is hidden (display:none) so the
     *  parent can stash the Compose into a "shrunken" bar (#292)
     *  without losing in-flight state (editor body, attachments,
     *  Talk-room token, share-link bookkeeping).  Component stays
     *  mounted; only its visual surface and event listeners go
     *  dormant.  No-op in standalone-window mode — the OS window
     *  itself is the minimise surface there. */
    minimized?: boolean
    /** Fires when the user clicks the header's "minimise" button.
     *  Parent should flip its `activeComposeId` (or equivalent) so
     *  this instance's `minimized` prop becomes true on the next
     *  render.  Omitted when the parent doesn't support shrinking
     *  (e.g. standalone window) — the button is hidden in that
     *  case. */
    onminimize?: () => void
    /** Fires whenever the subject field changes (#292).  Used by
     *  App.svelte to keep the shrunken-composes bar label in sync
     *  as the user types — the bar only sees the entry-level
     *  snapshot, not Compose's internal state, so without this
     *  the tab would freeze on whatever subject was set at open
     *  time. */
    onsubjectchange?: (subject: string) => void
    /** One-shot callback handing the parent a reference to this
     *  Compose's `cancel` function (#292).  Lets the shrunken-bar
     *  × close-tab gesture trigger the full cancel flow (Talk-room
     *  delete, share-link cleanup, draft-source expunge) without
     *  the user having to restore the modal first.  Fires once on
     *  mount; the function reference is stable for the lifetime
     *  of the component. */
    oncancelref?: (cancel: () => void) => void
    /** One-shot callback handing the parent a function it can call
     *  to append attachments to this Compose from the outside
     *  (#329).  Used by the forward-with-attachments flow: the
     *  parent opens Compose, asks the user whether to bring the
     *  original message's attachments along, and on "yes"
     *  downloads the bytes in the background and pushes them in
     *  through this handle once they're ready.  Fires once on
     *  mount; the function reference is stable.  Reuses the
     *  picker's append-and-prewarm path so a parent-pushed
     *  attachment is indistinguishable from a user-picked one. */
    onaddattachmentsref?: (
      addAttachments: (atts: Attachment[]) => void,
    ) => void
    /** Fires whenever this Compose's tracked Drafts-folder pointer
     *  changes (#292).  Seeded from `initial.draftSource` and
     *  updated after every successful `save_draft` round-trip with
     *  the new server-assigned UID.  App.svelte mirrors it onto the
     *  per-entry state so the "Edit draft" path can detect "I
     *  already have a Compose mounted for this UID" and restore
     *  the existing tab instead of pushing a duplicate. */
    ondraftsourcechange?: (
      src: { accountId: string; folder: string; uid: number } | null,
    ) => void
    /** Fires the moment we kick off an IMAP operation that will
     *  expunge a previously-saved draft — the replaceSource path of
     *  `save_draft` and the post-send draft cleanup (#292 follow-up).
     *  Used by App.svelte to splice the row out of the mail list
     *  immediately so the user doesn't briefly see both the
     *  about-to-be-deleted draft and its successor (MailList's
     *  `mergeEnvelopes` preserves rows the fresh batch didn't
     *  return, to support pagination, so a passive refresh leaves
     *  the stale row visible).  Optimistic: if the IMAP delete
     *  later fails, the row reappears on next sync from the
     *  backend tombstone-clear path. */
    ondraftexpunged?: (src: {
      accountId: string
      folder: string
      uid: number
    }) => void
  }
  let {
    accounts,
    accountId,
    initial,
    onclose,
    onsendfailed,
    initialError = '',
    inStandaloneWindow = false,
    onsentenqueued,
    minimized = false,
    onminimize,
    onsubjectchange,
    oncancelref,
    onaddattachmentsref,
    ondraftsourcechange,
    ondraftexpunged,
  }: Props = $props()

  /**
   * Esc handler for the modal (#192).
   *
   * Triple-redundant after multiple attempts that should have
   * worked but didn't.  Root cause: when Compose opens, focus
   * stays on whichever button triggered it (compose button on
   * the IconRail / context-menu item / etc.) — that element
   * is *outside* Compose's wrapper, so the keydown event's
   * propagation path never crosses the wrapper.  Wrapper-
   * bound listeners (whether bubble or capture) silently
   * never fire.  Global window-level listeners *should* fire
   * for any focus location — and they do, except when
   * something earlier in the page swallows the event before
   * we get there (the suspect is some combination of Svelte
   * 5 `$effect` timing and Tiptap's ProseMirror keymap).
   *
   * Belt-and-suspenders fix:
   *   1. `bind:this={wrapperEl}` + a focus-on-mount $effect
   *      so the modal grabs focus immediately when it opens
   *      (which both moves focus into the wrapper for the
   *      onkeydown* handlers AND matches the conventional
   *      modal UX of "focus follows the modal").
   *   2. `onkeydowncapture={…}` on the wrapper itself, so
   *      capture-phase keystrokes that pass through the
   *      wrapper en-route to the focused element fire it
   *      before any descendant (Tiptap included).
   *   3. A separate global `window` capture listener via
   *      `addEventListener` inside `$effect` as a final
   *      fallback for anything we haven't anticipated.
   *
   * Each layer is independently sufficient under common
   * conditions; together they cover the corners.  Routes
   * through `cancel()` so the Talk-room (#86) and Nextcloud
   * share-link (#193) cleanups both fire.
   */
  let wrapperEl = $state<HTMLDivElement | undefined>()

  function onComposeKeydownCapture(e: KeyboardEvent) {
    if (e.key !== 'Escape') return
    if (showNcPicker || showNcImagePicker || showTalkModal || showFormModal) return
    if (document.querySelector('[role="listbox"]')) return
    e.preventDefault()
    cancel()
  }

  // Layer 1: focus the wrapper on mount so the modal owns
  // focus from the start.  `tabindex={-1}` on the wrapper
  // makes it programmatically focusable without showing up
  // in the tab order.  We only do this when there's no
  // explicit autofocus inside Compose (e.g. the To: field
  // for a fresh draft) — defensive `setTimeout(0)` so any
  // child autofocus runs first; if a child took focus we
  // leave it alone.
  $effect(() => {
    if (!wrapperEl) return
    // Don't steal focus while minimised — the wrapper is
    // display:none so this would visibly do nothing, but it
    // also moves focus *off* whatever the user just clicked
    // (e.g. a button in the shrunken-composes bar), which
    // would be jarring.
    if (minimized) return
    const id = setTimeout(() => {
      // If focus is already inside the wrapper, don't steal it.
      if (wrapperEl?.contains(document.activeElement)) return
      wrapperEl?.focus({ preventScroll: true })
    }, 0)
    return () => clearTimeout(id)
  })

  // Re-focus the wrapper whenever we transition out of
  // minimised state — `display:none` removes the modal from
  // the focus tree, so on restore we need to grab focus back
  // (Esc handling depends on it).  Separate effect from the
  // mount one so a restore re-fires without the wrapperEl
  // identity changing.
  $effect(() => {
    if (minimized) return
    if (!wrapperEl) return
    const id = setTimeout(() => {
      if (wrapperEl?.contains(document.activeElement)) return
      wrapperEl?.focus({ preventScroll: true })
    }, 0)
    return () => clearTimeout(id)
  })

  // Layer 3: global window-capture listener.  Fires regardless
  // of where focus is — covers the path between Compose mount
  // and our autofocus actually landing, plus any future
  // refactor that keeps focus outside Compose.  Gated on
  // `minimized` so Esc on a minimised Compose doesn't cancel
  // the draft; with multiple instances mounted at once (#292)
  // we'd otherwise have every instance fight to handle Esc.
  $effect(() => {
    if (minimized) return
    function onKey(e: KeyboardEvent) {
      if (e.key !== 'Escape') return
      if (showNcPicker || showNcImagePicker || showTalkModal || showFormModal) return
      if (document.querySelector('[role="listbox"]')) return
      e.preventDefault()
      cancel()
    }
    window.addEventListener('keydown', onKey, { capture: true })
    return () =>
      window.removeEventListener('keydown', onKey, { capture: true })
  })

  // ── From: picker state ──────────────────────────────────────
  // The id is the canonical handle (used for `send_email`); the rest
  // of the form pulls the display name / email / signature from the
  // selected account. We re-resolve through `accounts` so that an
  // edit in settings (renamed account, updated signature) propagates
  // without remounting the modal.
  // svelte-ignore state_referenced_locally
  let fromAccountId = $state(accountId)
  const fromAccount = $derived(
    accounts.find((a) => a.id === fromAccountId) ?? accounts[0],
  )
  const fromAddress = $derived(fromAccount?.email ?? '')
  /** RFC-5322 From: header value, including the human's full
   *  name when set on the account.  Falls back to the bare
   *  email when neither `person_name` nor `display_name` is
   *  populated.  Quotes the name to keep characters like
   *  commas / periods from breaking the header parser on the
   *  receiving side. */
  const fromHeader = $derived.by(() => {
    if (!fromAccount) return fromAddress
    const name = (fromAccount.person_name ?? fromAccount.display_name ?? '').trim()
    if (!name) return fromAddress
    // Escape any internal quotes so the surrounding pair stays
    // balanced even if the user typed a `"` in their name.
    const escaped = name.replace(/"/g, '\\"')
    return `"${escaped}" <${fromAddress}>`
  })

  // ── Form state ──────────────────────────────────────────────
  // Seeded from `initial` (reply / forward / "share this file" entry
  // points) or blank. Drafts are no longer kept in localStorage —
  // persistence now goes through the Drafts IMAP folder via the
  // Save draft button, so there's nothing to rehydrate from here.

  /** Does this initial prefill carry quoted reply / forward content?
      Other prefills (FilesView attachments, TalkView links) leave the
      body empty, so the user is effectively starting a blank compose
      with extras and should still get the signature appended. */
  function isReplyOrForward(init?: ComposeInitial): boolean {
    return !!(init && (init.body || init.in_reply_to))
  }
  // svelte-ignore state_referenced_locally
  let to = $state(initial?.to ?? '')
  // svelte-ignore state_referenced_locally
  let cc = $state(initial?.cc ?? '')
  // svelte-ignore state_referenced_locally
  let bcc = $state(initial?.bcc ?? '')
  // svelte-ignore state_referenced_locally
  let subject = $state(initial?.subject ?? '')
  // Push subject changes up to the parent so the shrunken-composes
  // bar's tab label tracks the user's typing in real time (#292).
  // No-op when the parent doesn't subscribe (popout window etc.).
  $effect(() => {
    onsubjectchange?.(subject)
  })
  // svelte-ignore state_referenced_locally
  let body = $state(initial?.body ?? '')
  // svelte-ignore state_referenced_locally
  let attachments = $state<Attachment[]>(initial?.attachments ?? [])
  /** Promise of the currently-in-flight `persistDraftToImap` call,
   *  or `null` when no save is running.  `send()` and concurrent
   *  saves both await this before proceeding so the
   *  `currentDraftSource` reassignment that a save performs at the
   *  end of its IPC roundtrip can't shift the target UID out from
   *  under a send that started mid-save (#292 follow-up).
   *
   *  Without this lock the symptom is: save captures `src` = uid X
   *  and fires `ondraftexpunged(X)`, then awaits the IMAP
   *  APPEND+DELETE; meanwhile the user clicks Send, whose
   *  `snap.draftSource` reads `currentDraftSource` while still X;
   *  save returns and reassigns `currentDraftSource` to uid Y;
   *  the send's later reads of `snap.draftSource.uid` resolve to
   *  Y (Svelte 5 keeps object state deeply reactive, so a property
   *  read through the captured reference reflects the live inner
   *  value).  The tombstone fired against X and the expunge fires
   *  against Y, so the row never actually gets marked
   *  pending-delete in the cache and the next poll re-surfaces it. */
  let persistPromise: Promise<void> | null = null

  /** The Drafts-folder pointer this Compose's saves should
   *  supersede (#292).  Seeded from `initial.draftSource` (the
   *  edit-existing-draft entry point); each successful save_draft
   *  updates it with the newly-APPENDed UID returned by the
   *  backend.  Without this, repeated minimize-saves would APPEND
   *  fresh copies and leave the Drafts folder full of duplicates
   *  for one in-flight compose.  `null` means "no previous copy
   *  to expunge" — first save of a brand-new draft.
   *
   *  Local state (not a prop) because Compose owns it for the
   *  whole lifetime of the modal: the parent doesn't need to know,
   *  and re-deriving from `initial.draftSource` would lose the
   *  post-save UID. */
  // svelte-ignore state_referenced_locally
  let currentDraftSource = $state<
    { accountId: string; folder: string; uid: number } | null
  >(initial?.draftSource ?? null)
  // Mirror the current draft pointer up to the parent so
  // `openCompose` can detect "the user is opening a draft I
  // already have a Compose for" and restore that tab rather than
  // pushing a duplicate (#292 follow-up).  Fires on mount with
  // the initial pointer and on every post-save update.
  $effect(() => {
    ondraftsourcechange?.(currentDraftSource)
  })
  // Pre-warm thumb caches for any attachments seeded by the
  // host (FilesView's "New mail with attachment", reply-with-
  // attachment paths) so the `/` picker is instant on its
  // first open.
  $effect(() => {
    for (const a of initial?.attachments ?? []) {
      prewarmAttachmentThumb({
        bytes: a.data,
        contentType: a.content_type,
        filename: a.filename,
        cacheKey: a.content_id,
      })
    }
  })


  /** Human-readable label attached to every Nextcloud share minted
   *  from this Compose instance (#91).  Used to give each share an
   *  audit trail in the Nextcloud "Shared with others" view —
   *  "shared with bob@…, alice@…" rather than the default
   *  auto-generated name.  Empty when the user hasn't typed any
   *  recipients yet; we hand that through as `null` so Nextcloud's
   *  default naming kicks in.  Truncated at 96 chars because the
   *  OCS label field has a length limit and most share-list UIs
   *  ellipsize anything longer anyway. */
  let shareLabel = $derived.by(() => {
    const recipients = [to, cc, bcc].map((v) => v.trim()).filter(Boolean).join(', ')
    if (!recipients) return ''
    const prefix = 'For: '
    const max = 96
    return recipients.length + prefix.length <= max
      ? `${prefix}${recipients}`
      : `${prefix}${recipients.slice(0, max - prefix.length - 1)}…`
  })

  /** Extra tabs we contribute to the editor's ribbon (#103
   *  follow-up).  Wrapped in a `$derived` because the snippet
   *  symbols aren't bound until after the template has parsed —
   *  declaring this as a plain `let` would capture `undefined`. */
  let composeExtraTabs = $derived<ExtraTab[]>([
    {
      id: 'attach',
      label: 'Attach',
      iconName: 'attachment',
      content: attachTabContent,
    },
    {
      id: 'meetings',
      label: 'Meetings',
      iconName: 'meetings',
      content: meetingsTabContent,
    },
    // #57 — End-to-end encryption tab.  Houses the encrypt toggle,
    // passphrase prompt, and the per-account key status hint so the
    // user can manage encryption in a dedicated surface instead of
    // crowding the Send actions row.
    {
      id: 'encryption',
      label: 'Encryption',
      iconName: 'encrypted',
      content: encryptionTabContent,
    },
    // #416 — per-send options tab.  Currently just the read-receipt
    // request toggle; future per-send switches land here rather
    // than crowding the Send actions row.
    {
      id: 'options',
      label: 'Options',
      iconName: 'settings',
      content: optionsTabContent,
    },
  ])

  /** Shares minted from this Compose during the current draft.
   *  We hold onto each one's `id` + `ncId` so when the recipient
   *  fields change *after* the share has been created, an effect
   *  below can re-PUT the new label.  Otherwise the audit trail
   *  in Nextcloud's "Shared with others" list freezes whatever
   *  the recipients were when the user clicked Share. */
  let createdShares = $state<ShareLink[]>([])

  // Debounced label-update effect: when `shareLabel` changes AND we
  // already have minted shares, push the new label.  Debounced so
  // typing the recipient list doesn't hammer the OCS endpoint —
  // 800ms is comfortable for "user has stopped typing" on a To line.
  $effect(() => {
    // Track the dependencies explicitly so Svelte re-runs the effect
    // when either side changes.
    const label = shareLabel
    const shares = createdShares
    if (shares.length === 0) return
    const handle = setTimeout(() => {
      for (const s of shares) {
        api.nextcloud.updateNextcloudShareLabel({
          ncId: s.ncId,
          shareId: s.id,
          label,
        }).catch((e) => {
          console.warn('update_nextcloud_share_label failed for share', s.id, e)
        })
      }
    }, 800)
    return () => clearTimeout(handle)
  })

  // Whether the Nextcloud file picker modal is mounted. Picker is lazy
  // so we don't hit `get_nextcloud_accounts` / PROPFIND until the user
  // actually clicks "Attach from Nextcloud".
  let showNcPicker = $state(false)
  // Separate flag for the *image* flow. Same `NextcloudFilePicker`
  // component but the `onpicked` handler differs: instead of
  // appending bytes to the attachments list, we base64-encode them
  // into a `data:` URL and insert as an inline `<img>`. Kept as a
  // distinct boolean so the two pickers can never be open at once
  // and neither flow silently steals the other's result.
  let showNcImagePicker = $state(false)
  // Imperative handle into the rich-text editor — populated once the
  // editor mounts. We use it to append Nextcloud share links into the
  // body without disturbing the user's cursor or undo history.
  // `$state` (rather than a plain `let`) is load-bearing here: the
  // signature `$effect` below depends on this becoming non-null to
  // know when to append. With a plain `let`, the effect's first run
  // happens before the child `RichTextEditor`'s `onready` fires, it
  // sees `editorApi` still null and exits — and because plain `let`s
  // aren't tracked, it never re-runs when the handle is finally set.
  // Making it `$state` subscribes the effect to the assignment.
  let editorApi = $state<EditorApi | null>(null)

  /** The exact signature HTML currently embedded in `bodyHtml`.
      `null` means none has been inserted yet — either the user
      has no signature configured, or `initialBodyHtml` ran before
      the accounts list resolved (the signature `$effect` will
      then stamp one in on first frame). Tracked so the From:
      picker can find-and-replace the signature when the user
      switches accounts mid-compose without clobbering content
      they've typed around it. Declared above the `bodyHtml`
      state so `initialBodyHtml` can write to it during its
      synchronous `$state` init. */
  let insertedSignatureHtml: string | null = null

  // The editor content as HTML — kept in sync via the RichTextEditor's
  // onchange callback. The initial body (from reply/forward/draft) is
  // plain text, so we convert newlines to <br> for the WYSIWYG view.
  // svelte-ignore state_referenced_locally
  let bodyHtml = $state(initialBodyHtml())

  // ── Attachment-mention warning (#250) ────────────────────────
  // When the user writes "attachment" / "Anhang" / "anbei" /
  // similar in the body but hasn't actually attached a file, we
  // surface a small warning banner above the editor.  Goes away
  // automatically once a file is attached, or when the user
  // dismisses it explicitly.  Per-Compose-instance state — a
  // fresh draft starts with the dismissal cleared so a previous
  // draft's "I don't care" doesn't leak across.
  let attachmentMentionDismissed = $state(false)
  /** Plain-text projection of `bodyHtml` for the mention
   *  detector.  Two reply-quote shapes have to be removed
   *  *structurally* before scanning, since neither is "the
   *  user's own new text" — finding "attached" inside a
   *  quoted thread we're replying to should never fire the
   *  warning:
   *
   *    1. `<div data-unkai-block="quoted-history">…</div>` —
   *       the wrapper Compose stamps around the quoted
   *       original message on reply / forward.  Wraps a
   *       multi-paragraph block, so the closing `</div>` is
   *       far away from the opener and a regex can't match
   *       it reliably.
   *    2. `<blockquote>…</blockquote>` — the standard HTML
   *       reply-quote, used when the user pastes / quotes
   *       text manually via the editor's blockquote button.
   *
   *  We use DOMParser (browser-native, no dep) to walk the
   *  tree and remove the matching elements, then take the
   *  remaining text content.  Newlines are inserted at
   *  natural block boundaries so the mention detector's
   *  word-boundary regex doesn't accidentally bridge two
   *  paragraphs into one match.  */
  function bodyToPlainTextForMentionCheck(html: string): string {
    if (!html) return ''
    try {
      const doc = new DOMParser().parseFromString(html, 'text/html')
      doc
        .querySelectorAll('div[data-unkai-block="quoted-history"], blockquote')
        .forEach((el) => el.remove())
      // Inject `\n` at block-element boundaries before grabbing
      // textContent, so a paragraph break in the source HTML
      // becomes a newline in the plain-text output.
      doc.querySelectorAll('br').forEach((el) => el.replaceWith(doc.createTextNode('\n')))
      doc
        .querySelectorAll('p, div, li, tr, h1, h2, h3, h4, h5, h6')
        .forEach((el) => el.append(doc.createTextNode('\n')))
      return (doc.body.textContent ?? '').trim()
    } catch {
      // DOMParser is part of the standard Web platform but
      // some test / non-browser harnesses don't ship it.  Fall
      // back to the raw HTML so the detector still gets to
      // run; the worst case is a stale-quoted-text false
      // positive in that environment, which is strictly
      // better than crashing the editor.
      return html
    }
  }
  const showAttachmentMentionWarning = $derived(
    !attachmentMentionDismissed
      && attachments.length === 0
      && mentionsAttachment(bodyToPlainTextForMentionCheck(bodyHtml)),
  )

  // Cards (Talk + meeting + quoted-history) all live IN the
  // editor's HTML body (#195 follow-up²). The RichTextEditor's
  // `UnkaiBlock` Tiptap extension recognises every
  // `<div data-unkai-block="…">` wrapper and renders it via a
  // NodeView so the styled markup survives schema parsing.
  // The chrome carries no `<img>` (we tried both a remote URL
  // and an inline data URI; mail clients ate both), so the
  // submit pipeline doesn't need any URL rewriting — what's in
  // the editor is what the recipient gets.
  function bodyHtmlForSubmission(): string {
    return bodyHtml
  }

  /** Build the editor's starting HTML.  Layout for replies and
      composes that carry an invite card / quote:

         1. two empty paragraphs — the user's cursor lands here,
            so there's always room to type at the top
         2. signature — sits above the cards so the user's name
            attaches to the new content, not to the recipient's
            quoted thread at the bottom
         3. invite cards (meeting / Talk)
         4. Nextcloud share-link block (when the user picked
            files in the in-Compose picker, same shape the
            `onlinks` callback emits)
         5. body — plain-text reply or the styled
            `<div data-unkai-block="quoted-history">` for replies

      Drafts re-opened from the Drafts folder skip steps 1+2 —
      the saved HTML already contains whatever the user had at
      the time, so we render that verbatim rather than
      double-stamping breaklines or a signature. */
  function initialBodyHtml(): string {
    if (initial?.draftSource) {
      // Saved draft body already carries the signature from the
      // user's previous save — pin `insertedSignatureHtml` to the
      // current account's signature so the late-load `$effect`
      // below knows "the signature is already there, don't splice
      // another one in".  Without this pin, every edit/save round-
      // trip would stack a fresh signature on top of the prior
      // one because the effect's `insertedSignatureHtml === null`
      // branch would re-stamp on every re-open (#292 follow-up).
      // Mirrors the `skipSignatureInsert` else-branch below.
      const embeddedSig = signatureBlock(
        (accounts.find((a) => a.id === accountId) ?? accounts[0])?.signature,
      )
      if (embeddedSig) insertedSignatureHtml = embeddedSig
      return textToHtml(body)
    }

    let html = textToHtml(body)
    const esc = (s: string) =>
      s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')

    let lead = '<p></p><p></p>'

    // `bodyAboveSignature` flips the layout for user-authored
    // seeds (e.g. NotesView's "Send as mail"): the body becomes
    // part of the lead, before the signature, and `html` is
    // emptied so the trailing concat doesn't double-stamp it.
    // Default path leaves `body` at the bottom (replies / forwards
    // / quoted history).
    if (initial?.bodyAboveSignature && html) {
      lead += html
      html = ''
    }

    // Integration blocks first — meeting invite, Talk link, NC
    // file links.  These read as "what I'm sending you" content,
    // so the signature belongs *after* them: it signs off the
    // whole message including the cards, not just the empty
    // typing space.  Reply / "Respond with meeting" flows
    // depend on the meeting card landing above the signature
    // (the signature is the bottom of the user's content).
    if (initial?.meetingInvite) lead += meetingInviteHtml(initial.meetingInvite)
    if (initial?.talkLink) lead += talkInviteHtml(initial.talkLink)
    if (initial?.formLink) lead += formInviteHtml(initial.formLink)
    if (initial?.nextcloudLinks && initial.nextcloudLinks.length > 0) {
      const items = initial.nextcloudLinks
        .map((l) => `<p>🔗 <a href="${l.url}">${esc(l.filename)}</a></p>`)
        .join('')
      lead += `<p><strong>Shared via Nextcloud:</strong></p>${items}`
    }

    // Signature: best-effort grab of the active account at init
    // time so replies open with the user's name already attached.
    // If the account list hasn't loaded yet, we skip and let the
    // signature `$effect` append on first frame instead.
    //
    // `skipSignatureInsert` (#276) opts out entirely — set on the
    // edit-from-outbox path because the queued body already
    // carries the signature from the original send.  We also
    // pin `insertedSignatureHtml` to the embedded signature so
    // the late-load `$effect` doesn't try to add a second one
    // when the accounts list resolves.
    if (!initial?.skipSignatureInsert) {
      const initSig = signatureBlock(
        (accounts.find((a) => a.id === accountId) ?? accounts[0])?.signature,
      )
      if (initSig) {
        lead += initSig
        insertedSignatureHtml = initSig
      }
    } else {
      const embeddedSig = signatureBlock(
        (accounts.find((a) => a.id === accountId) ?? accounts[0])?.signature,
      )
      if (embeddedSig) insertedSignatureHtml = embeddedSig
    }

    return lead + html
  }

  /** Insert (or swap) the active account's signature when the editor
      is live and `fromAccount` is settled. The signature for the
      initial fromAccount is normally baked in at init time by
      `initialBodyHtml` (see step 2 of its layout); this effect
      handles the two cases that init can't:

        1. The accounts list hadn't loaded when `initialBodyHtml`
           ran, so no signature got stamped — first valid
           `fromAccount` triggers an insert at the start of the
           body so the layout still reads "breaklines → signature
           → cards → quote".
        2. The user picks a different From: account after the
           editor's already up — we find the previously-inserted
           signature anywhere in the body and splice in the new
           one (the original tail-only check broke once signature
           moved out of the trailing position into the middle of
           the document). */
  $effect(() => {
    if (!editorApi || !fromAccount) return
    const nextSig = signatureBlock(fromAccount.signature)

    if (insertedSignatureHtml === null) {
      if (!nextSig) return
      // Splice the signature into the lead.  Layout target:
      //   <p></p><p></p>            ← empty typing area
      //   [meeting / talk / NC integration blocks]
      //   [signature]                ← here
      //   [quoted reply / body]
      //
      // Prefer the position right BEFORE the quoted-history
      // wrapper — that pins the signature after any integration
      // cards the user is sending.  Fall back to the position
      // right after the empty paragraphs (correct for fresh
      // composes with no quote and no integrations).  Last
      // resort: appendHtml when the body shape is unfamiliar
      // (e.g. an opened draft we can't reason about).
      const leadIdx = bodyHtml.indexOf('<p></p><p></p>')
      if (leadIdx !== -1) {
        const afterLead = leadIdx + '<p></p><p></p>'.length
        const quoteIdx = bodyHtml.indexOf(
          '<div data-unkai-block="quoted-history"',
          afterLead,
        )
        const insertAt = quoteIdx !== -1 ? quoteIdx : afterLead
        const replaced =
          bodyHtml.slice(0, insertAt) + nextSig + bodyHtml.slice(insertAt)
        editorApi.setHtml(replaced)
        bodyHtml = replaced
      } else {
        editorApi.appendHtml(nextSig)
      }
      insertedSignatureHtml = nextSig
      return
    }

    if (nextSig === insertedSignatureHtml) return

    // Account changed (or the user edited their signature in
    // settings while compose was open).  Find the previously-
    // inserted signature anywhere in the body and replace it.
    // Falling back to no-op when the user has clearly edited
    // around it (the substring is gone) is safer than trying to
    // guess a new insertion point.
    const idx = bodyHtml.indexOf(insertedSignatureHtml)
    if (idx === -1) return
    const replaced =
      bodyHtml.slice(0, idx) +
      nextSig +
      bodyHtml.slice(idx + insertedSignatureHtml.length)
    editorApi.setHtml(replaced)
    bodyHtml = replaced
    insertedSignatureHtml = nextSig || null
  })

  /** Render a per-account signature as the standard `-- ` separator
      followed by the user's body. Returns `''` when there's no
      signature configured so callers can append unconditionally.

      Two storage shapes are supported (#248):
      - **HTML** — produced by the rich-text signature editor in
        AccountSettings.  Passes through verbatim with the
        separator on its own line so the recipient's mail client
        can collapse the trailing block as a quoted reply.
      - **Plain text** — the legacy shape from before #248.  We
        HTML-escape, convert newlines to `<br>`, and prepend the
        separator.  Detection is a generic `<[a-z]…>` check;
        any tag-shaped substring picks the HTML branch. */
  function signatureBlock(sig: string | null | undefined): string {
    const text = (sig ?? '').trim()
    if (!text) return ''
    const looksLikeHtml = /<[a-z][\s\S]*>/i.test(text)
    if (looksLikeHtml) {
      // RFC 3676 separator on its own paragraph above the rich
      // body so it still survives the standard reply-quote
      // collapse rules.
      return `<p>-- </p>${text}`
    }
    const esc = (s: string) =>
      s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')
    const lines = text.split('\n').map(esc).join('<br>')
    return `<p>-- <br>${lines}</p>`
  }
  // svelte-ignore state_referenced_locally
  let showCcBcc = $state(!!cc || !!bcc)

  /** Naively convert plain text (with newlines) into minimal HTML. */
  function textToHtml(text: string): string {
    if (!text) return ''
    // If it already looks like HTML (from a draft/forward), return as-is.
    if (/<[a-z][\s\S]*>/i.test(text)) return text
    // Escape & < > so they render literally, then convert line breaks.
    return text
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/\n/g, '<br>')
  }

  /** Strip HTML tags to produce a plain-text fallback for `body_text`.
   *
   * `textContent` alone loses all line structure because it ignores
   * block boundaries and void elements. We pre-process the HTML to
   * insert `\n` at every meaningful break point before stripping, so
   * paragraphs and line breaks survive as plain-text newlines.
   */
  function htmlToText(html: string): string {
    const tmp = document.createElement('div')
    tmp.innerHTML = html
      .replace(/<br\s*\/?>/gi, '\n')
      .replace(/<\/p>/gi, '\n')
      .replace(/<\/div>/gi, '\n')
      .replace(/<\/li>/gi, '\n')
      .replace(/<\/tr>/gi, '\n')
    return (tmp.textContent ?? tmp.innerText ?? '')
      .replace(/\n{3,}/g, '\n\n')
      .trim()
  }

  /** Turn a Tauri-IPC byte array (`number[]`) into a `data:` URL
   *  the editor can embed as an `<img src>`. We route through a
   *  `Blob` + `FileReader` rather than `btoa(...)` so large images
   *  don't blow the JS stack on the `String.fromCharCode(...bytes)`
   *  apply-size limit, and the browser handles the base64 encode
   *  natively. Returns a promise because `FileReader` is async. */
  function bytesToDataUrl(bytes: number[], mime: string): Promise<string> {
    const blob = new Blob([new Uint8Array(bytes)], { type: mime })
    return new Promise((resolve, reject) => {
      const r = new FileReader()
      r.onload = () => resolve(r.result as string)
      r.onerror = () => reject(r.error)
      r.readAsDataURL(blob)
    })
  }

  let sending = $state(false)
  // End-to-end encryption toggle (#57).  When true, the send IPC
  // sets `encryption_mode = "pgp"` and `signing_enabled = true` on
  // the OutgoingEmail payload and prompts the user for their PGP
  // passphrase — pre-send modal below.  Defaults off so plaintext
  // sends from accounts without a key are untouched; the
  // `encryptByDefault` flag on `initial` (#341 — Reply to an
  // encrypted message) pre-flips it so the user doesn't have to
  // click the Encryption tab toggle on every reply in a secured
  // thread.
  // svelte-ignore state_referenced_locally
  let encryptEnabled = $state(initial?.encryptByDefault === true)
  // Sign-only toggle (#341 — `multipart/signed` outbound).  Mutually
  // exclusive with `encryptEnabled` because "encrypt" already implies
  // a signature inside the encryption envelope — picking both would
  // be redundant and would force the UI to clarify which mode wins.
  // The two toggles share the passphrase prompt and the keychain
  // auto-unlock path: both unlock the same account private key.
  let signOnlyEnabled = $state(false)
  // #338 — which crypto stack the Encrypt / Sign toggles drive.  The
  // toggles themselves are stack-neutral ("encrypt" / "sign"); this
  // picks PGP vs S/MIME.  Defaults to 'pgp'; the per-account effect
  // below flips it to 'smime' for an account that only has an S/MIME
  // certificate, so a single-stack account never sees the switch.
  let cryptoStack = $state<'pgp' | 'smime'>('pgp')
  /** Whether the From account has a usable private identity in each
   *  stack — drives both the default `cryptoStack` and whether the
   *  PGP | S/MIME switch is offered at all. */
  let pgpKeyAvailable = $state(false)
  let smimeCertAvailable = $state(false)
  /** Only offer the stack switch when the account could plausibly use
   *  either stack; otherwise the toggles silently drive the one that
   *  is configured (back-compat with the PGP-only UX). */
  const bothStacksAvailable = $derived(pgpKeyAvailable && smimeCertAvailable)
  /** A passphrase (to unlock our own private key) is needed for any
   *  PGP mode and for S/MIME sign-only.  S/MIME *encrypt* uses only
   *  the recipients' public certs, so it needs no passphrase. */
  const needsPassphrase = $derived(
    cryptoStack === 'smime' ? signOnlyEnabled : encryptEnabled || signOnlyEnabled,
  )
  // Inline passphrase entry shown when the user clicks Send with
  // encryption on.  Cleared on submit and on cancel so a freshly-
  // opened Compose never inherits a stale passphrase.
  let pgpPassphrase = $state('')

  // Read-receipt request toggle (#416, RFC 8098).  When on, the
  // backend stamps `Disposition-Notification-To:` with the sender's
  // own address and tracks the sent Message-ID so an incoming
  // receipt can be matched back and shown as status on the sent
  // mail.  Defaults off per message — receipts are an explicit ask,
  // and most recipients' clients let them decline anyway.
  let requestReadReceipt = $state(false)

  // Delivery-confirmation request toggle (#461, RFC 3461 DSN).
  // When on, the send path asks the mail server for a delivery
  // status notification per recipient (NOTIFY=SUCCESS,FAILURE on
  // the SMTP envelope; the same parameters on a JMAP submission).
  // Unlike the read receipt above, the answer comes from the
  // *server* once the mail lands in the recipient's mailbox — not
  // from the recipient's client — but it's equally best-effort:
  // servers that don't implement DSN deliver the mail without a
  // report, so the toggle never blocks a send.
  let requestDeliveryReceipt = $state(false)

  // #341 — when the sending account has opted into "Unlock
  // automatically" we hide the inline passphrase input entirely
  // and let the backend resolve the passphrase from the OS
  // keychain at send time.  Refreshed reactively whenever
  // `fromAccountId` changes (the From dropdown) so switching
  // between an opt-in and opt-out account immediately surfaces
  // the right UI.  Defaults to `false` so the historic "type your
  // passphrase" path stays visible until we know otherwise.
  let autoUnlockForCompose = $state(false)

  // #338 — probe which crypto stacks the From account has configured
  // so we can offer the PGP | S/MIME switch (and default to the one
  // that's set up).  Both probes are best-effort; a failure just
  // leaves that stack marked unavailable.  Guarded against the From
  // dropdown changing mid-flight by re-checking `fromAccountId`.
  $effect(() => {
    const id = fromAccountId
    if (!id) {
      pgpKeyAvailable = false
      smimeCertAvailable = false
      return
    }
    void (async () => {
      let hasPgp = false
      let hasSmime = false
      try {
        const s = await api.crypto.pgpGetAccountKeyStatus({
          accountId: id,
        })
        hasPgp = s?.has_key === true
      } catch (e) {
        console.warn('pgp_get_account_key_status failed', e)
      }
      try {
        const s = await api.crypto.smimeGetAccountCertStatus({
          accountId: id,
        })
        hasSmime = s?.has_cert === true
      } catch (e) {
        console.warn('smime_get_account_cert_status failed', e)
      }
      if (fromAccountId !== id) return
      pgpKeyAvailable = hasPgp
      smimeCertAvailable = hasSmime
      // Default to whichever single stack is configured so a one-stack
      // account never has to touch the (hidden) switch.  Both-or-
      // neither leaves the current choice / the 'pgp' default intact.
      if (hasSmime && !hasPgp) cryptoStack = 'smime'
      else if (hasPgp && !hasSmime) cryptoStack = 'pgp'
    })()
  })

  // #341 / #338 — reflect the per-account "Unlock automatically"
  // opt-in for the *currently selected stack*: PGP and S/MIME each
  // have their own keychain entry, so the affordance has to re-probe
  // when either the account or the stack changes.  Guard the
  // assignment behind the same id + stack check so a late response
  // can't overwrite the freshly-fetched state.
  $effect(() => {
    const id = fromAccountId
    const stack = cryptoStack
    if (!id) {
      autoUnlockForCompose = false
      return
    }
    const probe =
      stack === 'smime'
        ? api.crypto.smimeHasUnlockAutomatically
        : api.crypto.pgpHasUnlockAutomatically
    void probe({ accountId: id })
      .then((on) => {
        if (fromAccountId === id && cryptoStack === stack) autoUnlockForCompose = on
      })
      .catch(() => {
        if (fromAccountId === id && cryptoStack === stack) autoUnlockForCompose = false
      })
  })
  /** `true` once the user has clicked Send with encryption on but
   *  before they've supplied the passphrase.  Drives the inline
   *  passphrase prompt block (rendered just above the Send
   *  button). */
  let awaitingPassphrase = $state(false)

  // #341 — when the parent pre-enabled encryption (reply to an
  // encrypted message), pull the passphrase input into focus once
  // the ribbon's Encryption tab has mounted it.  `untrack` on the
  // prop read so the effect runs once on first paint rather than
  // re-triggering whenever the parent's `initial` object identity
  // changes (e.g. recovery from a background-send failure that
  // reopens Compose pre-filled).  The DOM lookup is by id rather
  // than `bind:this` because the input lives inside a snippet that
  // mounts behind the editor's tab strip — the binding wouldn't
  // resolve until the snippet body actually rendered, which is
  // exactly what `requestAnimationFrame` waits out.
  $effect(() => {
    if (!untrack(() => initial?.encryptByDefault)) return
    const raf = requestAnimationFrame(() => {
      const el = document.getElementById('pgp-passphrase-input')
      if (el instanceof HTMLInputElement) {
        el.focus()
      }
    })
    return () => cancelAnimationFrame(raf)
  })

  // ── Per-recipient key status (#341) ─────────────────────────────
  // When encryption is on, look up each To/Cc/Bcc address against
  // the cached `pgp_public_keys` table so a missing key surfaces
  // *before* the user finishes writing the body — saves them from
  // typing a long reply only to hit "no key for X" at Send.  The
  // map keys are the bare lower-cased addresses; values are
  // 'has-key' / 'no-key' / 'checking'.  Cleared the moment the
  // user disables encryption again so a stale "no key" warning
  // doesn't linger on a plaintext draft.
  type RecipientKeyState = 'checking' | 'has-key' | 'no-key'
  let recipientKeyStatus = $state<Map<string, RecipientKeyState>>(new Map())

  /** Deduped lower-cased bare addresses currently in any of the
   *  recipient fields.  Recomputes on every keystroke; the lookup
   *  effect below debounces the actual IPC calls so the user
   *  doesn't pay a roundtrip per character. */
  const encryptionRecipients = $derived.by<string[]>(() => {
    // PGP-only: the cached-key probe and its warning are about the
    // `pgp_public_keys` table.  S/MIME recipient certs land in Chunk 8,
    // so the check stays dark for the S/MIME stack for now.
    if (!encryptEnabled || cryptoStack !== 'pgp') return []
    const seen = new Set<string>()
    for (const piece of [...splitAddrs(to), ...splitAddrs(cc), ...splitAddrs(bcc)]) {
      const bare = bareAddr(piece).toLowerCase()
      if (bare && bare.includes('@')) seen.add(bare)
    }
    return [...seen]
  })

  $effect(() => {
    if (!encryptEnabled || cryptoStack !== 'pgp') {
      recipientKeyStatus = new Map()
      return
    }
    const targets = encryptionRecipients
    if (targets.length === 0) {
      recipientKeyStatus = new Map()
      return
    }
    // Debounce — 400ms after the last typed character feels like
    // "user has paused typing" without the warning chip lagging
    // far behind the To line.  `aborted` guards the post-await
    // writes so a torn-down effect (recipient field edited mid-
    // lookup) doesn't paint stale results.
    let aborted = false
    const handle = setTimeout(() => {
      void (async () => {
        const seeded = new Map<string, RecipientKeyState>()
        for (const addr of targets) {
          const prior = recipientKeyStatus.get(addr)
          if (prior === 'has-key' || prior === 'no-key') {
            seeded.set(addr, prior)
          } else {
            seeded.set(addr, 'checking')
          }
        }
        if (aborted) return
        recipientKeyStatus = seeded
        for (const addr of targets) {
          if (aborted) return
          if (seeded.get(addr) !== 'checking') continue
          try {
            const rows = await api.crypto.pgpGetKeysForEmail({
              email: addr,
            })
            if (aborted) return
            const hit = Array.isArray(rows) && rows.length > 0
            recipientKeyStatus = new Map(recipientKeyStatus).set(
              addr,
              hit ? 'has-key' : 'no-key',
            )
          } catch (e) {
            if (aborted) return
            console.warn('pgp_get_keys_for_email failed for', addr, e)
            recipientKeyStatus = new Map(recipientKeyStatus).set(addr, 'no-key')
          }
        }
      })()
    }, 400)
    return () => {
      aborted = true
      clearTimeout(handle)
    }
  })

  /** Addresses currently flagged as having no cached PGP key.
   *  Drives the warning banner rendered above the Send button. */
  const recipientsWithoutKey = $derived<string[]>(
    encryptionRecipients.filter((a) => recipientKeyStatus.get(a) === 'no-key'),
  )
  // `initialError` seeds the banner when Compose is re-opened
  // after a background send failure (#156).  Cleared by the next
  // `send()` validation pass — the user retrying is the implicit
  // dismissal.  `untrack` so we read the prop's value once at
  // mount without making `error` reactively follow the prop
  // (the parent doesn't update it after open, and Svelte 5's
  // `state_referenced_locally` warns when you naively pipe a
  // prop into a $state initialiser).
  let error = $state(untrack(() => initialError))

  // ── Talk room creation from Compose ────────────────────────
  // The "Add Event" flow used to live here too — it's been removed
  // now that calendar events are created exclusively from
  // CalendarView and Nextcloud's iMIP plugin (NC 30+ Mail Provider)
  // handles outbound invitation mail server-side.  Composing a
  // standalone iMIP attachment from a regular email is a footgun:
  // the event never lands in CalDAV, so RSVPs from attendees can't
  // pair back to anything on the organiser's side.  Talk rooms
  // remain a Compose-side feature — they're a meeting-link helper,
  // not a calendar entry.
  let showTalkModal = $state(false)
  let ncAccountId = $state('')
  /** The Talk room created during this compose session (if any).
      Used solely for body-block injection of the join link — no
      longer threaded into a calendar event from this surface. */
  let createdTalkLink = $state<{ name: string; url: string } | null>(null)
  /** Token of the room behind `createdTalkLink` — needed by
      `add_talk_participant` when we sync recipients back into the
      room on Send. */
  let talkRoomToken: string | null = null
  /** Tracks the room's current public/private state so the
      after-send sync can downgrade to private without an extra
      round-trip when every recipient turned out internal. */
  let talkRoomIsPublic: boolean = false
  /** In-session cache of "is this address an internal NC user?"
      so a recipient typed in both To and Cc only costs a single
      sharees lookup.  `null` value = looked up, no match. */
  type InternalUserHit = { user_id: string; display_name: string }
  const internalLookup = new Map<string, InternalUserHit | null>()
  async function resolveInternal(
    ncId: string,
    addr: string,
  ): Promise<InternalUserHit | null> {
    const key = addr.toLowerCase()
    if (internalLookup.has(key)) return internalLookup.get(key) ?? null
    try {
      const m = await api.nextcloud.findNextcloudUserByEmail({
        ncId,
        email: addr,
      })
      internalLookup.set(key, m ?? null)
      return m ?? null
    } catch (e) {
      console.warn('find_nextcloud_user_by_email failed for', addr, e)
      internalLookup.set(key, null)
      return null
    }
  }
  /** Lower-cased bare addresses we've already POSTed to Talk's
      participant endpoint, so the post-save sync skips them. */
  const talkRoomParticipants = new Set<string>()
  /** Bare addresses the user wants invited to the Talk room but we
      haven't POSTed yet (#86: defer until Send so a discarded draft
      doesn't leak invites).  Compose accumulates these from the
      modal flow; `send()` calls `add_talk_participants` for the lot
      once the mail actually sends.  `cancel()` ignores them — the
      room itself gets DELETEd so any pending invites are moot. */
  let pendingTalkParticipants = $state<string[]>([])
  // (Removed `talkLinkInjected` flag — the previous editor-
  // injection path needed dedupe to avoid duplicate <p>💬 …</p>
  // blocks. With Talk invites now held as `pendingTalkInvite`
  // state and rendered in the preview, re-setting is idempotent,
  // so the flag is dead weight.)

  /** Resolve a Nextcloud account id (cached for the rest of the
      session). Sets `error` and returns null if none configured. */
  async function ensureNextcloudAccount(): Promise<string | null> {
    if (ncAccountId) return ncAccountId
    try {
      // Talk links / file attachments need a real Nextcloud —
      // generic-DAV / local contact sources (#413) don't qualify.
      const accounts = (
        await api.nextcloud.getNextcloudAccounts()
      ).filter(isNextcloudSource)
      if (accounts.length === 0) {
        error = 'Connect a Nextcloud account first (Settings → Nextcloud).'
        return null
      }
      ncAccountId = accounts[0].id
      ncHasForms = accounts[0].capabilities?.forms === true
      return ncAccountId
    } catch (e) {
      error = formatError(e) || 'Failed to load Nextcloud accounts'
      return null
    }
  }

  async function openTalkModal() {
    error = ''
    const id = await ensureNextcloudAccount()
    if (id) showTalkModal = true
  }

  // ── Nextcloud Forms from Compose (#572) ─────────────────────
  // The "Form" button mints a form shell (title + public link) on
  // the server, drops a "Please fill out this form" card into the
  // body right away, and opens the Nextcloud Forms editor in an
  // in-app window so the user adds the questions.  The link goes in
  // *before* the questions exist because the public hash is minted
  // with the share, not with the questions — the recipient only
  // opens it once the mail is sent, by which time the form is
  // built.  A discarded draft deletes the form again (same
  // lifecycle as the Talk room above); Send / Save-draft disarm
  // that cleanup because the mail then carries the link.
  let showFormModal = $state(false)
  /** Capability snapshot of the account `ensureNextcloudAccount`
      picked — the Forms app is optional on a Nextcloud server, so
      the button explains itself instead of failing on the create
      call.  Same gate the IconRail applies to the Forms view. */
  let ncHasForms = false
  let formTitle = $state('')
  let creatingForm = $state(false)
  let formError = $state('')
  /** Form minted during this compose session, for cancel cleanup.
      Nulled out on send / save-draft. */
  let createdFormId: number | null = null

  async function openFormModal() {
    error = ''
    const id = await ensureNextcloudAccount()
    if (!id) return
    if (!ncHasForms) {
      error = m.compose_form_not_installed()
      return
    }
    formTitle = subject.trim()
    formError = ''
    showFormModal = true
  }

  async function createFormFromCompose() {
    if (!ncAccountId || creatingForm) return
    creatingForm = true
    formError = ''
    try {
      const row = await api.nextcloud.createNextcloudForm({
        ncId: ncAccountId,
        title: formTitle.trim(),
      })
      createdFormId = row.id
      const title = row.title.trim() || m.compose_form_untitled()
      // Subject ↔ form-title sync, same rule as the Talk modal:
      // fill an empty subject, never overwrite a typed one.
      if (!subject.trim() && row.title.trim()) subject = row.title
      if (row.public_url) {
        editorApi?.insertAboveSignature(
          formInviteHtml({ title, url: row.public_url }),
        )
      }
      showFormModal = false
      openExternalPopout('form', row.edit_url, {
        title,
        width: 1200,
        height: 800,
      })
    } catch (e) {
      formError = formatError(e) || m.compose_form_create_error()
    } finally {
      creatingForm = false
    }
  }

  function onFormModalKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape' && !creatingForm) {
      e.preventDefault()
      showFormModal = false
    } else if (e.key === 'Enter' && !creatingForm) {
      e.preventDefault()
      void createFormFromCompose()
    }
  }

  // ── Stage-on-send meeting event (#152) ──────────────────────
  // The "Event" button mounts EventEditor in `stage` mode.  On
  // save we cache the editor's draft here; the actual CalDAV
  // create runs only after `send_email` succeeds, so a discarded
  // mail leaves no orphaned event behind.  Talk room (when the
  // user opted in) IS minted up-front because its URL has to
  // embed in the body — Compose's existing cancel-time Talk
  // cleanup (line ~1465) handles rollback automatically because
  // the EventEditor records the new room into the same
  // `talkRoomToken` slot.
  interface StagedMeetingEvent {
    summary: string
    start: string
    end: string
    attendees: string[]
    location?: string | null
    description?: string | null
    calendarId: string
    /** Opaque payload that round-trips into
     *  `create_calendar_event` on send-success — same shape the
     *  editor builds in create mode.  Typed `unknown` because
     *  Compose doesn't need to introspect it. */
    input: unknown
  }
  let stagedEvent = $state<StagedMeetingEvent | null>(null)
  let showEventEditor = $state(false)
  let editorCalendars = $state<CalendarSummary[]>([])
  let editorDraftSeed = $state<{
    calendarId: string
    start: Date
    end: Date
    summary?: string
    attendees?: string[]
    createTalkRoom?: boolean
  } | null>(null)

  /** Round-up helper used to seed a fresh event's start time at
   *  the next half-hour boundary — same convention the
   *  "Respond with meeting" flow in App.svelte uses. */
  function nextHalfHour(d: Date): Date {
    const n = new Date(d)
    n.setSeconds(0, 0)
    const m = n.getMinutes()
    if (m === 0 || m === 30) {
      n.setMinutes(m + 30)
    } else if (m < 30) {
      n.setMinutes(30)
    } else {
      n.setMinutes(0)
      n.setHours(n.getHours() + 1)
    }
    return n
  }

  async function openEventEditor() {
    error = ''
    const ncId = await ensureNextcloudAccount()
    if (!ncId) return
    let cals: CalendarSummary[] = []
    try {
      cals = await api.calendar.getCachedCalendars({ ncId })
    } catch (e) {
      error = formatError(e) || 'Failed to load calendars'
      return
    }
    const visible = cals.filter((c) => !c.hidden)
    if (visible.length === 0) {
      error = 'No writable calendars found on your Nextcloud account.'
      return
    }
    let initialCalendarId = visible[0].id
    try {
      const s = await api.settings.getAppSettings()
      if (s.default_calendar_id && visible.some((c) => c.id === s.default_calendar_id)) {
        initialCalendarId = s.default_calendar_id!
      }
    } catch {
      // Best-effort — fall back to first visible calendar.
    }
    const start = nextHalfHour(new Date())
    const end = new Date(start.getTime() + 30 * 60 * 1000)

    editorCalendars = visible
    editorDraftSeed = {
      calendarId: initialCalendarId,
      start,
      end,
      summary: subject.trim() || undefined,
      attendees: recipients(),
      // Auto-mint Talk room on open — same default as the
      // "Respond with meeting" flow in App.svelte.  Compose-
      // initiated meetings almost always want a join link in
      // the email body, so opting in by default matches the
      // common case; the user can untick the box inside
      // EventEditor if they don't want one.
      createTalkRoom: true,
    }
    showEventEditor = true
  }

  function onEventEditorClose() {
    showEventEditor = false
    editorDraftSeed = null
  }

  function onEventEditorSaved(saved?: SavedEvent) {
    showEventEditor = false
    editorDraftSeed = null
    if (!saved || !saved.input || !saved.calendarId) return
    // Hand-off the Talk room (if EventEditor minted one) into
    // Compose's own cleanup slots so Discard rolls it back
    // exactly the same way the in-Compose Talk button does.
    if (saved.talkRoomToken && saved.talkRoomNcId) {
      talkRoomToken = saved.talkRoomToken
      ncAccountId = saved.talkRoomNcId
      const isUrl = /^https?:\/\//i.test((saved.location ?? '').trim())
      if (isUrl) {
        createdTalkLink = {
          name: saved.summary || '(meeting)',
          url: saved.location!.trim(),
        }
      }
    }
    stagedEvent = {
      summary: saved.summary,
      start: saved.start,
      end: saved.end,
      attendees: saved.attendees,
      location: saved.location ?? null,
      description: saved.description ?? null,
      calendarId: saved.calendarId,
      input: saved.input,
    }
    // Render the meeting card into the body so the recipient
    // sees an inline summary.  Splits Talk URL out of `location`
    // the same way App.svelte's "Respond with meeting" handler
    // does — keeps the styled "Join Talk meeting" CTA rendering
    // when the user opted into Talk.
    const loc = (saved.location ?? '').trim()
    const isUrl = /^https?:\/\//i.test(loc)
    const invite: MeetingInvite = {
      summary: saved.summary,
      start: saved.start,
      end: saved.end,
      location: isUrl ? null : loc || null,
      description: saved.description ?? null,
      talkUrl: isUrl ? loc : null,
    }
    // The editor walks its own ProseMirror doc to find the top
    // of the signoff region; new cards stack above any existing
    // ones so a later insert isn't buried below a previously
    // dropped block (#320 + follow-up).
    editorApi?.insertAboveSignature(meetingInviteHtml(invite))
  }

  /** Combined To + Cc list as bare/RFC-formatted address strings,
      ready to seed CreateTalkRoomModal / EventEditor's attendee inputs. */
  function recipients(): string[] {
    return [...splitAddrs(to), ...splitAddrs(cc)]
  }

  /** Insert a Talk invite card into the editor body when the
      user creates a Talk room mid-compose.  Lands the card at
      the top of the signoff region, above any existing
      integration cards so the newest insert is the most visible
      (#320 + follow-up).  The card is parsed by the editor's
      `UnkaiBlock` extension into an atom node, so a single
      Backspace deletes the whole thing if the user changes
      their mind. */
  function injectTalkBlock(link: { name: string; url: string }) {
    editorApi?.insertAboveSignature(talkInviteHtml(link))
  }

  function onTalkRoomCreated(room: TalkRoom, participants: string[]) {
    createdTalkLink = { name: room.display_name, url: room.web_url }
    talkRoomToken = room.token
    // Subject ↔ Talk-room name sync.  The modal pre-fills its
    // "Room name" field from `subject` already, so the
    // subject-filled-first case lands correctly server-side.  When
    // the user opened the modal with an empty subject and typed a
    // room name there, copy it back into the subject so the
    // outgoing mail isn't subject-less.  We only auto-fill — we
    // never overwrite a subject the user already typed (that would
    // clobber a deliberate "subject != room name" choice).
    if (!subject.trim() && room.display_name.trim()) {
      subject = room.display_name
    }
    // The modal is mounted with `deferParticipants={true}`, so the
    // Talk room itself was minted empty.  Stash the entered list
    // here; `send()` POSTs them to Talk once the mail actually goes
    // out.  Cancel-as-discard wipes the room (and these invites
    // along with it), so `pendingTalkParticipants` is the audit
    // trail for "what we said we'd invite".
    for (const p of participants) {
      const k = bareAddr(p).toLowerCase()
      if (k && !talkRoomParticipants.has(k)) {
        pendingTalkParticipants = [...pendingTalkParticipants, p]
      }
    }
    // Keep the mail recipients in sync with the Talk invite: any
    // address the user typed into the modal that wasn't already on
    // To/Cc/Bcc gets added to To.
    mergeIntoRecipients(participants)
    // Talk button is a "share this room now" gesture so the body
    // block goes in immediately.  The Add-Event auto-create path
    // bypasses this callback (uses `createTalkRoomSilently`) so its
    // block can be deferred until the event is saved.
    injectTalkBlock(createdTalkLink)
  }

  /**
   * Create a Talk room without going through CreateTalkRoomModal —
   * used by the Add-Event path so the auto-created room's URL is
   * available to prefill the event's URL field. The body block is
   * **not** injected here; that happens after the event is saved
   * (per the user-facing "after the event is saved, add the talk
   * link to the mail body" semantics).
   */
  async function createTalkRoomSilently() {
    const id = ncAccountId
    if (!id) return
    const seen = new Set<string>()
    const dedupd: { kind: 'email'; value: string }[] = []
    for (const r of recipients()) {
      const addr = bareAddr(r)
      if (!addr) continue
      const k = addr.toLowerCase()
      if (seen.has(k)) continue
      seen.add(k)
      dedupd.push({ kind: 'email', value: addr })
    }
    const room = await api.talk.createTalkRoom({
      ncId: id,
      // Talk requires a non-empty name. Fall back to a generic label
      // when the user hasn't set a subject yet — they can rename in
      // Nextcloud later.
      roomName: subject.trim() || '(meeting)',
      // #86: defer participant invites until Send.  The room is
      // minted empty here; the recipient list rides along in
      // `pendingTalkParticipants` so `send()` can flush the lot once
      // the mail actually goes out.
      participants: [],
      // #124: mint as public so externals can join via the link in
      // the body.  The send-time sync downgrades to private once we
      // confirm every recipient is an internal NC user (mirrors
      // EventEditor's policy — same UX in both surfaces).
      roomType: 3,
    })
    createdTalkLink = { name: room.display_name, url: room.web_url }
    talkRoomToken = room.token
    talkRoomIsPublic = true
    for (const p of dedupd) {
      const k = p.value.toLowerCase()
      if (!talkRoomParticipants.has(k) && !pendingTalkParticipants.some((x) => bareAddr(x).toLowerCase() === k)) {
        pendingTalkParticipants = [...pendingTalkParticipants, p.value]
      }
    }
  }


  /** Persist the current compose state to the account's IMAP Drafts
      folder via `save_draft` on the backend. The draft lands in the
      Drafts mailbox (visible across devices); the compose modal then
      closes. `sending` gates the button so a second click mid-flight
      doesn't double-APPEND the same draft. */
  async function saveDraft() {
    error = ''
    sending = true
    try {
      await persistDraftToImap()
      // Disarm the share-cleanup branch in cancel() (#193): the
      // draft we just persisted has the share URLs baked into its
      // body, so the user expects them to keep working when they
      // resume the draft later.  Without this, closing the modal
      // after Save Draft would call cancel() (no — onclose() is
      // direct here, but matching the send() pattern keeps the
      // disarm idiom consistent in case the close path changes).
      createdShares = []
      createdFormId = null
      onclose()
    } catch (e: any) {
      error = formatError(e) || 'Failed to save draft'
    } finally {
      sending = false
    }
  }

  /** Save-then-minimise (#292).  Same backend call as `saveDraft`
   *  but doesn't run `onclose` afterwards — the Compose stays
   *  mounted (display:none from the `minimized` prop the parent
   *  flips) so the user can keep editing on restore.  We disarm
   *  the share-cleanup branch on success for the same reason
   *  `saveDraft` does: the persisted draft references the share
   *  URLs, so they must keep working until the user explicitly
   *  closes the compose.
   *
   *  Errors don't surface a banner — by the time this fires the
   *  modal is already hidden behind the minimize.  We log them to
   *  the console and leave the in-memory draft intact so the user
   *  can restore and retry. */
  async function minimizeAndSave() {
    // Trigger the hide first so the user gets instant feedback —
    // the persist runs in the background.  Calling `onminimize`
    // before the await means the modal closes before the IMAP
    // round-trip rather than after it.
    onminimize?.()
    try {
      await persistDraftToImap()
      // Same disarm rationale as `saveDraft`: the persisted copy
      // references any minted shares, so a later cancel() must
      // not nuke them.
      createdShares = []
      createdFormId = null
    } catch (e: any) {
      console.warn(
        'save_draft on minimize failed (in-memory draft preserved):',
        e,
      )
    }
  }

  /** APPEND the current Compose state to the user's Drafts folder
   *  and update `currentDraftSource` with the new (folder, uid) so
   *  the next save can EXPUNGE this copy via `replaceSource`.
   *
   *  `replaceSource` lets the backend APPEND + EXPUNGE in a single
   *  IMAP session — critical for "edit an existing draft" because
   *  two separate commands were sometimes leaving the original
   *  copy behind (server hadn't flushed the APPEND before the
   *  DELETE ran on a fresh connection). Letting the backend batch
   *  the two also guarantees APPEND and DELETE target the *same*
   *  folder (the one the user opened the draft from), even on
   *  servers where `pick_drafts_folder` would otherwise choose a
   *  different `\Drafts`-attributed mailbox than the one the user
   *  is looking at.
   *
   *  The backend returns the SEARCH-discovered UID of the newly-
   *  APPENDed message; a `null` uid means we couldn't find it (no
   *  Message-ID in the raw, SEARCH failed, server hasn't indexed
   *  yet) and the caller should accept that the next save will
   *  leave a duplicate.  Throws on any backend error — callers
   *  decide how to surface it. */
  async function persistDraftToImap(): Promise<void> {
    // Coalesce against any concurrent persist so two near-simultaneous
    // saves don't both try to APPEND + DELETE the same source UID
    // (the second would hit a 'isn't in folder' error after the first
    // already expunged it).  Also lets `send()` await the in-flight
    // persist before reading `currentDraftSource` so the snap can't
    // capture an about-to-be-stale UID.
    if (persistPromise) {
      await persistPromise
    }
    persistPromise = persistDraftToImapInner()
    try {
      await persistPromise
    } finally {
      persistPromise = null
    }
  }

  async function persistDraftToImapInner(): Promise<void> {
    const src = currentDraftSource
    // Optimistically tell the parent the old Drafts row is gone
    // BEFORE the IMAP roundtrip — without this the mail-list's
    // `mergeEnvelopes` keeps the soon-to-be-deleted UID visible
    // until the eventual sync evicts it, and the user briefly sees
    // (and can click!) both the old and new copies in the Drafts
    // folder (#292 follow-up).  Backend's tombstone covers the
    // cache side; this covers the in-memory list.  If the save
    // ultimately fails, the row reappears on the next sync /
    // refresh from the backend's tombstone-clear path.
    if (src) ondraftexpunged?.(src)
    const result = await api.compose.saveDraft(
      {
        accountId: src?.accountId ?? fromAccountId,
        email: {
          from: fromHeader,
          to: splitAddrs(to),
          cc: splitAddrs(cc),
          bcc: splitAddrs(bcc),
          reply_to: null,
          subject,
          body_text: htmlToText(bodyHtmlForSubmission()),
          body_html: bodyHtmlForSubmission() || null,
          attachments,
        },
        replaceSource: src ? { folder: src.folder, uid: src.uid } : null,
      },
    )
    // Update the pointer for the next save.  `result.uid === null`
    // means SEARCH didn't find the new copy; clear `currentDraftSource`
    // so the next save APPENDs fresh rather than re-deleting the
    // *old* UID (which is now gone — the server already EXPUNGEd
    // it as part of this save).
    if (result.uid !== null) {
      currentDraftSource = {
        accountId: src?.accountId ?? fromAccountId,
        folder: result.folder,
        uid: result.uid,
      }
    } else {
      currentDraftSource = null
    }
  }

  // Split a comma/semicolon-separated address list into trimmed addresses.
  function splitAddrs(s: string): string[] {
    return s
      .split(/[,;]/)
      .map((a) => a.trim())
      .filter(Boolean)
  }

  /** Strip an `"Name" <addr>` wrapper down to the bare address. Same
      parser shape the EventEditor / CreateTalkRoomModal use. */
  function bareAddr(piece: string): string {
    const trimmed = piece.trim()
    if (!trimmed) return ''
    const m = trimmed.match(/^\s*(?:"[^"]*"|[^<]*?)\s*<([^>]+)>\s*$/)
    return m ? m[1].trim() : trimmed
  }

  /** Same parser as `bareAddr`, but also pulls the display name out
      of the `"Name" <addr>` wrapper so the @ picker can show the
      friendly form for participants the user has typed without a
      matching address-book entry. */
  function parseAddress(piece: string): { name: string; email: string } {
    const trimmed = piece.trim()
    if (!trimmed) return { name: '', email: '' }
    const m = trimmed.match(/^\s*"?([^"<]*?)"?\s*<([^>]+)>\s*$/)
    if (m) return { name: m[1].trim(), email: m[2].trim() }
    return { name: '', email: trimmed }
  }

  // ── Contact picker (`@` mention) data plumbing ─────────────
  // Cache the full address book once at mount; the `@` query then
  // filters in-memory. Cheap because contacts rarely number above
  // a few hundred per Nextcloud account, and the alternative
  // (round-tripping `search_contacts` on every keystroke) would
  // both add latency and complicate the participants-first
  // ordering we owe the user.
  interface ContactKindValue { kind: string; value: string }
  interface ContactRow {
    id: string
    nextcloud_account_id: string
    display_name: string
    email: ContactKindValue[]
    phone: ContactKindValue[]
    organization: string | null
    photo_mime: string | null
  }
  let allContacts = $state<ContactRow[]>([])
  $effect(() => {
    api.contacts.getContacts()
      .then((rows) => {
        allContacts = rows
      })
      .catch((e) => {
        // No Nextcloud accounts / sync hasn't run / etc. — we
        // degrade to "participants only" silently rather than
        // breaking the @ flow with an error toast.
        console.warn('get_contacts failed (mention picker continues with participants only):', e)
      })
  })

  /** Materialize the parts of the contact-row Tiptap needs. The
   *  full ContactRow has multiple emails per contact; the picker
   *  is per-email so each address gets its own row. */
  function suggestionFor(c: ContactRow, email: string): ContactSuggestion {
    return {
      id: email,
      label: c.display_name || email,
      email,
      photoUrl: c.photo_mime ? api.platform.assetUrl(c.id, 'contact-photo') : null,
      hint: c.organization ?? null,
    }
  }

  /** Hand the editor's `@` picker the two-tier list:
   *  - `participants`: addresses the user has already added to To/Cc
   *    (in that order, deduped). These show first in the popup so
   *    the most likely target — someone already on the mail — is
   *    one keystroke away.
   *  - `others`: address-book matches that aren't already a
   *    participant. Capped to 8 to keep the popup tight. */
  async function contactQuery(query: string) {
    const q = query.trim().toLowerCase()
    const participantEmails = new Set<string>()
    const participants: ContactSuggestion[] = []

    for (const field of [to, cc]) {
      for (const piece of splitAddrs(field)) {
        const { name, email } = parseAddress(piece)
        if (!email) continue
        const key = email.toLowerCase()
        if (participantEmails.has(key)) continue
        participantEmails.add(key)
        // Enrich with the address-book row if we have one — gives
        // the row a photo + organization hint, and a real display
        // name when the user typed only the bare address.
        const full = allContacts.find((c) =>
          c.email.some((e) => e.value.toLowerCase() === key),
        )
        if (full) {
          participants.push(suggestionFor(full, email))
        } else {
          participants.push({
            id: email,
            label: name || email,
            email,
            photoUrl: null,
            hint: null,
          })
        }
      }
    }

    const matchesQuery = (s: ContactSuggestion) =>
      !q || s.label.toLowerCase().includes(q) || s.email.toLowerCase().includes(q)
    const filteredParticipants = participants.filter(matchesQuery)

    const others: ContactSuggestion[] = []
    const seenOthers = new Set<string>()
    for (const c of allContacts) {
      for (const e of c.email) {
        const email = e.value
        const key = email.toLowerCase()
        if (!email || participantEmails.has(key) || seenOthers.has(key)) continue
        const sug = suggestionFor(c, email)
        if (!matchesQuery(sug)) continue
        seenOthers.add(key)
        others.push(sug)
        if (others.length >= 8) break
      }
      if (others.length >= 8) break
    }

    return { participants: filteredParticipants, others }
  }

  /** Auto-add the picked contact to Cc when the email isn't already
      somewhere on the recipient list. Issue #61 specifically asks
      for Cc (not To) so a tangential `@`-mention doesn't promote
      a side reference into a primary recipient. */
  function onContactPicked(c: ContactSuggestion) {
    const seen = new Set<string>()
    for (const f of [to, cc, bcc]) {
      for (const piece of splitAddrs(f)) {
        const e = bareAddr(piece).toLowerCase()
        if (e) seen.add(e)
      }
    }
    if (seen.has(c.email.toLowerCase())) return
    const formatted = c.label && c.label !== c.email
      ? `"${c.label.replace(/"/g, '\\"')}" <${c.email}>`
      : c.email
    const trimmed = cc.trim()
    cc = trimmed
      ? `${trimmed}${trimmed.endsWith(',') ? ' ' : ', '}${formatted}, `
      : `${formatted}, `
    // Make sure the user can see the Cc field they were just
    // auto-credited into — otherwise the change feels invisible.
    showCcBcc = true
  }

  /**
   * Merge newly invited addresses back into the email's To field.
   * Used by both the Talk-room-created and calendar-event-saved
   * callbacks so adding someone in either modal also adds them to
   * the mail recipients — keeping the invite and the email aligned.
   * Deduplication is case-insensitive on the bare address, and we
   * skip addresses that are already on To/Cc/Bcc so the user never
   * gets surprised by a recipient jumping from Cc back to To.
   */
  function mergeIntoRecipients(addresses: string[]) {
    const have = new Set<string>()
    for (const field of [to, cc, bcc]) {
      for (const a of splitAddrs(field)) {
        const bare = bareAddr(a).toLowerCase()
        if (bare) have.add(bare)
      }
    }
    const additions: string[] = []
    for (const a of addresses) {
      const bare = bareAddr(a).toLowerCase()
      if (!bare || have.has(bare)) continue
      have.add(bare)
      additions.push(a)
    }
    if (additions.length === 0) return
    const current = splitAddrs(to)
    to = [...current, ...additions].join(', ')
  }

  /** Generate a stable, collision-resistant RFC 2392 Content-ID for
      a freshly picked attachment. We tag every attachment the user
      adds so the `/` shortcut in the editor can reference any of
      them — even the ones the user ultimately doesn't link to just
      carry an unused id, which is cheap. UUID v4 from the
      browser's Web Crypto API; we strip the hyphens so the id
      round-trips cleanly through headers without extra quoting. */
  function makeContentId(): string {
    return crypto.randomUUID().replaceAll('-', '')
  }

  async function onPickFiles(e: Event) {
    const input = e.target as HTMLInputElement
    if (!input.files) return
    const picked: Attachment[] = []
    for (const file of Array.from(input.files)) {
      const buf = await file.arrayBuffer()
      picked.push({
        filename: file.name,
        content_type: file.type || 'application/octet-stream',
        data: Array.from(new Uint8Array(buf)),
        content_id: makeContentId(),
      })
    }
    attachments = [...attachments, ...picked]
    // Pre-warm the thumbnail cache off the critical path so the
    // editor's `/` picker opens to fully-rendered tiles instead
    // of icons that progressively swap in.  Keyed by the stable
    // content_id string so the picker's `thumbUrlSync` lookup
    // hits regardless of Svelte's $state proxy wrapping the
    // bytes array (which would change object identity and miss
    // a WeakMap-by-ref lookup).
    for (const a of picked) {
      prewarmAttachmentThumb({
        bytes: a.data,
        contentType: a.content_type,
        filename: a.filename,
        cacheKey: a.content_id,
      })
    }
    input.value = ''
  }

  /** #162 — let the user click an attachment chip to preview
   *  what they're about to send.  Same dispatch as the receive
   *  side: Office/PDF/Markdown go to a viewer window, anything
   *  else opens in the OS default desktop app.  Bytes are
   *  already in memory (`att.data`), so no IPC round-trip is
   *  needed before the open. */
  async function previewAttachment(att: Attachment) {
    try {
      await openAttachment(
        { filename: att.filename, content_type: att.content_type },
        async () => att.data,
      )
    } catch (e: any) {
      console.warn('preview attachment failed', e)
      error = e?.message ?? 'Failed to open attachment'
    }
  }

  function removeAttachment(i: number) {
    attachments = attachments.filter((_, idx) => idx !== i)
  }

  async function send() {
    // Re-entrancy guard (#292 follow-up): `send()` is async and the
    // first `await api.compose.tombstoneDraftForExpunge(…)` yields
    // for an IPC round-trip before `onclose()` removes the modal.
    // If the user double-clicks Send (or some other event re-fires
    // the click within that window) the second invocation would
    // race the first — both call `api.compose.sendEmail(…)` which is
    // an outright enqueue, so the recipient gets the mail twice
    // and the draft cleanup runs against a UID that's already
    // gone.  `sending = true` immediately disables the Send button
    // (it's gated on this flag) and short-circuits any in-flight
    // re-entry.  Leave it `true` for the rest of the function
    // since the modal unmounts via `onclose()` anyway.
    // Temporary diagnostic for the "mail sent twice" report — we
    // need to see whether the guard is actually triggering or
    // whether `send_email` is being invoked twice via a different
    // path.  Cheap (a few console lines per click) and removable.
    if (sending) return
    sending = true

    error = ''
    const toList = splitAddrs(to)
    if (toList.length === 0) {
      error = 'At least one recipient is required.'
      sending = false
      return
    }

    // Wait for any in-flight save to complete before snapshotting
    // `currentDraftSource` (#292 follow-up).  If a save is mid-IPC
    // the source UID is about to change from X to Y; capturing
    // either value out of order leaves us tombstoning one UID and
    // expunging another (the cache marker lands on a row that
    // already got expunged, and the next poll surfaces the new
    // row that was never marked).
    if (persistPromise) {
      try {
        await persistPromise
      } catch (e) {
        console.warn(
          'in-flight persistDraftToImap threw during send; continuing',
          e,
        )
      }
    }

    // #156: close the modal immediately and run the IMAP
    // submission in the background.  Big attachments take 10+
    // seconds; keeping the user staring at a "Sending…" button
    // for that whole window is exactly what the issue asks us to
    // stop.  Snapshot every value the post-validation pipeline
    // reads from component scope BEFORE `onclose()` so the work
    // survives the unmount cleanly.
    const snap = {
      fromAccountId,
      fromHeader,
      to,
      cc,
      bcc,
      subject,
      body,
      bodyHtml: bodyHtmlForSubmission(),
      toList,
      ccList: splitAddrs(cc),
      bccList: splitAddrs(bcc),
      attachments: [...attachments],
      talkRoomToken,
      talkRoomIsPublic,
      talkRoomParticipantsCopy: new Set(talkRoomParticipants),
      ncAccountId,
      accountsAtSend: accounts,
      initialAtSend: initial,
      // Use `currentDraftSource` (the LIVE pointer) instead of
      // `initial.draftSource` (frozen at mount) — without this, a
      // user who minimised the Compose (which APPENDs to Drafts
      // and updates `currentDraftSource` to the new UID) and then
      // restored + sent would leave their Drafts copy behind: the
      // send pipeline would have no source UID to expunge because
      // the mount-time pointer was null for a brand-new compose.
      // (#292 follow-up).
      //
      // Spread the fields into a plain object so the snapshot is
      // frozen at this moment.  Svelte 5 keeps object state deeply
      // reactive, and storing the reactive reference in `snap`
      // would let any later mutation of `currentDraftSource`
      // (e.g. a concurrent save reassigning to a new UID) leak
      // into reads of `snap.draftSource.uid` further down in
      // `runSendPipeline`, causing tombstone and expunge to
      // target different UIDs.
      draftSource: currentDraftSource
        ? {
            accountId: currentDraftSource.accountId,
            folder: currentDraftSource.folder,
            uid: currentDraftSource.uid,
          }
        : null,
      // #152 — staged meeting event.  Snapshotted here so the
      // background pipeline can fire `create_calendar_event`
      // *after* `send_email` succeeds.  We clear the in-scope
      // `stagedEvent` below to disarm any cancel-time rollback.
      stagedEvent,
    }

    // Disarm the delete-on-discard cleanups *now* — once the modal
    // closes, `cancel()` won't run again, but neither will any
    // future state mutation here propagate.  Clearing these in
    // component scope keeps any stray re-render quiet.
    //
    // Talk room: the recipient is about to be invited via the
    // background submission below, so we mustn't tear the room
    // down on close.
    // Share links (#193): the email body carries the URLs, so the
    // recipient needs the shares to keep working — clear the
    // tracking list so cancel()'s cleanup branch is a no-op.
    talkRoomToken = null
    pendingTalkParticipants = []
    createdFormId = null
    createdShares = []
    // #152 — disarm any cancel-time rollback for the staged
    // event; the background pipeline will create it on
    // send-success.
    stagedEvent = null

    // Tombstone the source draft BEFORE `onclose()` (#292
    // follow-up).  `onclose` triggers the parent's `refreshToken`
    // bump which immediately schedules a `fetch_envelopes`; the
    // background `runSendPipeline` doesn't reach its
    // `api.mail.deleteMessage(…)` for another ~30-100ms, so without
    // this upfront mark the fresh batch comes back carrying the
    // about-to-be-expunged UID and `mergeEnvelopes` puts it back in
    // the visible list (it lingers until the next sync evicts it).
    // We also fire `ondraftexpunged` here so the in-memory mail
    // list state is spliced in the same beat — covers the cache-
    // hit phase of MailList's load() too.  Both are best-effort:
    // a failure leaves the row visible briefly but doesn't undo
    // the send.
    if (snap.draftSource) {
      try {
        await api.compose.tombstoneDraftForExpunge({
          accountId: snap.draftSource.accountId,
          folder: snap.draftSource.folder,
          uid: snap.draftSource.uid,
        })
      } catch (e) {
        console.warn('tombstone_draft_for_expunge before send onclose failed', e)
      }
      ondraftexpunged?.(snap.draftSource)
    }

    // Standalone-window path (#304): the popped-out window IS the
    // JS context that runs `runSendPipeline`.  If we close the
    // window before the pipeline awaits `api.compose.sendEmail(…)`,
    // the webview is destroyed and the IPC never fires — the
    // user clicked Send and nothing happened.  So in standalone
    // we run the pipeline inline before closing and surface any
    // failure to the still-open window so the user can retry.
    if (inStandaloneWindow) {
      try {
        await runSendPipeline(snap)
        onclose()
      } catch (e) {
        // `runSendPipeline` already logged the underlying error
        // for us; only `send_email` itself rethrows in standalone
        // mode (the Talk-participants / staged-event / expunge
        // legs are best-effort and swallow their own errors).
        error = formatError(e) || 'Failed to send'
        sending = false
      }
      return
    }

    onclose()

    // Defer the heavy bits past the next macrotask so Svelte
    // gets to flush the unmount + browser gets to paint before
    // we hit `api.compose.sendEmail(…)`.  Without this gap, the
    // attachment payload gets structured-cloned on the same
    // task as the click handler, freezing the close animation
    // for 200-800 ms with multi-MB attachments.  The `requestAnimationFrame`
    // ensures we paint the empty state, then `setTimeout 0`
    // hands control to the next macrotask where the IPC starts.
    requestAnimationFrame(() => {
      setTimeout(() => {
        void runSendPipeline(snap)
      }, 0)
    })
  }

  /** Background continuation of `send()` — runs after the modal
   *  has closed.  On any IMAP error fires `onsendfailed` with a
   *  draft-shaped snapshot so the parent can re-open Compose
   *  pre-filled with everything the user typed.  Talk-room
   *  invites and draft expunge are best-effort; their failures
   *  go to console.warn since the modal that used to host the
   *  in-line warning is gone. */
  async function runSendPipeline(snap: {
    fromAccountId: string
    fromHeader: string
    to: string
    cc: string
    bcc: string
    subject: string
    body: string
    bodyHtml: string
    toList: string[]
    ccList: string[]
    bccList: string[]
    attachments: Attachment[]
    talkRoomToken: string | null
    talkRoomIsPublic: boolean
    talkRoomParticipantsCopy: Set<string>
    ncAccountId: string | null
    accountsAtSend: MailAccount[]
    initialAtSend: ComposeInitial | undefined
    draftSource: { accountId: string; folder: string; uid: number } | null
    stagedEvent: StagedMeetingEvent | null
  }): Promise<void> {
    try {
      // RFC 5322 threading payload for replies (#277).  When
      // Compose was opened from a parent message we know the
      // parent's `Message-ID` and `References` chain — combine
      // them per RFC 5322 §3.6.4 to produce the new message's
      // `In-Reply-To` (= parent.Message-ID) and `References`
      // (= parent.References ++ parent.Message-ID).  The SMTP
      // builder wraps each id in angle brackets when emitting.
      const repliedToInfo = snap.initialAtSend?.repliedTo
      const parentMessageId = repliedToInfo?.parentMessageId ?? null
      const parentReferences = repliedToInfo?.parentReferences ?? []
      const newReferences: string[] = parentMessageId
        ? [...parentReferences, parentMessageId]
        : []
      const newOutboxId = await api.compose.sendEmail({
        accountId: snap.fromAccountId,
        email: {
          from: snap.fromHeader,
          to: snap.toList,
          cc: snap.ccList,
          bcc: snap.bccList,
          reply_to: null,
          subject: snap.subject,
          body_text: htmlToText(snap.bodyHtml),
          body_html: snap.bodyHtml || null,
          attachments: snap.attachments,
          in_reply_to: parentMessageId,
          references: newReferences,
          // #57 / #341 / #338: the (mode, signing_enabled) pair the
          // SMTP layer dispatches on.
          //   PGP encrypt    → 'pgp'        + signing_enabled (multipart/encrypted)
          //   PGP sign-only  → null         + signing_enabled (RFC 3156 multipart/signed)
          //   S/MIME encrypt → 'smime'      (pkcs7-mime enveloped-data)
          //   S/MIME sign    → 'smime-sign' (multipart/signed, pkcs7-signature)
          //   nothing on     → null + false (historical plaintext send)
          // `signing_enabled` stays PGP-implied; the S/MIME modes
          // carry their own stack via the explicit mode string.
          encryption_mode:
            cryptoStack === 'smime'
              ? encryptEnabled
                ? 'smime'
                : signOnlyEnabled
                  ? 'smime-sign'
                  : null
              : encryptEnabled
                ? 'pgp'
                : null,
          signing_enabled: cryptoStack === 'pgp' && (encryptEnabled || signOnlyEnabled),
          // #416: ask the recipient's client to send a read receipt.
          request_read_receipt: requestReadReceipt,
          // #461: ask the receiving server for a delivery confirmation.
          request_delivery_receipt: requestDeliveryReceipt,
        },
        // #255: lets the backend stamp `\Answered` on the
        // original + persist `replied_kind` for the mail-list
        // reply icon.  Only present when this Compose was opened
        // by a reply / reply-all / "respond with meeting" flow.
        // An archive's mail isn't in the sending account, so there is
        // nothing to mark there (#658).
        repliedTo:
          repliedToInfo && !isArchive(repliedToInfo.accountId) ? repliedToInfo : null,
        // #276 follow-up: when this Compose was opened by
        // editing a queued Outbox row, the source row id rides
        // through to the backend so it can drop the original
        // atomically with enqueueing the edited copy.  Cancel
        // path doesn't reach this invoke, so cancelling leaves
        // the source row alone — what the user expects.
        outboxSource: snap.initialAtSend?.outboxSource ?? null,
        // #57 / #338: passphrase that unlocks the account's private
        // key — captured from the inline prompt below.  The single
        // IPC arg is reused for both stacks (the backend routes it to
        // the PGP or S/MIME keychain by `encryption_mode`).  Only
        // sent when a mode actually needs the private key (any PGP
        // mode, or S/MIME sign-only); S/MIME encrypt and plaintext
        // sends pass null.  Cleared the moment the IPC resolves so it
        // doesn't linger across re-renders.
        pgpPassphrase: needsPassphrase ? pgpPassphrase : null,
      })
      // Wipe the in-memory passphrase before yielding back to the
      // outer flow so a successful send doesn't leave it sitting
      // on the heap for the rest of Compose's lifetime.
      pgpPassphrase = ''
      // Send was accepted into the local queue (#276 follow-up).
      // Hand the new row id to the parent so App.svelte can
      // surface it as the selected Outbox preview after an
      // edit-from-outbox send.  Best-effort; a missing
      // handler is a no-op for non-edit flows.
      onsentenqueued?.(newOutboxId)
    } catch (e: any) {
      const msg = formatError(e) || 'Failed to send'
      console.warn('send_email failed', e)
      // #304: in a popped-out Compose the modal is still on screen
      // (we await this pipeline inline before closing).  Rethrow
      // so `send()` can surface the error inline and keep the
      // window open for retry — `onsendfailed` is a modal-flow
      // concern (it tells the parent to re-open Compose pre-
      // filled), and the parent of a popped-out window doesn't
      // own that surface.
      if (inStandaloneWindow) {
        throw e
      }
      onsendfailed?.({
        errorMessage: msg,
        draft: {
          to: snap.to,
          cc: snap.cc,
          bcc: snap.bcc,
          subject: snap.subject,
          body: snap.body,
          attachments: snap.attachments,
          in_reply_to: snap.initialAtSend?.in_reply_to ?? null,
          // Carry the answered-tracking ref into the recovery
          // draft so a successful retry still flips `\Answered`
          // on the original (#255).
          repliedTo: snap.initialAtSend?.repliedTo,
          nextcloudLinks: snap.initialAtSend?.nextcloudLinks,
          talkLink: snap.initialAtSend?.talkLink,
          formLink: snap.initialAtSend?.formLink,
          draftSource: snap.draftSource ?? undefined,
        },
        fromAccountId: snap.fromAccountId,
      })
      return
    }

    // Flush deferred Talk-room invites (#86).  Best-effort: a
    // failure here doesn't surface anywhere user-visible now
    // that the modal is gone, but the participants still got
    // the join URL in the body so the room itself remains
    // usable.  See the original send() comment block for the
    // full rationale on Bcc exclusion etc.
    if (snap.talkRoomToken && snap.ncAccountId) {
      const ncId = snap.ncAccountId
      const room = snap.talkRoomToken
      const seen = new Set<string>()
      const participantsToAdd: (
        | { kind: 'email'; value: string }
        | { kind: 'user'; value: string }
      )[] = []
      let allInternal = true
      const senderIdentities = new Set<string>()
      for (const a of snap.accountsAtSend) {
        if (a.email) senderIdentities.add(a.email.toLowerCase())
      }
      try {
        const profileEmail = await api.nextcloud.getNextcloudUserEmail({ ncId })
        if (profileEmail) senderIdentities.add(profileEmail.toLowerCase())
      } catch (e) {
        console.warn('get_nextcloud_user_email failed', e)
      }
      for (const raw of [...snap.toList, ...snap.ccList]) {
        const addr = bareAddr(raw)
        if (!addr) continue
        const key = addr.toLowerCase()
        if (seen.has(key) || snap.talkRoomParticipantsCopy.has(key)) continue
        if (senderIdentities.has(key)) continue
        seen.add(key)
        const match = await resolveInternal(ncId, addr)
        if (match) {
          participantsToAdd.push({ kind: 'user', value: match.user_id })
          continue
        }
        allInternal = false
        participantsToAdd.push({ kind: 'email', value: addr })
      }
      if (participantsToAdd.length > 0) {
        try {
          await api.talk.addTalkParticipants({
            ncId,
            roomToken: room,
            participants: participantsToAdd,
          })
        } catch (e) {
          console.warn('add_talk_participants after send failed', e)
        }
        if (allInternal && snap.talkRoomIsPublic) {
          try {
            await api.talk.setTalkRoomPublic({
              ncId,
              roomToken: room,
              public: false,
            })
          } catch (e) {
            console.warn('set_talk_room_public(false) failed', e)
          }
        }
      }
    }

    // #152 — create the staged calendar event now that the
    // mail has actually shipped.  Best-effort; a failure here
    // leaves the email already sent (the user can re-create
    // the event manually if they care) but doesn't undo the
    // send.  The Talk room (if minted) is already public + has
    // the user-supplied URL embedded in the body, so the event
    // creation finishing up is purely a "now schedule it"
    // step.
    if (snap.stagedEvent) {
      try {
        await api.calendar.createCalendarEvent({
          calendarId: snap.stagedEvent.calendarId,
          input: snap.stagedEvent.input,
        })
      } catch (e) {
        console.warn('create_calendar_event after send failed', e)
      }
    }

    // Expunge the original Drafts copy so the mailbox holds
    // exactly one version of the message.  Best-effort post-
    // close: a failure leaves a stale draft which the user can
    // discard manually, but it doesn't undo the send.
    //
    // Routes through `expunge_draft_after_send` (not the user-
    // facing `delete_message`) for two reasons:
    //
    //   1. `delete_message` moves Drafts UIDs to Trash by default
    //      — leaving a copy of every sent draft in the user's
    //      Trash folder.  Wrong semantics for "the draft was
    //      consumed by send"; matches what the inline
    //      save_draft replace path does.
    //   2. On a real IMAP DELETE failure, `delete_message` clears
    //      the cache tombstone so the row reappears in Drafts.
    //      That's right for a user-initiated delete (they can
    //      retry) but wrong here: the mail already shipped, so
    //      the user expects the draft to disappear regardless
    //      of cleanup status.  The dedicated IPC keeps the
    //      tombstone planted (#292 follow-up).
    //
    // `ondraftexpunged` fires BEFORE the invoke so the mail-list
    // splices the row out immediately, instead of letting it
    // linger in the Drafts folder until the next sync.
    if (snap.draftSource) {
      ondraftexpunged?.(snap.draftSource)
      try {
        await api.compose.expungeDraftAfterSend({
          accountId: snap.draftSource.accountId,
          folder: snap.draftSource.folder,
          uid: snap.draftSource.uid,
        })
      } catch (e) {
        console.warn('expunge draft after background send failed', e)
      }
    }
  }

  /** Snapshot the current Compose state into a popout payload, open
   *  a standalone Compose window with it, and dismiss this modal.
   *  The popped-out window's `Compose` mounts with the same fields
   *  the user has typed so far — so this is "move my draft into a
   *  separate window" rather than "open a fresh blank Compose".
   *  Hidden when we're already inside the standalone window. */
  async function popoutCompose() {
    try {
      await openComposeInStandaloneWindow({
        accountId: fromAccountId,
        initial: {
          to,
          cc,
          bcc,
          subject,
          body,
          attachments,
          // Preserve the reply / draft / external-share context the
          // current modal was opened with so the popped-out window
          // continues to behave as a reply / draft edit / etc.
          in_reply_to: initial?.in_reply_to ?? null,
          nextcloudLinks: initial?.nextcloudLinks,
          talkLink: initial?.talkLink,
          formLink: initial?.formLink,
          // Use the live `currentDraftSource` so a popout after a
          // minimize-save points at the post-APPEND UID, not the
          // mount-time pointer (which is null for a brand-new
          // compose).  Without this the popped-out window would
          // re-save without `replaceSource` and leave a duplicate
          // in Drafts.
          draftSource: currentDraftSource ?? undefined,
        },
      })
    } catch (e) {
      console.warn('openComposeInStandaloneWindow failed', e)
      return
    }
    // Close the modal silently — the popped-out window owns the
    // state now.  `onclose` triggers the parent's refresh bump
    // which is harmless here.
    onclose()
  }

  // Hand the parent a stable reference to `cancel` so the
  // shrunken-composes bar's × close-tab gesture can run the full
  // cleanup flow (Talk room, share links, draft-source expunge)
  // without first restoring the modal (#292).  Fires once on mount
  // — the function reference doesn't change across re-renders, so
  // a one-shot register is sufficient.
  $effect(() => {
    oncancelref?.(cancel)
  })

  /** External attachment-append handle (#329).  Same shape the
   *  picker's `onPickFiles` uses: append to the reactive list, then
   *  pre-warm thumbs off the critical path so the `/` picker's
   *  first open lands on fully rendered tiles.  Called by the
   *  parent once the forward-with-attachments download finishes,
   *  with a list whose `content_id`s were minted before the bytes
   *  arrived so the cache key stays stable. */
  function appendExternalAttachments(atts: Attachment[]) {
    if (atts.length === 0) return
    attachments = [...attachments, ...atts]
    for (const a of atts) {
      prewarmAttachmentThumb({
        bytes: a.data,
        contentType: a.content_type,
        filename: a.filename,
        cacheKey: a.content_id,
      })
    }
  }
  $effect(() => {
    onaddattachmentsref?.(appendExternalAttachments)
  })

  function cancel() {
    // No local persistence — if the user wants to resume later they
    // need to click "Save draft" first (which APPENDs to IMAP Drafts).
    //
    // Clean up any Talk room minted during this draft (#86).  The
    // room was created empty (deferred invites), so a DELETE is
    // safe — no recipients will see a "you've been removed" notice.
    // If the user already pressed Send, `talkRoomToken` was nulled
    // out in `send()`, so the room is left alone.
    if (talkRoomToken && ncAccountId) {
      const ncId = ncAccountId
      const room = talkRoomToken
      // Fire-and-forget: a failure here is annoying (orphan room in
      // Nextcloud) but not worth blocking the close on.  The user
      // can clean it up from Talk manually.
      api.talk.deleteTalkRoom({ ncId, roomToken: room }).catch((e) => {
        console.warn('delete_talk_room on cancel failed', e)
      })
      talkRoomToken = null
    }
    // Same for a form minted from the "Form" button (#572): the
    // link only makes sense once the mail goes out, so a discarded
    // draft takes the form with it.  Fire-and-forget like the room.
    if (createdFormId !== null && ncAccountId) {
      const ncId = ncAccountId
      const formId = createdFormId
      api.nextcloud.deleteNextcloudForm({ ncId, formId }).catch((e) => {
        console.warn('delete_nextcloud_form on cancel failed', e)
      })
      createdFormId = null
    }
    // Clean up any Nextcloud share links the user minted during this
    // draft (#193).  Same rationale as the Talk-room cleanup above:
    // shares only make sense once the mail goes out.  Send and
    // Save-draft both clear `createdShares` to disarm this branch
    // (the recipient still needs the link in those flows); explicit
    // cancel is the only path that leaves orphan shares behind, so
    // we delete them here.  Fire-and-forget — a failure leaves a
    // stray share in the user's "Shared with others" list, which
    // they can clean up manually but isn't worth blocking on.
    //
    // We dedupe two sources:
    //   * `createdShares` — minted *this* Compose session.
    //   * `extractManagedShares(bodyHtml)` — markers stamped into
    //     anchors by previous sessions (the user opened an
    //     existing draft and is now cancelling it).
    const shareKeys = new Set<string>()
    const sharesToDelete: { ncId: string; shareId: string }[] = []
    for (const s of createdShares) {
      const key = `${s.ncId}::${s.id}`
      if (shareKeys.has(key)) continue
      shareKeys.add(key)
      sharesToDelete.push({ ncId: s.ncId, shareId: s.id })
    }
    for (const m of extractManagedShares(bodyHtml)) {
      const key = `${m.ncId}::${m.shareId}`
      if (shareKeys.has(key)) continue
      shareKeys.add(key)
      sharesToDelete.push(m)
    }
    createdShares = []
    for (const s of sharesToDelete) {
      api.nextcloud.deleteNextcloudShare({
        ncId: s.ncId,
        shareId: s.shareId,
      }).catch((e) => {
        console.warn('delete_nextcloud_share on cancel failed for', s.shareId, e)
      })
    }
    onclose()
  }

  /** Expunge the server-side draft the user opened Compose from, if
      any. Called after a successful send or re-save so a single
      editing session can't leave orphan copies piling up in the
      Drafts folder. A failure here means the new copy made it but the
      old one didn't — we surface a clear hint so the user knows to
      clean up manually (and so we notice the bug in testing) rather
      than silently ending up with two copies. */
  async function expungeDraftSource(): Promise<string | null> {
    const src = initial?.draftSource
    if (!src) return null
    try {
      await api.mail.deleteMessage({
        accountId: src.accountId,
        folder: src.folder,
        uid: src.uid,
      })
      return null
    } catch (e) {
      console.warn('Failed to delete source draft:', e)
      return formatError(e) || 'Failed to remove the old draft copy'
    }
  }
</script>

<!-- In standalone-window mode we drop the modal overlay + the fixed
     resizable card and let Compose fill the whole window.  The OS
     window itself is the resizable container.  The body of the form
     is shared via the `composeBody` snippet so we don't duplicate
     several hundred lines of template across the two branches. -->
{#if inStandaloneWindow}
  <div
    bind:this={wrapperEl}
    class="h-full w-full flex flex-col bg-surface-50 dark:bg-surface-900 outline-none"
    role="dialog"
    aria-modal="false"
    tabindex="-1"
    onkeydowncapture={onComposeKeydownCapture}
  >
    {@render composeBody()}
  </div>
{:else}
  <!-- `minimized` flips the wrapper to display:none so the
       Compose instance can sit alongside any number of other
       Composes without their backdrops stacking.  The Tiptap
       editor, attachments, Talk-room token, and share-link
       bookkeeping all live in component state so they survive
       the round-trip without re-mount (#292). -->
  <div
    bind:this={wrapperEl}
    class="fixed inset-0 z-50 flex items-center justify-center bg-black/50 outline-none"
    class:hidden={minimized}
    role="dialog"
    aria-modal="true"
    aria-hidden={minimized}
    tabindex="-1"
    onkeydowncapture={onComposeKeydownCapture}
  >
    <!-- Resizable via native CSS `resize: both`. We seed a comfortable
         720 × 80vh default and then constrain:
           min-w/h — keep the form usable once labels and toolbar fit;
           max-w/h — always leave 5vw of breathing room around the edges
                     so the dialog doesn't clip under the title bar.
         `overflow: hidden` is required for the resize handle to appear
         (browsers only show it on overflow-managed elements); the inner
         flex-column already scrolls the body region, so the modal
         itself never needs to scroll. -->
    <div
      class="compose-modal glass-float rounded-2xl flex flex-col"
      style="resize: both; overflow: hidden; width: 720px; height: 80vh; min-width: 480px; min-height: 420px; max-width: 95vw; max-height: 95vh;"
    >
      {@render composeBody()}
    </div>
  </div>
{/if}

{#snippet composeBody()}
    <header class="px-5 py-3 border-b border-surface-200 dark:border-surface-700 flex items-center justify-between gap-2">
      <div class="flex items-center gap-2 min-w-0">
        <h2 class="text-base font-semibold whitespace-nowrap">New message</h2>
        <!-- #57 / #341 / #338 — crypto-mode indicator promoted out of
             the ribbon so the user sees the state from anywhere in the
             window, not just from the send-actions row.  Encrypt
             takes precedence over sign-only because picking both
             toggles is mutually exclusive (encrypt already implies
             a signature inside the envelope).  Stack-neutral: the
             label reads the same whether the selected stack is PGP or
             S/MIME. -->
        {#if encryptEnabled}
          <span
            class="inline-flex items-center gap-1 text-xs px-2 py-0.5 rounded-full bg-primary-100 text-primary-800 dark:bg-primary-900/40 dark:text-primary-200"
            title={m.compose_crypto_encrypt_title()}
          >
            <Icon name="encrypted" size={14} />
            <span>{m.compose_crypto_encrypt_active()}</span>
          </span>
        {:else if signOnlyEnabled}
          <span
            class="inline-flex items-center gap-1 text-xs px-2 py-0.5 rounded-full bg-surface-200 text-surface-800 dark:bg-surface-700 dark:text-surface-200"
            title={m.compose_crypto_sign_title()}
          >
            <Icon name="lock" size={14} />
            <span>{m.compose_crypto_sign_active()}</span>
          </span>
        {/if}
      </div>
      <div class="flex items-center gap-2">
        {#if !inStandaloneWindow}
          <!-- Pop the modal out into its own resizable window (#110).
               Hidden inside the standalone window itself — there's
               nothing to pop out of when you're already a window. -->
          <button
            class="btn btn-sm preset-outlined-surface-500 text-xs inline-flex items-center gap-1.5"
            onclick={() => void popoutCompose()}
            title="Open this draft in a separate window"
          ><Icon name="full-screen" size={14} /> Pop out</button>
        {/if}
        {#if !inStandaloneWindow && onminimize}
          <!-- Minimise this draft into the shrunken-composes bar
               (#292).  Routes through `minimizeAndSave` rather than
               `onminimize` directly so the in-flight draft also
               lands in the user's Drafts folder — minimise is the
               "park this for later" gesture, and "later" might be
               a different device.  Hidden in standalone-window mode
               because the OS window itself is the minimise surface
               there. -->
          <button
            class="text-on-glass-muted hover:text-on-glass px-1 text-lg leading-none"
            onclick={() => void minimizeAndSave()}
            aria-label={m.compose_button_minimize_aria_label()}
            title={m.compose_button_minimize_title()}
          ><Icon name="minimize" size={18} /></button>
        {/if}
        <button class="text-on-glass-muted hover:text-on-glass" onclick={cancel} aria-label={m.compose_button_close_aria_label()}><Icon name="close" size={18} /></button>
      </div>
    </header>

    <!-- Body is a flex column so the RichTextEditor slot can claim
         `flex-1` and grow as the user resizes the modal taller.
         `min-h-0` is the usual incantation that lets a flex child
         actually shrink below its content size; without it the editor
         would never release height back to the container. We drop the
         outer `overflow-y-auto` because the editor manages its own
         internal scroll, and swap `space-y-3` (margins don't play well
         with `flex-1` siblings) for `gap-3`. -->
    <div class="flex-1 min-h-0 flex flex-col p-5 gap-3">
      <!-- From: picker. Shown as a dropdown when the user has
           more than one account, otherwise collapsed to a static label
           so single-account users see no extra chrome. -->
      <div class="flex items-center gap-2">
        <label class="text-xs w-14 text-on-glass-muted" for="compose-from">From</label>
        {#if accounts.length > 1}
          <Select
            id="compose-from"
            class="flex-1"
            bind:value={fromAccountId}
            options={accounts.map((a) => ({
              value: a.id,
              label: `${a.display_name || a.email} <${a.email}>`,
            }))}
          />
        {:else}
          <span id="compose-from" class="text-sm text-on-glass">
            {(fromAccount?.person_name ?? fromAccount?.display_name) || ''} &lt;{fromAddress}&gt;
          </span>
        {/if}
      </div>

      <div class="flex items-center gap-2">
        <label class="text-xs w-14 text-on-glass-muted" for="compose-to">To</label>
        <AddressAutocomplete
          id="compose-to"
          bind:value={to}
          placeholder="alice@example.com, bob@example.com"
        />
        {#if !showCcBcc}
          <button class="text-xs text-primary-500 hover:underline" onclick={() => (showCcBcc = true)}>Cc/Bcc</button>
        {/if}
      </div>

      {#if showCcBcc}
        <div class="flex items-center gap-2">
          <label class="text-xs w-14 text-on-glass-muted" for="compose-cc">Cc</label>
          <AddressAutocomplete id="compose-cc" bind:value={cc} />
        </div>
        <div class="flex items-center gap-2">
          <label class="text-xs w-14 text-on-glass-muted" for="compose-bcc">Bcc</label>
          <AddressAutocomplete id="compose-bcc" bind:value={bcc} />
        </div>
      {/if}

      <div class="flex items-center gap-2">
        <label class="text-xs w-14 text-on-glass-muted" for="compose-subject">Subject</label>
        <input id="compose-subject" class="input flex-1 px-3 py-2 text-sm rounded-lg" bind:value={subject} />
      </div>

      <!-- `flex-1 min-h-0` makes this the stretchy slot in the body
           column; the editor inside uses `h-full` to fill it.

           The trailing-actions snippet hands the editor toolbar
           our Attach / Talk / Files / Send / Save Draft / Discard
           buttons so they share one toolbar row with the rich-text
           controls instead of living in a separate footer (#103). -->
      <div class="flex-1 min-h-0 flex flex-col">
        <RichTextEditor
          content={bodyHtml}
          onchange={(html) => { bodyHtml = html }}
          onready={(api) => { editorApi = api }}
          onrequestncimage={() => { showNcImagePicker = true }}
          oncontactquery={contactQuery}
          oncontactpicked={onContactPicked}
          attachmentsForRef={attachments
            .filter((a): a is Attachment & { content_id: string } => !!a.content_id)
            .map((a) => ({
              content_id: a.content_id,
              filename: a.filename,
              content_type: a.content_type,
              data: a.data,
            }))}
          actionsTrailing={sendActions}
          extraTabs={composeExtraTabs}
          defaultActiveTab={initial?.encryptByDefault ? 'encryption' : undefined}
        />
      </div>

      <!-- #341 — no-cached-PGP-key warning.  Surfaces *before* the
           user finishes the body so they don't type a long reply
           only to hit "no key for X" at Send.  Listing each
           affected address by name (rather than a generic count)
           keeps the chip diagnostic when a multi-recipient reply
           has only one missing key.  Hidden whenever every
           recipient has a key, or encryption is off. -->
      {#if cryptoStack === 'pgp' && encryptEnabled && recipientsWithoutKey.length > 0}
        <div
          class="flex items-start gap-3 px-3 py-2 rounded-lg border border-warning-500/40 bg-warning-500/10 text-sm text-warning-700 dark:text-warning-300"
          role="alert"
        >
          <span class="shrink-0 mt-0.5"><Icon name="warning" size={16} /></span>
          <div class="flex-1 min-w-0">
            <p class="font-medium">{m.compose_pgp_recipient_no_key_title()}</p>
            <p class="text-xs mt-0.5">
              {m.compose_pgp_recipient_no_key_body({
                addresses: recipientsWithoutKey.join(', '),
              })}
            </p>
          </div>
        </div>
      {/if}

      <!-- #250 — gentle "you mentioned an attachment but didn't
           attach a file" warning.  Hides itself the moment any
           file is attached; user can also dismiss it explicitly
           if their mention is intentional (e.g. "as we discussed
           in the attached PDF I sent earlier"). -->
      {#if showAttachmentMentionWarning}
        <div
          class="flex items-start gap-3 px-3 py-2 rounded-lg border border-warning-500/40 bg-warning-500/10 text-sm text-warning-700 dark:text-warning-300"
          role="alert"
        >
          <span class="inline-flex shrink-0 mt-0.5" aria-hidden="true"><Icon name="warning" size={16} /></span>
          <div class="flex-1 min-w-0">
            <p class="font-medium">{m.compose_attachment_warning_title()}</p>
            <p class="text-xs mt-0.5">{m.compose_attachment_warning_body()}</p>
          </div>
          <button
            type="button"
            class="btn btn-sm preset-outlined-warning-500 shrink-0"
            onclick={() => (attachmentMentionDismissed = true)}
          >{m.compose_attachment_warning_dismiss()}</button>
        </div>
      {/if}

      {#if attachments.length > 0}
        <div class="flex flex-wrap gap-2">
          {#each attachments as att, i (i)}
            <!-- #162 — chip is clickable; opens the file in
                 the same viewer the receive side uses (Office /
                 PDF / Markdown in a webview, everything else in
                 the OS default app).  The ✕ remove button keeps
                 its own click handler with stopPropagation so
                 hitting it doesn't also trigger the preview. -->
            <span class="inline-flex items-center gap-2 px-2 py-1 rounded-lg bg-surface-200 dark:bg-surface-800 text-xs">
              <button
                type="button"
                class="inline-flex items-center gap-2 cursor-pointer text-left"
                onclick={() => void previewAttachment(att)}
                title="Preview {att.filename}"
              >
                <AttachmentThumb
                  bytes={att.data}
                  contentType={att.content_type}
                  filename={att.filename}
                  cacheKey={att.content_id}
                  class="w-7 h-7"
                />
                <span>{att.filename}</span>
              </button>
              <button
                class="text-surface-500 hover:text-error-500"
                onclick={(e) => {
                  e.stopPropagation()
                  removeAttachment(i)
                }}
                aria-label={m.compose_attachment_remove_aria_label()}
              ><Icon name="close" size={12} /></button>
            </span>
          {/each}
        </div>
      {/if}

      {#if error}
        <p class="text-sm text-error-500">{error}</p>
      {/if}
    </div>

{/snippet}

<!--
  Compose's contribution to the editor's tab strip + tab-content
  area (#103).  We register an "Attach" tab so Attach / Files /
  Talk / Event live alongside the editor's Format / Insert /
  Layout tabs in the same ribbon, AND a tab-strip-trailing snippet
  for the Save / Discard / Send actions which stay visible
  regardless of which tab is open (the standard "always-on
  primary actions in the ribbon header" pattern).
-->

<!-- Attach tab panel — local + Nextcloud file pickers.  Same
     `.rt-btn` styling the editor's panels use so each Compose tab
     reads as visually indistinguishable from a built-in. -->
{#snippet attachTabContent()}
  <label class="rt-btn cursor-pointer" title="Attach a file from your computer">
    <span class="rt-btn-icon"><Icon name="attachment" size={20} /></span>
    <span class="rt-btn-label">Attach</span>
    <input type="file" multiple class="hidden" onchange={onPickFiles} />
  </label>
  <button
    type="button"
    class="rt-btn"
    title="Attach a file or link from Nextcloud"
    onclick={() => (showNcPicker = true)}
  >
    <span class="rt-btn-icon"><Icon name="cloud" size={20} /></span>
    <span class="rt-btn-label">NC Files</span>
  </button>
  <!-- #572 — Nextcloud Forms: mint a form + public link, drop the
       invite card into the body, and open the Forms editor in an
       in-app window for the questions. -->
  <button
    type="button"
    class="rt-btn"
    title={m.compose_form_button_title()}
    onclick={() => void openFormModal()}
  >
    <span class="rt-btn-icon"><Icon name="forms" size={20} /></span>
    <span class="rt-btn-label">{m.compose_form_button()}</span>
  </button>
{/snippet}

<!-- Meetings tab panel — Nextcloud Talk + calendar-event creation.
     Split out from Attach so picking a meeting feature isn't
     buried in a "files" context. -->
{#snippet meetingsTabContent()}
  <button
    type="button"
    class="rt-btn"
    title="Create a Nextcloud Talk room with the current recipients"
    onclick={openTalkModal}
  >
    <span class="rt-btn-icon"><Icon name="meetings" size={20} /></span>
    <span class="rt-btn-label">Talk</span>
  </button>
  <!-- #152 — Event button: opens EventEditor in stage mode.  The
       calendar event itself isn't created until the user
       successfully sends the mail; an unsent draft leaves no
       orphaned event.  When the user opts into "Make it a Talk
       conversation" inside the editor the Talk room IS minted up
       front (the URL has to land in the body), and Compose's
       cancel-time Talk cleanup deletes that room if the mail is
       discarded. -->
  <button
    type="button"
    class="rt-btn"
    title="Create a calendar event with the current recipients (saved on send)"
    disabled={!!stagedEvent}
    onclick={() => void openEventEditor()}
  >
    <span class="rt-btn-icon"><Icon name="calendar" size={20} /></span>
    <span class="rt-btn-label">Event</span>
  </button>
{/snippet}

<!-- Options tab panel — per-send options (#416 / #461).  Same
     `.rt-btn` shape as the Attach / Meetings panels.  The
     read-receipt toggle asks the recipient's client to confirm
     display; the delivery-confirmation toggle asks the *server* to
     confirm the mail reached the mailbox (RFC 3461 DSN).  Both
     tooltips manage expectations up front — receipts are advisory
     (clients decline or ignore them) and delivery reports need the
     server to support DSN. -->
{#snippet optionsTabContent()}
  <button
    type="button"
    class="rt-btn"
    class:is-active={requestReadReceipt}
    title={requestReadReceipt
      ? m.compose_read_receipt_title_active()
      : m.compose_read_receipt_title()}
    aria-pressed={requestReadReceipt}
    onclick={() => (requestReadReceipt = !requestReadReceipt)}
  >
    <span class="rt-btn-icon"><Icon name="read" size={20} /></span>
    <span class="rt-btn-label">
      {requestReadReceipt ? m.compose_read_receipt_active() : m.compose_read_receipt()}
    </span>
  </button>
  <button
    type="button"
    class="rt-btn"
    class:is-active={requestDeliveryReceipt}
    title={requestDeliveryReceipt
      ? m.compose_delivery_receipt_title_active()
      : m.compose_delivery_receipt_title()}
    aria-pressed={requestDeliveryReceipt}
    onclick={() => (requestDeliveryReceipt = !requestDeliveryReceipt)}
  >
    <span class="rt-btn-icon"><Icon name="success" size={20} /></span>
    <span class="rt-btn-label">
      {requestDeliveryReceipt ? m.compose_delivery_receipt_active() : m.compose_delivery_receipt()}
    </span>
  </button>
{/snippet}

<!-- Always-visible Save / Send actions in the tab-strip trailing
     slot.  Save stays compact (stacked icon + label) on the left;
     Send is the primary action and gets the wider, horizontally-
     laid-out rectangle treatment so it reads as the obvious
     commit button.  Discard moved off the toolbar entirely (the
     window's Esc / close path still cancels the draft, with the
     same Talk-room / share-link rollback that the menu button
     used to trigger). -->
{#snippet sendActions()}
  <button
    type="button"
    class="ctb"
    disabled={sending}
    title="Save the current draft to the Drafts folder"
    onclick={saveDraft}
  >
    <span class="ctb-icon"><Icon name="save-draft" size={20} /></span>
    <span class="ctb-label">Save</span>
  </button>
  <!-- #57 — the Encrypted indicator pill lives next to the
       "New Message" title in the header (see Compose's modal
       header below).  Send-actions row stays focused on the two
       commit buttons. -->
  <button
    type="button"
    class="ctb-send"
    disabled={sending || (needsPassphrase && !pgpPassphrase && !autoUnlockForCompose)}
    title={needsPassphrase && !pgpPassphrase && !autoUnlockForCompose
      ? m.compose_crypto_send_needs_passphrase()
      : m.compose_send_tooltip()}
    onclick={send}
  >
    <span>{sending ? 'Sending…' : 'Send'}</span>
    <Icon name="sent" size={18} />
  </button>
{/snippet}

<!-- Encryption tab panel — toggle + passphrase + account-key status
     (#57).  Mirrors the visual style of the Attach / Meetings tab
     panels above so it reads as another peer of the ribbon, not a
     bolted-on dialog.  Lives on its own tab specifically so the
     passphrase field isn't crowded into the Send actions row where
     it doesn't fit. -->
{#snippet encryptionTabContent()}
  <!-- #338 — crypto-stack switch.  Only shown when the From account
       has BOTH a PGP key and an S/MIME certificate; a single-stack
       account never sees it (the Encrypt / Sign toggles silently
       drive whichever one is configured).  Switching stacks clears
       any typed passphrase since the two stacks unlock different
       private keys. -->
  {#if bothStacksAvailable}
    <div class="flex items-center gap-2 px-2" role="group" aria-label={m.compose_crypto_stack_label()}>
      <span class="text-xs text-surface-500 whitespace-nowrap">{m.compose_crypto_stack_label()}</span>
      <div class="inline-flex rounded-lg border border-surface-300 dark:border-surface-600 overflow-hidden text-xs">
        <button
          type="button"
          class="px-2.5 py-1 transition-colors {cryptoStack === 'pgp'
            ? 'bg-primary-500 text-white'
            : 'text-surface-600 dark:text-surface-300 hover:bg-primary-500/10'}"
          aria-pressed={cryptoStack === 'pgp'}
          onclick={() => {
            if (cryptoStack !== 'pgp') {
              cryptoStack = 'pgp'
              pgpPassphrase = ''
            }
          }}
        >
          {m.compose_crypto_stack_pgp()}
        </button>
        <button
          type="button"
          class="px-2.5 py-1 transition-colors {cryptoStack === 'smime'
            ? 'bg-primary-500 text-white'
            : 'text-surface-600 dark:text-surface-300 hover:bg-primary-500/10'}"
          aria-pressed={cryptoStack === 'smime'}
          onclick={() => {
            if (cryptoStack !== 'smime') {
              cryptoStack = 'smime'
              pgpPassphrase = ''
            }
          }}
        >
          {m.compose_crypto_stack_smime()}
        </button>
      </div>
    </div>
  {/if}
  <!-- Primary toggle: a `rt-btn` so the encrypt toggle is visually
       a sibling to the Attach / NC Files / Talk / Event buttons
       in the other panels.  Stack-neutral — drives PGP or S/MIME
       depending on `cryptoStack`. -->
  <button
    type="button"
    class="rt-btn"
    class:is-active={encryptEnabled}
    title={encryptEnabled
      ? m.compose_crypto_encrypt_title_active()
      : m.compose_crypto_encrypt_title()}
    aria-pressed={encryptEnabled}
    onclick={() => {
      encryptEnabled = !encryptEnabled
      // Encrypt and Sign-only are mutually exclusive — encrypt
      // already implies a signature inside the envelope, so
      // leaving both on would be redundant and would force the
      // UI to clarify which mode wins.  Flipping encrypt on
      // therefore clears sign-only.
      if (encryptEnabled) {
        signOnlyEnabled = false
      } else if (!signOnlyEnabled) {
        pgpPassphrase = ''
      }
    }}
  >
    <span class="rt-btn-icon">
      <Icon name={encryptEnabled ? 'encrypted' : 'lock'} size={20} />
    </span>
    <span class="rt-btn-label">
      {encryptEnabled ? m.compose_crypto_encrypt_active() : m.compose_crypto_encrypt()}
    </span>
  </button>
  <!-- #341 — sign-only sibling toggle.  Same `rt-btn` shape so it
       reads as a peer of the Encrypt toggle; mutually exclusive
       with Encrypt (see the onclick comment above for why).  The
       body stays in cleartext; the recipient verifies origin via
       the detached signature in the second body part. -->
  <button
    type="button"
    class="rt-btn"
    class:is-active={signOnlyEnabled}
    title={signOnlyEnabled
      ? m.compose_crypto_sign_title_active()
      : m.compose_crypto_sign_title()}
    aria-pressed={signOnlyEnabled}
    onclick={() => {
      signOnlyEnabled = !signOnlyEnabled
      if (signOnlyEnabled) {
        encryptEnabled = false
      } else if (!encryptEnabled) {
        pgpPassphrase = ''
      }
    }}
  >
    <span class="rt-btn-icon">
      <Icon name="lock" size={20} />
    </span>
    <span class="rt-btn-label">
      {signOnlyEnabled ? m.compose_crypto_sign_active() : m.compose_crypto_sign()}
    </span>
  </button>
  <!-- Passphrase entry only when the selected mode needs our private
       key (any PGP mode, or S/MIME sign-only) AND the account hasn't
       opted into "Unlock automatically" (#341).  S/MIME *encrypt*
       needs no passphrase (recipient certs only), so the row stays
       hidden there.  When the opt-in is on the passphrase ships from
       the OS keychain at send time, so we render a small "auto-unlock"
       affordance in place of the input. -->
  {#if needsPassphrase}
    {#if autoUnlockForCompose}
      <div class="flex items-center gap-2 px-2 text-xs text-surface-500">
        <Icon name="lock" size={16} />
        <span>
          {cryptoStack === 'smime'
            ? m.compose_smime_auto_unlock_active()
            : m.compose_pgp_auto_unlock_active()}
        </span>
      </div>
    {:else}
      <div class="flex items-center gap-2 px-2">
        <label for="pgp-passphrase-input" class="text-xs text-surface-500 whitespace-nowrap">
          {cryptoStack === 'smime'
            ? m.compose_crypto_passphrase_label_smime()
            : m.compose_crypto_passphrase_label_pgp()}
        </label>
        <PasswordInput
          id="pgp-passphrase-input"
          class="w-56"
          inputClass="text-xs px-2 py-1 rounded-lg"
          placeholder={m.compose_crypto_passphrase_placeholder()}
          bind:value={pgpPassphrase}
          disabled={sending}
        />
      </div>
    {/if}
  {/if}
{/snippet}

{#if showNcPicker}
  <NextcloudFilePicker
    {shareLabel}
    onpicked={(picked) => {
      // Stamp a content_id on each newly-arrived attachment so the
      // `/` editor shortcut can reference it — the Nextcloud picker
      // doesn't carry the field in its own `Attachment` shape, so
      // Compose is the earliest point where we can assign one.
      const stamped = picked.map((a) => ({ ...a, content_id: makeContentId() }))
      attachments = [...attachments, ...stamped]
      for (const a of stamped) {
        prewarmAttachmentThumb({
          bytes: a.data,
          contentType: a.content_type,
          filename: a.filename,
          cacheKey: a.content_id,
        })
      }
    }}
    onlinks={(links) => {
      // Track every share that's been minted from this Compose so a
      // later edit of To / Cc / Bcc can re-PUT a fresh `For: …`
      // label onto each one (#91 follow-up).  See `$effect` below.
      createdShares = [...createdShares, ...links]
      // Drop a small "Shared via Nextcloud" block at the end of the
      // message body. Each link is its own paragraph so it survives
      // mail clients that strip styling. We escape the filename text
      // (URLs themselves only need href-quoting, not body-escaping).
      const esc = (s: string) =>
        s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')
      // Tag each anchor with the share's id + owning Nextcloud
      // account id (#193).  When the draft is later deleted (from
      // the mail list, or via the explicit Cancel after reopen)
      // the cleanup pass scans the body for these markers and
      // calls `delete_nextcloud_share` for each one — without the
      // markers there'd be no way to map a `https://…/s/<token>`
      // URL back to the share record we need to delete.
      const items = links
        .map(
          (l) =>
            `<p>🔗 <a href="${l.url}" data-unkai-share-id="${esc(l.id)}" data-unkai-share-nc="${esc(l.ncId)}">${esc(l.filename)}</a></p>`,
        )
        .join('')
      const block = `<p><strong>Shared via Nextcloud:</strong></p>${items}`
      // Land the block at the top of the signoff region — a
      // short share-link paragraph reads above any existing
      // meeting / Talk card so it isn't buried beneath the big
      // styled chrome (#320 + follow-up).
      editorApi?.insertAboveSignature(block)
    }}
    onclose={() => (showNcPicker = false)}
  />
{/if}

{#if showNcImagePicker}
  <!-- Image-insert flow: reuse the NC picker in "attach" mode, but
       instead of appending the bytes to the attachments list we
       inline them as `data:` URLs via the editor's `insertImage`.
       Non-image picks are ignored — the picker doesn't constrain
       file type server-side, so the UI-side filter is what keeps a
       stray `.docx` out of the body. -->
  <NextcloudFilePicker
    onpicked={async (picked) => {
      for (const p of picked) {
        if (!p.content_type.startsWith('image/')) continue
        const src = await bytesToDataUrl(p.data, p.content_type)
        editorApi?.insertImage(src)
      }
    }}
    onclose={() => (showNcImagePicker = false)}
  />
{/if}

{#if showFormModal && ncAccountId}
  <!-- Form title prompt (#572).  Title only — the questions belong
       to the Nextcloud editor that opens right after. -->
  <div
    class="fixed inset-0 flex items-center justify-center bg-black/50"
    style="z-index: 60"
    role="dialog"
    aria-modal="true"
    tabindex="-1"
    onkeydown={onFormModalKeydown}
    onmousedown={(e) => {
      if (e.target === e.currentTarget && !creatingForm) showFormModal = false
    }}
  >
    <div class="glass-float rounded-2xl w-[28rem] max-w-full p-5">
      <h3 class="text-base font-semibold mb-1">{m.compose_form_modal_title()}</h3>
      <p class="text-xs text-on-glass-muted mb-3">{m.compose_form_modal_hint()}</p>
      <label class="block text-xs text-on-glass-muted mb-1" for="compose-form-title">
        {m.compose_form_name_label()}
      </label>
      <!-- svelte-ignore a11y_autofocus -->
      <input
        id="compose-form-title"
        class="input w-full text-sm px-2 py-1.5 rounded-lg mb-3"
        placeholder={m.compose_form_name_placeholder()}
        bind:value={formTitle}
        disabled={creatingForm}
        autofocus
      />
      {#if formError}
        <p class="text-xs text-error-500 mb-3 wrap-break-word">{formError}</p>
      {/if}
      <!-- Icon-only footer (project button vocabulary): `close`
           cancels, `plus` (filled primary) creates + inserts. -->
      <div class="flex justify-end gap-2">
        <button
          class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center"
          disabled={creatingForm}
          onclick={() => (showFormModal = false)}
          title={m.compose_form_cancel()}
          aria-label={m.compose_form_cancel()}
        ><Icon name="close" size={14} /></button>
        <button
          class="btn btn-sm preset-filled-primary-500 inline-flex items-center justify-center"
          disabled={creatingForm}
          onclick={() => void createFormFromCompose()}
          title={m.compose_form_submit()}
          aria-label={m.compose_form_submit()}
        ><Icon name={creatingForm ? 'loading' : 'plus'} size={14} /></button>
      </div>
    </div>
  </div>
{/if}

{#if showTalkModal && ncAccountId}
  <CreateTalkRoomModal
    ncId={ncAccountId}
    initialName={subject}
    initialParticipants={recipients()}
    deferParticipants={true}
    onclose={() => (showTalkModal = false)}
    oncreated={onTalkRoomCreated}
  />
{/if}

<!-- #152 — EventEditor in stage mode for the "Event" button on
     the Meetings tab.  The editor mounts only when
     `showEventEditor` is true; on save we cache the staged
     details and create the actual CalDAV event after send. -->
{#if showEventEditor && editorDraftSeed}
  <EventEditor
    mode="stage"
    calendars={editorCalendars}
    draft={editorDraftSeed}
    onclose={onEventEditorClose}
    onsaved={onEventEditorSaved}
  />
{/if}

<style>
  /* Compose-toolbar buttons (#103).  Stacked icon + tiny label so
     each action stays compact in the unified toolbar row.  The
     `:global` is needed because these buttons render inside the
     RichTextEditor's `actionsTrailing` snippet — Svelte scopes
     parent styles to the parent's DOM, but snippet contents land
     in the child component's tree.
     The Save button uses `.ctb` (compact stacked icon + label).
     Send has its own `.ctb-send` rule below — wider rectangle,
     icon + label in a row, primary-filled. */
  :global(.ctb) {
    display: inline-flex;
    flex-direction: column;
    align-items: center;
    gap: 0.15rem;
    padding: 0.5rem 0.75rem;
    border-radius: 0.5rem;
    line-height: 1;
    color: var(--text-on-glass);
    cursor: pointer;
    transition: background-color 150ms ease-out, color 150ms ease-out;
  }
  /* Theme-derived translucent hover (#451) — matches the
     hover:bg-primary-500/10 accent the Tailwind chrome uses. */
  :global(.ctb:hover:not(:disabled)) {
    background: color-mix(in oklab, var(--color-primary-500) 10%, transparent);
  }
  :global(.ctb:disabled) {
    opacity: 0.5;
    cursor: not-allowed;
  }
  /* #152: bumped from 16px / 10px to 22px / 12px so the
     trailing send / discard / save trio reads at the same
     visual weight as the resized ribbon panel buttons. */
  :global(.ctb-icon) {
    font-size: 1.375rem;
  }
  :global(.ctb-label) {
    font-size: 0.75rem;
    line-height: 1;
    white-space: nowrap;
  }
  /* Send button — primary action, gets the rectangular pill
     treatment so it reads as the obvious commit button.  Icon
     and label are centered as a cluster but with a generous gap
     between them — sits halfway between the original tight-
     cluster look and the full edge-to-edge `space-between`
     spread. */
  :global(.ctb-send) {
    display: inline-flex;
    flex-direction: row;
    align-items: center;
    justify-content: center;
    gap: 1.25rem;
    min-width: 7.5rem;
    padding: 0.625rem 1.25rem;
    border-radius: 0.5rem;
    font-size: 0.9375rem;
    font-weight: 600;
    line-height: 1;
    border: none;
    cursor: pointer;
    color: white;
    background: var(--color-primary-500, #3b82f6);
    transition: background-color 100ms ease;
  }
  :global(.ctb-send:hover:not(:disabled)) {
    background: var(--color-primary-600, #2563eb);
  }
  :global(.ctb-send:disabled) {
    opacity: 0.5;
    cursor: not-allowed;
  }
</style>
