<script lang="ts">
  /**
   * MailView — the right-hand reading pane.
   *
   * Given an account + folder + UID, calls `fetch_message` to pull the
   * full message (headers + body) from the IMAP server. Renders plain
   * text if we have it, otherwise falls back to inline-rendered HTML
   * sanitized by DOMPurify (scripts and dangerous attributes stripped)
   * with remote images blocked by default.
   */

  import * as api from './api'
  import { escapeHtml, sanitizeMailHtml } from './mailHtml'
  import { blockRemoteContent, mayLoadUnasked } from './remoteContent'
  import { linkify } from './linkify'
  import RemoteImagesBanner from './RemoteImagesBanner.svelte'
  import { formatError } from './errors'
  import { isArchive } from './archives'
  import { prepareLinks } from './links'
  import type { LinkSafetySummary } from './linkSafety'
  import LinkSafetyBox from './LinkSafetyBox.svelte'
  import MailBody from './MailBody.svelte'
  import { foldQuotedBlocks } from './quotedBlocks'
  import { m } from '../paraglide/messages'
  import NextcloudFilePicker from './NextcloudFilePicker.svelte'
  import MoveFolderPicker from './MoveFolderPicker.svelte'
  import FileTypeIcon from './FileTypeIcon.svelte'
  import Icon from './Icon.svelte'
  import PasswordInput from './PasswordInput.svelte'
  import CryptoChips from './CryptoChips.svelte'
  import AttachmentThumb, { seedThumbFromBase64 } from './AttachmentThumb.svelte'
  import CalendarInviteCard, { type InviteSummary } from './CalendarInviteCard.svelte'
  import { openMailInStandaloneWindow } from './standaloneMailWindow'
  import {
    isMarkdownAttachment,
    isOfficeAttachment,
    isPdfAttachment,
    openAttachment,
  } from './attachmentOpen'
  import {
    addTrustedSender,
    getSenderAddress,
    isSenderTrusted,
  } from './trustedSenders'
  import {
    applyInlineImages,
    buildInlineImageUrls,
    collectCidImageRefs,
    inlineImageBlob,
  } from './inlineImages'
  import {
    ensureReadableEmailText,
    parseCssColor,
    type Rgb,
  } from './emailContrast'
  import { onDestroy } from 'svelte'
  import type { MessageRef } from './messageRef'

  interface EmailAttachment {
    filename: string
    content_type: string
    size: number | null
    /**
     * Stable index of this part inside the original MIME tree, used by
     * the backend to re-fetch and extract just this attachment's bytes
     * without retransmitting the rest of the message.
     */
    part_id: number
    /** RFC 2392 Content-ID — present on attachments referenced inline
     *  via `<a href="cid:…">` in the body. Used to route those
     *  anchor clicks to the right attachment in `attachmentClicked`. */
    content_id?: string | null
  }

  /** Compose shows the quoted mail the way the user has it on screen. */
  type RemoteImagesState = { remote_images_shown: boolean }
  type AnsweredMail = Email & RemoteImagesState & { uid: number }

  interface Email {
    id: string
    account_id: string
    folder: string
    from: string
    to: string[]
    cc: string[]
    subject: string
    body_text: string | null
    body_html: string | null
    date: string
    is_read: boolean
    is_starred: boolean
    has_attachments: boolean
    attachments: EmailAttachment[]
    /** Kebab-case protection tag from the receive path (#57).
     *  `"encrypted"` — message was PGP-encrypted; we decrypted it
     *  locally.  `"signed"` — `multipart/signed` outer (detection
     *  only for now).  `"signed-and-encrypted"` — both.
     *  `"encrypted-cannot-decrypt"` — encrypted message that the
     *  receive path couldn't unwrap (JMAP no-raw-blob fallback);
     *  the UI renders a banner instead of a chip.
     *  `null` for plaintext mail. */
    protection?: string | null
    /** Kebab-case verification outcome from the receive path
     *  (`"valid"` | `"invalid"` | `"unknown-signer"`).
     *  `null` for unsigned mail. */
    signature_status?: string | null
    /** Hex fingerprint of the verified signer.  Only present when
     *  `signature_status === "valid"`. */
    signer_fingerprint?: string | null
    /** Local-only pin state (#414), overlaid from the cache by the
     *  fetch paths. */
    is_pinned?: boolean
    /** Sender-declared priority from the `X-Priority:` /
     *  `Importance:` headers (#414): `'high'` / `'low'`, absent =
     *  normal. */
    priority?: string | null
    /** User-set priority override (#414): `'high'` / `'normal'` /
     *  `'low'`.  Wins over `priority` for the badge. */
    priority_override?: string | null
    /** RFC 5322 Message-ID (#277), bracket-free.  Used here to look
     *  up sent-mail receipt status (#416). */
    message_id?: string | null
    /** `Disposition-Notification-To:` value (#416) — the sender
     *  asked for a read receipt, addressed to this mailbox.  Absent
     *  for ordinary mail (and suppressed by the backend when it
     *  points at the reading account's own address). */
    mdn_requested_to?: string | null
    /** What already happened about that request (#416): `'sent'` |
     *  `'declined'`, absent = not yet decided.  Local-only overlay
     *  from the cache — keeps the banner from asking twice. */
    mdn_handled?: string | null
    /** The message carries an invitation, maybe not as an attachment.
     *  Never set on a cached copy. */
    has_calendar?: boolean
  }

  /** Receipt-tracking state for a sent mail (#416), from the
   *  `get_receipt_status` IPC.  `disposition: null` = requested but
   *  nothing back yet. */
  interface SentReceiptStatus {
    requested_at: number
    disposition: string | null
    disposition_at: number | null
    reporter: string | null
  }

  interface Props {
    accountId: string
    folder?: string
    uid: number | null
    onread?: (mail: MessageRef, read: boolean) => void
    /** Fire after the flag / pin / priority toggles (#414) commit so
        the parent can mutate the matching MailList envelope in place
        — same plumbing as `onread`.  MailList re-derives its row
        order from the mutation, so a pin flip re-sorts the list
        without a refetch. */
    onflagchanged?: (mail: MessageRef, flagged: boolean) => void
    onpinchanged?: (mail: MessageRef, pinned: boolean) => void
    onprioritychanged?: (mail: MessageRef, priority: string | null) => void
    /** Fire once the open message's encryption / signature state is
        known from the network fetch or an auto-decrypt (#644), so the
        parent can update the matching MailList row's badge in place.
        Opening a signed mail is what checks its signature, so without
        this the row would keep its unverified "Signed" badge until
        the next list refresh. */
    oncryptostatus?: (
      mail: MessageRef,
      protection: string | null,
      signatureStatus: string | null,
    ) => void
    /** Live mirror of the open message's mail-list row (#414
        follow-up).  When present, the flag / pin / priority toggles
        render from THIS instead of the locally-fetched `email` copy,
        so a toggle made in the list while the message is open
        updates the reading-pane buttons immediately.  The parent
        passes the same envelope object MailList mutates
        optimistically; `null` (standalone windows, no matching row)
        falls back to `email`'s own fields. */
    listState?: {
      is_starred?: boolean
      is_pinned?: boolean
      priority?: string | null
      priority_override?: string | null
    } | null
    onreply?: (mail: AnsweredMail) => void
    onreplyall?: (mail: AnsweredMail) => void
    onforward?: (mail: AnsweredMail) => void
    /** Open the "Create Talk room" flow seeded from this email's
        subject + thread participants. Wired from `App.svelte` so the
        resulting Compose window stacks on top of the inbox view. */
    onrespondwithmeeting?: (mail: AnsweredMail) => void
    /** Save the email as a Nextcloud note. The handler in
        `App.svelte` picks the NC account and POSTs to the Notes
        API — we just hand over the email so the title/body are
        sourced consistently with what's currently visible. */
    onsavenote?: (mail: Email) => void
    /** Create a Nextcloud task seeded from this email (#92).
        The handler in `App.svelte` picks the NC account + first
        task list and writes a VTODO whose `URL` is the
        `mail://account/folder/uid` ref so the task carries a
        clickable backlink to the source message.  Mirrors
        `onsavenote`'s ergonomics — we hand over the email + its
        UID so the title / source-link are sourced from the
        currently-rendered message. */
    oncreatetask?: (mail: Email & { uid: number }) => void
    /** True when the currently selected folder is the account's
        Drafts mailbox. Swaps the toolbar over from the reply/forward
        cluster to a single "Edit" action, because Reply-to-a-draft
        doesn't model anything useful. */
    isDraftsFolder?: boolean
    /** True when the currently selected folder is the account's
        Sent mailbox.  Used to suppress the iMIP RSVP card for
        invites the user themselves sent — you don't reply to your
        own meeting requests, and showing Accept/Decline on a
        message in Sent is misleading. */
    isSentFolder?: boolean
    /** Open the shown draft back in Compose for editing. Fires only
        from the "Edit" button inside the drafts toolbar. */
    oneditdraft?: (mail: AnsweredMail) => void
    /** Fires after the message has been successfully archived or
        deleted on the server.  The removed mail is passed back so the
        parent can compute the "next" message to open (auto-advance
        behaviour) instead of forcing the user back to the empty
        reading-pane state. */
    onmessageremoved?: (removed: MessageRef) => void
    /** App-wide default for "render HTML email on a white canvas".
        When true the body wrapper gets a forced white background and
        dark text so emails designed for a light page stay readable in
        dark mode. The user can override per message via a toolbar
        toggle. */
    forceWhiteBackground?: boolean
    /** App-wide opt-in (#197) for "always load remote images".
        When true, the per-message blocking pipeline is bypassed —
        every HTML mail renders with its remote images loaded and
        the "Remote images are blocked" banner doesn't appear.
        Trades the privacy default for convenience. */
    autoLoadRemoteImages?: boolean
    /** App-wide master toggle (#165) for the URLhaus link
     *  checker.  When true, unsafe links in the rendered body
     *  get a red "Unsafe" pill (clicks go through a confirm
     *  modal) and an all-clear box renders under the action bar
     *  when every link checked out (#482).  When false, links
     *  open without interception. */
    linkCheckEnabled?: boolean
    /** True when this `MailView` is the root of a popped-out
        standalone window (#104).  Hides the "Open in window"
        button (no point inside the window it would open) and
        otherwise behaves identically. */
    inStandaloneWindow?: boolean
    /** Bindable refresh hint — see the equivalent prop on
     *  `MailList`.  The network re-fetch after the cache paint
     *  flips this true; `App.svelte` aggregates it with
     *  MailList's flag and shows a calm spinner on the
     *  IconRail's active-account avatar (#161). */
    refreshing?: boolean
    /** UIDs of every member of the thread the open message
     *  belongs to (#289 follow-up).  Populated only when the
     *  open message is the *head* of a multi-member thread
     *  (the row that carries the count badge in MailList); `null`
     *  otherwise.  When non-null, the archive button sweeps the
     *  whole conversation in a single batched IMAP move instead
     *  of archiving only the head row.  Move-to-folder is handled
     *  in MailList already (via `affectedEnvelopes`), so this
     *  prop only drives archive here. */
    threadMemberUids?: number[] | null
  }
  let {
    accountId,
    folder = 'INBOX',
    uid,
    onread,
    onflagchanged,
    onpinchanged,
    onprioritychanged,
    oncryptostatus,
    listState = null,
    onreply,
    onreplyall,
    onforward,
    onrespondwithmeeting,
    onsavenote,
    oncreatetask,
    isDraftsFolder = false,
    isSentFolder = false,
    oneditdraft,
    onmessageremoved,
    inStandaloneWindow = false,
    forceWhiteBackground = true,
    autoLoadRemoteImages = false,
    linkCheckEnabled = true,
    refreshing = $bindable(false),
    threadMemberUids = null,
  }: Props = $props()

  let email = $state<Email | null>(null)
  let loading = $state(false)
  /** Why there is no mail to show. */
  let error = $state('')
  /** What went wrong with a mail that is still there, shown above it. */
  let actionError = $state('')

  /** Counts the mails opened here.  Whatever waits for something must
   *  check with `whileOpen` afterwards whether its mail is still open, or
   *  it changes another one. */
  let openCount = 0
  function whileOpen(): () => boolean {
    const mine = openCount
    return () => mine === openCount
  }
  onDestroy(() => {
    openCount += 1
  })

  /** #57 — PGP decrypt prompt state.  Lives in MailView (not in
   *  the chip subcomponent) so the IPC result swaps the local
   *  `email` state directly, no event plumbing.  All three are
   *  reset whenever the user opens a different message (see the
   *  `$effect` in `load()`) so a passphrase typed on one mail
   *  never leaks into another. */
  let decryptPassphrase = $state('')
  let decrypting = $state(false)
  let decryptError = $state('')

  /** #341 — passphrase held for the duration of the current
   *  message view, so attachment opens / downloads / prints /
   *  save-to-Nextcloud can re-decrypt the encrypted inner MIME
   *  tree without prompting per click.  Set on successful body
   *  decrypt (carried over from `decryptPassphrase` before the
   *  input is wiped); cleared whenever the open message changes
   *  via `load()` so the passphrase never outlives the mail it
   *  unlocked.  Separate from `decryptPassphrase` so the DOM
   *  input still gets wiped (no plaintext-in-input footprint)
   *  while attachments stay usable for the same message session. */
  let sessionPassphrase = $state('')

  async function runDecrypt() {
    if (!email || !decryptPassphrase || decrypting) {
      return
    }
    decrypting = true
    decryptError = ''
    const stillOpen = whileOpen()
    const passphrase = decryptPassphrase
    try {
      // Pull `(account, folder, uid)` off the existing email
      // record — the message stays selected while we re-fetch,
      // so the props the parent component holds for `accountId`,
      // `folder`, and `uid` haven't changed.
      const uidNum = Number(email.id.split(':').pop())
      const decrypted = await api.crypto.decryptMessage({
        accountId: email.account_id,
        folder: email.folder,
        uid: uidNum,
        pgpPassphrase: passphrase,
      })
      if (!stillOpen()) return
      email = decrypted
      // #341 — stash the passphrase so attachment fetches for this
      // same message session can use `download_decrypted_attachment`
      // without re-prompting.  Done BEFORE wiping the input so the
      // session value carries through.
      sessionPassphrase = passphrase
      // Clear the passphrase the moment the IPC resolves so it
      // never lingers on the heap or in a DOM input that the
      // user could leave open.
      decryptPassphrase = ''
    } catch (e: any) {
      // Strip the `Crypto: ` variant prefix from UnkaiError so the
      // user sees a clean sentence in the badge ("Wrong encryption
      // passphrase") rather than "Crypto: Wrong encryption
      // passphrase".  Log-side errors still carry the prefix via
      // the IPC channel, so debugging info isn't lost.
      const raw = formatError(e) || m.mail_decrypt_failed()
      if (stillOpen()) decryptError = raw.replace(/^Crypto:\s*/i, '')
    } finally {
      if (stillOpen()) decrypting = false
    }
  }

  /** #341 — does the open message need the decrypt-aware attachment
   *  fetch path?  True when the receive layer tagged it as PGP-
   *  encrypted (either flavour); false for plaintext and
   *  signed-only mail.  `encrypted-cannot-decrypt` (JMAP fallback)
   *  also returns false because we can't decrypt locally anyway —
   *  the UI surfaces a different banner for that case. */
  function emailNeedsDecryptedAttachmentFetch(em: Email | null): boolean {
    const p = em?.protection
    return p === 'encrypted' || p === 'signed-and-encrypted'
  }

  /** #341 — does the open email's cached body look like it still
   *  needs decrypting?  Auto-decrypt-on-load reuses this to skip
   *  the keychain round-trip when the cache already holds the
   *  plaintext from a previous successful Decrypt. */
  function emailBodyLooksEncrypted(em: Email | null): boolean {
    if (!emailNeedsDecryptedAttachmentFetch(em)) return false
    const text = (em?.body_text ?? '').trim()
    const html = (em?.body_html ?? '').trim()
    return text.length === 0 && html.length === 0
  }

  /** #341 — mirrors `unlocks_automatically` for the currently
   *  open account.  Refreshed alongside the message load below.
   *  Drives two things:
   *    - the attachment-fetch gate (`fetchAttachmentBytes` can let
   *      a fetch through with an empty session passphrase because
   *      the backend will resolve it via the keychain),
   *    - the auto-decrypt-on-load attempt (we only call
   *      `try_auto_decrypt_message` when the toggle is on, so
   *      opt-out accounts don't pay a wasted IPC). */
  let autoUnlockForAccount = $state(false)

  /** Sentinel error string — thrown by `fetchAttachmentBytes` when
   *  the message is encrypted but we don't have a session passphrase
   *  in hand.  Caught by the per-action wrappers below so the
   *  surfaced error reads as a clear UX hint ("re-enter passphrase")
   *  rather than a raw IPC error. */
  const DECRYPT_REQUIRED_MARKER = '__unkai_decrypt_required__'

  /** #341 — encryption-aware single source of truth for "give me the
   *  decoded bytes of attachment X on the open message".  Routes to
   *  `download_decrypted_attachment` (with the session passphrase)
   *  when the message is encrypted, and to the plain
   *  `download_email_attachment` otherwise.  Throws the
   *  `DECRYPT_REQUIRED_MARKER` sentinel when an encrypted message
   *  has no session passphrase available (e.g. the user opened it
   *  from cache without re-running the Decrypt flow) so each call
   *  site can surface a consistent "please re-decrypt first" hint
   *  without each one having to reproduce the conditional. */
  async function fetchAttachmentBytes(att: EmailAttachment): Promise<Uint8Array<ArrayBuffer>> {
    if (!email || uid == null) {
      throw new Error(m.mail_view_none_open())
    }
    if (emailNeedsDecryptedAttachmentFetch(email)) {
      // #341 — let the IPC through with an empty pgpPassphrase
      // when this account opted into "Unlock automatically"; the
      // backend resolves the passphrase via the OS keychain in
      // that case.  Only when *neither* a manually-typed session
      // passphrase nor an auto-unlock entry is in scope do we
      // surface the DECRYPT_REQUIRED_MARKER short-circuit, which
      // the wrapping handlers translate to a friendly "please
      // re-decrypt first" message.
      if (!sessionPassphrase && !autoUnlockForAccount) {
        throw new Error(DECRYPT_REQUIRED_MARKER)
      }
      return await api.crypto.downloadDecryptedAttachment({
        accountId: email.account_id,
        folder: email.folder,
        uid,
        partId: att.part_id,
        pgpPassphrase: sessionPassphrase,
      })
    }
    return await api.mail.downloadEmailAttachment({
      accountId: email.account_id,
      folder: email.folder,
      uid,
      partId: att.part_id,
    })
  }

  /** Convert the sentinel from `fetchAttachmentBytes` into the UI's
   *  inline-error string.  Other errors fall through with the normal
   *  `formatError` treatment. */
  function formatAttachmentFetchError(e: unknown, fallback: string): string {
    if (e instanceof Error && e.message === DECRYPT_REQUIRED_MARKER) {
      return m.mail_view_attachment_decrypt_required()
    }
    return formatError(e) || fallback
  }

  // ── Inline body images (#471) ────────────────────────────────
  //
  // `<img src="cid:logo@example">` points at one of the message's
  // own MIME parts.  The webview can't resolve that scheme, so
  // without this the images the sender meant to appear *in* the body
  // render as nothing — they only ever showed up as attachment chips.
  //
  // Flow: after a body lands, scan it for cid references; if there
  // are any, pull every referenceable image part in one IPC
  // (`fetch_inline_images` — one server round-trip for the whole
  // message, not one per image), turn each into an object URL, and
  // let `processEmailHtml` rewrite the sources.
  //
  // Unlike *remote* images these need no "Show images" opt-in: the
  // bytes are already inside the message, so rendering them phones
  // nobody home and leaks no read receipt.

  /** Lookup key (cid / filename, normalised) → object URL. */
  let inlineImageUrls = $state<Record<string, string>>({})

  /** True from "this body has cid images" until the fetch settles.
   *  Keeps unresolved images invisible while in flight instead of
   *  flashing broken-image icons for the length of a network fetch. */
  let inlineImagesLoading = $state(false)

  /** The object URLs we own, for revoking.  Deliberately not
   *  `$state` — nothing renders off it, and mutating it must not
   *  invalidate the body. */
  let inlineImageObjectUrls: string[] = []

  /** Which (message, body) we last fetched for, so the effect below
   *  doesn't refetch on every unrelated state change.  Plain `let`
   *  for the same reason. */
  let inlineImagesKey = ''

  function revokeInlineImageUrls() {
    for (const url of inlineImageObjectUrls) URL.revokeObjectURL(url)
    inlineImageObjectUrls = []
  }

  onDestroy(revokeInlineImageUrls)

  $effect(() => {
    const em = email
    const u = uid
    const html = em?.body_html ?? ''
    if (!em || u == null || !html) return
    // Body length is a cheap proxy for "the body changed" — the
    // case that matters is an encrypted message whose plaintext
    // arrives after the first render.
    const key = `${em.account_id}::${em.folder}::${u}::${html.length}`
    if (key === inlineImagesKey) return
    inlineImagesKey = key
    const doc = new DOMParser().parseFromString(html, 'text/html')
    if (collectCidImageRefs(doc).length === 0) {
      // Nothing inline — the overwhelmingly common case.  No IPC,
      // and drop the pending state so a previous message's flag
      // can't strand this body.
      inlineImagesLoading = false
      return
    }
    inlineImagesLoading = true
    void loadInlineImages(em, u)
  })

  /** Fetch and register the message's inline image parts.  Failures
   *  are swallowed to a console warning on purpose: a body image
   *  that won't load is a cosmetic problem, and an error banner over
   *  a readable message would be worse than the missing logo. */
  async function loadInlineImages(em: Email, u: number) {
    const stillOpen = whileOpen()
    const encrypted = emailNeedsDecryptedAttachmentFetch(em)
    // Encrypted and no way to decrypt yet — the user hasn't entered
    // the passphrase for this message and the account isn't on
    // auto-unlock.  Decrypting sets a new body, which re-runs the
    // effect above with a fresh key, so this isn't a dead end.
    if (encrypted && !sessionPassphrase && !autoUnlockForAccount) {
      inlineImagesLoading = false
      return
    }
    try {
      const parts = await api.mail.fetchInlineImages({
        accountId: em.account_id,
        folder: em.folder,
        uid: u,
        // Empty string is meaningful for auto-unlock accounts (the
        // backend resolves the passphrase from the keychain); the
        // key must be absent entirely for plaintext mail.
        ...(encrypted ? { pgpPassphrase: sessionPassphrase } : {}),
      })
      // The user moved on while we were fetching — drop the result
      // rather than painting one message's images onto another.
      if (!stillOpen()) return
      const created: string[] = []
      const urls = buildInlineImageUrls(parts, (part) => {
        const url = URL.createObjectURL(inlineImageBlob(part))
        created.push(url)
        return url
      })
      revokeInlineImageUrls()
      inlineImageObjectUrls = created
      inlineImageUrls = urls
    } catch (e) {
      console.warn('fetch_inline_images failed', e)
    } finally {
      if (stillOpen()) inlineImagesLoading = false
    }
  }

  /** Pre-fetch persisted thumbnails for one message and seed
   *  the in-memory thumb cache so AttachmentThumb's first
   *  mount hits straight away (no bytesProvider call, no
   *  codec activity).  Awaited from `load()` *before* `email`
   *  is assigned so the chip strip never mounts ahead of the
   *  cache. */
  async function seedAttachmentPreviews(
    acc: string,
    fld: string,
    u: number,
  ): Promise<void> {
    try {
      const rows = await api.mail.getAttachmentPreviews(
        { accountId: acc, folder: fld, uid: u },
      )
      for (const r of rows) {
        seedThumbFromBase64({
          cacheKey: `${acc}::${fld}::${u}::${r.partId}`,
          mime: r.mime,
          base64: r.base64,
        })
      }
    } catch (e) {
      console.warn('get_attachment_previews failed', e)
    }
  }

  // ── Calendar invite (#58 / iMIP) ──────────────────────────────
  // Inbound mail carrying a `text/calendar` attachment surfaces an
  // RSVP card above the body with Accept / Decline / Tentative
  // buttons.  We detect the attachment by content-type, fetch its
  // bytes through `fetchAttachmentBytes`,
  // hand them to `parse_event_invite` for a slim summary, and
  // mount `CalendarInviteCard` with the result.
  let invite = $state<InviteSummary | null>(null)

  /** Senders disagree about the type of a calendar file, so its name
   *  counts as well. */
  function pickInviteAttachment(em: Email): EmailAttachment | null {
    return (
      em.attachments.find((a) => {
        const type = a.content_type.toLowerCase()
        return (
          ['text/calendar', 'application/ics', 'application/ical'].some((t) => type.startsWith(t)) ||
          /\.(?:ics|ical|icalendar)$/i.test(a.filename)
        )
      }) ?? null
    )
  }

  /** The body the invitation was looked for in.  Reading it takes another
   *  download, so it happens once, and not again for every flag. */
  let inviteChecked = ''

  $effect(() => {
    const em = email
    if (!em || uid == null) return
    const att = pickInviteAttachment(em)
    // A calendar next to the text is no attachment.  Only the server's
    // copy tells whether there is one.
    if (!att && !em.has_calendar) return
    // Decrypting can reveal the attachments of a mail.
    const key = `${em.protection ?? ''}:${att?.part_id ?? 'body'}`
    if (key === inviteChecked) return
    const encrypted = emailNeedsDecryptedAttachmentFetch(em)
    if (encrypted && (!att || (!sessionPassphrase && !autoUnlockForAccount))) return
    inviteChecked = key
    void loadInvite(em, uid, att)
  })

  async function loadInvite(em: Email, mailUid: number, att: EmailAttachment | null) {
    const stillOpen = whileOpen()
    try {
      const bytes = att
        ? await fetchAttachmentBytes(att)
        : await api.calendar.downloadCalendarFromMessage({
            accountId: em.account_id,
            folder: em.folder,
            uid: mailUid,
          })
      if (!bytes || !stillOpen()) return
      const summary = await api.calendar.parseEventInvite({ bytes })
      if (!stillOpen()) return
      // Nobody can act on an answer (`REPLY`) or a published calendar.
      const method = summary.method?.toUpperCase()
      if (method && method !== 'REQUEST' && method !== 'CANCEL') return
      // Remember a cancelled meeting, so that the original invitation
      // can't be accepted any more.
      if (method === 'CANCEL') {
        void api.calendar
          .recordCancelledInvite({ uid: summary.uid })
          .catch((e) => console.warn('record_cancelled_invite failed', e))
      }
      invite = summary
    } catch (e) {
      console.warn('parse_event_invite failed:', e)
    }
  }

  // Note: the RSVP card no longer needs an `accountEmail`
  // prop — `respond_to_invite` resolves the responding
  // address from NC's user profile server-side, which is what
  // Sabre uses internally to identify the responding attendee
  // anyway.  Single source of truth, no client-side guessing.

  $effect(() => {
    if (uid == null) {
      openCount += 1
      email = null
      actionError = ''
      return
    }
    void load(accountId, folder, uid)
  })

  async function load(id: string, f: string, u: number) {
    const opened: MessageRef = { accountId: id, folder: f, uid: u }
    openCount += 1
    const stillOpen = whileOpen()
    loading = true
    refreshing = false
    error = ''
    actionError = ''
    invite = null
    inviteChecked = ''
    busyParts = new Set()
    savingAttachment = null
    email = null
    showImagesForMessage = false
    trustedSender = false
    whiteBackgroundOverride = null
    // #471 — inline images belong to exactly one message.  Start in
    // the "loading" state so the first paint of a body with cid
    // images doesn't flash the unresolved-image treatment before the
    // effect has even had a chance to look at it.
    revokeInlineImageUrls()
    inlineImageUrls = {}
    inlineImagesLoading = true
    inlineImagesKey = ''
    // #57 — clear any in-flight decrypt state from the previous
    // message; a passphrase the user typed for `mail A` must not
    // ride along to `mail B`.
    decryptPassphrase = ''
    decryptError = ''
    decrypting = false
    // #341 — drop the session passphrase too.  Held only for the
    // currently-open message so attachment fetches can decrypt
    // without re-prompting; opening a different message starts a
    // fresh session.
    sessionPassphrase = ''
    // #416 — read-receipt state is strictly per-message.
    mdnMode = null
    mdnBusy = false
    mdnError = ''
    receiptStatus = null
    // #341 — refresh the "Unlock automatically" mirror for the
    // account this message belongs to.  Done in parallel with the
    // cache + IMAP fetches below so the auto-decrypt attempt that
    // depends on it doesn't have to wait on an extra round-trip.
    void api.crypto.unlocksAutomatically({ accountId: id })
      .then((on) => {
        if (stillOpen()) autoUnlockForAccount = on
      })
      .catch(() => {
        // Best-effort — a keychain hiccup just means the toggle
        // visual lags by one message-open.  The IPC fallback in
        // the backend stays correct either way.
      })

    // Cache first — lets the reading pane paint instantly when the user
    // re-opens a previously read message (the common case).
    try {
      const cached = await api.mail.getCachedMessage({
        accountId: id,
        folder: f,
        uid: u,
      })
      if (cached) {
        // Resolve trust state BEFORE assigning `email`, otherwise the
        // first render of the message runs with trustedSender=false,
        // briefly flashes the "Remote images blocked" banner, and only
        // then settles into the trusted state — looks like a bug for
        // senders the user has already approved.
        // Seed the in-memory thumbnail cache (#157) *before*
        // assigning `email` — otherwise the chip strip mounts
        // first, AttachmentThumb's own effect kicks off
        // bytesProvider, and the seeded preview lands too late
        // to skip the work.  Fast: a single IPC + cheap
        // deserialise per attachment.
        await seedAttachmentPreviews(id, f, u)
        if (!stillOpen()) return
        trustedSender = isSenderTrusted(cached.from)
        email = cached
        loading = false
      }
    } catch (e: any) {
      console.warn('get_cached_message failed:', e)
    }
    if (!stillOpen()) return

    // Network refresh: pulls fresh flags / body in case the message
    // changed on the server (marked read elsewhere, updated draft, etc.).
    refreshing = email != null
    try {
      const fresh = await api.mail.fetchMessage({
        accountId: id,
        folder: f,
        uid: u,
      })
      // Seed previews here too in case the cache miss path
      // (no prior `cached`) skipped the seeding above.
      await seedAttachmentPreviews(id, f, u)
      if (!stillOpen()) return
      trustedSender = isSenderTrusted(fresh.from)
      // The user can be faster and have decrypted the cached copy.
      if (!sessionPassphrase || !emailBodyLooksEncrypted(fresh)) {
        email = fresh
        if (fresh.protection) {
          oncryptostatus?.(opened, fresh.protection, fresh.signature_status ?? null)
        }
      }
    } catch (e: any) {
      // `MessageGone` (#288 sibling): the cached envelope is a
      // ghost — the message no longer exists on the server.  The
      // backend has already evicted the cache row and fired
      // `mail-flags-updated`; we hand the gone UID up so the parent
      // auto-advances to the next neighbour (App.svelte's
      // `onMessageRemoved` does the splice + selection move).  The
      // cached body, if any, is now misleading — clear it so the
      // user doesn't see "(deleted) reply to this thread" affordances
      // on a dead message.  Pane briefly shows the friendly note
      // until the parent picks the next UID.
      if (!stillOpen()) return
      if (e === 'MessageGone') {
        email = null
        error = m.mail_view_message_gone()
        onmessageremoved?.(opened)
      } else if (email == null) {
        error = formatError(e) || m.mail_view_load_failed()
      } else {
        console.warn('fetch_message failed (showing cached):', e)
      }
    } finally {
      if (stillOpen()) {
        loading = false
        refreshing = false
      }
    }

    // #341 — auto-decrypt on open.  Calls `try_auto_decrypt_message`
    // unconditionally: the backend cheaply returns `Ok(None)` when
    // the account hasn't opted in (a single keychain query, no IMAP
    // round-trip), so opt-out users pay essentially nothing here.
    // Skip when the cached body already holds plaintext from an
    // earlier successful Decrypt — re-running the IPC would
    // re-fetch the raw bytes from IMAP for no gain.
    if (emailBodyLooksEncrypted(email)) {
      try {
        const auto = await api.crypto.tryAutoDecryptMessage({
          accountId: id,
          folder: f,
          uid: u,
        })
        if (!stillOpen()) return
        if (auto && emailBodyLooksEncrypted(email)) {
          email = auto
          // Decrypting can reveal an inner signature ("signed-and-
          // encrypted" + its verdict) the envelope couldn't know.
          oncryptostatus?.(opened, auto.protection ?? null, auto.signature_status ?? null)
          // No `sessionPassphrase` write here on purpose — the
          // backend resolved the passphrase via the keychain and
          // never handed it back to us.  Attachment fetches for
          // this same message will route through the keychain too
          // (the `autoUnlockForAccount` gate above lets them
          // bypass the empty-sessionPassphrase short-circuit).
        }
      } catch (e: any) {
        // Auto-decrypt failed (passphrase no longer unlocks, key
        // rotated, ciphertext corrupt, …).  Leave the manual
        // Decrypt button visible so the user can recover by
        // typing a fresh passphrase, and log so we can spot
        // pattern issues — but don't surface a banner here: the
        // existing protection chip + Decrypt UI already
        // communicates "this needs decrypting" clearly enough.
        console.warn('try_auto_decrypt_message failed:', e)
      }
    }

    // Mark as read — fire-and-forget. The MailList picked up an optimistic
    // cache update from the backend, and onread() lets the parent refresh
    // the envelope list so the unread styling clears immediately.
    if (!stillOpen()) return
    if (email && !email.is_read) {
      try {
        await api.mail.markAsRead({ accountId: id, folder: f, uid: u })
        if (stillOpen() && email) email.is_read = true
        onread?.(opened, true)
      } catch (e: any) {
        console.warn('mark_as_read failed:', e)
      }
    }

    // #416 — read receipts, both directions, after the message is
    // confirmed displayed (this is the "displayed" moment RFC 8098's
    // disposition reports).
    if (email && stillOpen()) {
      // Incoming request: resolve the user's never/ask/always policy.
      // `never` leaves mdnMode as-is (banner condition never true);
      // `ask` arms the banner; `always` fires the receipt silently.
      if (email.mdn_requested_to && !email.mdn_handled && !archived) {
        try {
          const settings = await api.settings.getAppSettings()
          if (stillOpen()) {
            mdnMode = settings?.mdn_response_mode ?? 'ask'
            if (mdnMode === 'always') void respondMdn(false, true)
          }
        } catch (e: any) {
          // Settings unavailable — fall back to asking; sending
          // silently without a confirmed policy is the one wrong move.
          console.warn('get_app_settings failed (receipt banner):', e)
          if (stillOpen()) mdnMode = 'ask'
        }
      }
      // Outgoing status: does this mail have a tracked receipt
      // request?  Only ever non-null for mail we sent with the
      // Compose toggle on, so the chip stays absent everywhere else.
      if (stillOpen() && email.message_id && !archived) {
        try {
          const status = await api.mail.getReceiptStatus({
            accountId: id,
            messageId: email.message_id,
          })
          if (stillOpen()) receiptStatus = status
        } catch (e: any) {
          console.warn('get_receipt_status failed:', e)
        }
      }
    }
  }

  /** Mail in an archive (#658) can be read and answered, but not moved,
   *  and nothing about it may reach the original sender. */
  const archived = $derived(isArchive(accountId))

  // ── Read receipts (#416) ──────────────────────────────────────
  /** Response policy for the open message: `'ask'` arms the banner,
   *  `'always'` already fired, `'never'`/`null` render nothing. */
  let mdnMode = $state<string | null>(null)
  let mdnBusy = $state(false)
  let mdnError = $state('')
  /** Sent-mail receipt tracking for the open message, when it asked
   *  for one. */
  let receiptStatus = $state<SentReceiptStatus | null>(null)

  /** Send (or decline) the read receipt for the open message.
   *  `automatic` marks the receipt as policy-fired (`Always` mode)
   *  so the MDN itself reports `automatic-action` per RFC 8098. */
  async function respondMdn(decline: boolean, automatic = false) {
    if (!email || uid == null || mdnBusy) return
    mdnBusy = true
    mdnError = ''
    const stillOpen = whileOpen()
    try {
      await api.mail.respondMdnRequest({ accountId, folder, uid, decline, automatic })
      // Mirror the backend's mdn_handled stamp so the banner drops
      // without a refetch.
      if (stillOpen() && email) email.mdn_handled = decline ? 'declined' : 'sent'
    } catch (e: any) {
      console.warn('respond_mdn_request failed:', e)
      if (stillOpen()) mdnError = formatError(e) || m.mail_view_mdn_failed()
    } finally {
      if (stillOpen()) mdnBusy = false
    }
  }

  /** Toggle the read state from the toolbar. Optimistic: flip the
      local flag so the button label flips immediately, then call the
      backend; revert if it fails. The parent's `onread` callback also
      fires so the mail list and sidebar badge update. */
  async function toggleRead() {
    if (!email || uid == null) return
    const mail = { accountId, folder, uid }
    const stillOpen = whileOpen()
    const next = !email.is_read
    email.is_read = next
    try {
      await api.mail.setMessageRead({ ...mail, read: next })
      onread?.(mail, next)
    } catch (e: any) {
      console.warn('set_message_read failed:', e)
      if (stillOpen() && email) email.is_read = !next
    }
  }

  // ── Flag / pin / priority (#414) ──────────────────────────────
  // Same optimistic shape as toggleRead: flip the local state so
  // the button/badge updates instantly, invoke the backend, revert
  // on failure, and notify the parent so the MailList row follows.
  //
  // Display state prefers the live `listState` row over the
  // locally-fetched `email` copy — the list row is the one both
  // surfaces mutate optimistically, so rendering from it keeps the
  // toolbar in sync with toggles made in the mail list while this
  // message is open.

  const shownFlagged = $derived(listState?.is_starred ?? email?.is_starred ?? false)
  const shownPinned = $derived(listState?.is_pinned ?? email?.is_pinned ?? false)

  async function toggleFlagged() {
    if (!email || uid == null) return
    const mail = { accountId, folder, uid }
    const stillOpen = whileOpen()
    const next = !shownFlagged
    // Notify the parent BEFORE the backend call — the toolbar
    // renders from the list row, and the flag IPC includes an IMAP
    // round-trip, so waiting for it would visibly lag the button.
    email.is_starred = next
    onflagchanged?.(mail, next)
    try {
      await api.mail.setMessageFlagged({ ...mail, flagged: next })
    } catch (e: any) {
      console.warn('set_message_flagged failed:', e)
      if (stillOpen() && email) email.is_starred = !next
      onflagchanged?.(mail, !next)
    }
  }

  async function togglePinned() {
    if (!email || uid == null) return
    const mail = { accountId, folder, uid }
    const stillOpen = whileOpen()
    const next = !shownPinned
    email.is_pinned = next
    onpinchanged?.(mail, next)
    try {
      await api.mail.setMessagePinned({ ...mail, pinned: next })
    } catch (e: any) {
      console.warn('set_message_pinned failed:', e)
      if (stillOpen() && email) email.is_pinned = !next
      onpinchanged?.(mail, !next)
    }
  }

  /** Popover for the priority picker.  Uses the project's standard
   *  outside-click dismissal idiom: the document listener is
   *  registered one tick after open so the click that opened the
   *  menu doesn't immediately dismiss it. */
  let priorityMenuOpen = $state(false)
  $effect(() => {
    if (!priorityMenuOpen) return
    const close = () => (priorityMenuOpen = false)
    const t = setTimeout(() => document.addEventListener('mousedown', close), 0)
    return () => {
      clearTimeout(t)
      document.removeEventListener('mousedown', close)
    }
  })

  /** The priority the badge/menu should reflect: user override
   *  first, then the sender-declared header value; `'normal'`
   *  renders no badge.  Reads the whole tuple from `listState`
   *  when present (never mixes the two sources — a cleared
   *  override in the list must not fall back to a stale one on
   *  the fetched copy). */
  function effectivePriority(): 'high' | 'low' | null {
    const src = listState ?? email
    const p = src?.priority_override ?? src?.priority
    return p === 'high' || p === 'low' ? p : null
  }

  async function setPriority(priority: 'high' | 'normal' | 'low') {
    if (!email || uid == null) return
    const mail = { accountId, folder, uid }
    const stillOpen = whileOpen()
    const prev = (listState ?? email)?.priority_override ?? null
    email.priority_override = priority
    onprioritychanged?.(mail, priority)
    priorityMenuOpen = false
    try {
      await api.mail.setMessagePriority({ ...mail, priority })
    } catch (e: any) {
      console.warn('set_message_priority failed:', e)
      if (stillOpen() && email) email.priority_override = prev
      onprioritychanged?.(mail, prev)
    }
  }

  function formatFullDate(iso: string): string {
    return new Date(iso).toLocaleString()
  }

  // ── Per-sender image trust (persisted in localStorage) ──────────────
  // senders the user has chosen "always show images from" live here.
  // Key format: ["user@example.com", ...] — lower-cased bare addresses.

  // Per-message "Show images" toggle; reset to false on every new message.
  let showImagesForMessage = $state(false)
  // True when the sender is in the trusted list (set in load()).
  let trustedSender = $state(false)

  // Per-message override for the white-canvas default. `null` means
  // "use the app-wide preference"; `true` / `false` flip it just for
  // the open message. Reset on every new message in load().
  let whiteBackgroundOverride = $state<boolean | null>(null)
  let effectiveWhiteBackground = $derived(
    whiteBackgroundOverride ?? forceWhiteBackground,
  )

  // ── Theme-background contrast (#472) ─────────────────────────────────
  //
  // In "use the app's theme" mode the body sits on the theme canvas
  // (near-black in dark mode), but senders write inline colours
  // assuming a white page. `emailContrast.ts` re-tints the unreadable
  // ones; the pieces here are the reactive glue and the pipeline can't
  // live without a real DOM: knowing *which* canvas is active right
  // now, and resolving colour syntaxes the pure parser doesn't know.

  // Bumped whenever `theme.ts` rewrites `data-theme` / `data-mode` on
  // <html>, so `processedHtml` re-derives (and re-tints) on a live
  // theme or light/dark flip without reopening the message.
  let themeVersion = $state(0)
  $effect(() => {
    const observer = new MutationObserver(() => {
      themeVersion++
    })
    observer.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ['data-theme', 'data-mode'],
    })
    return () => observer.disconnect()
  })

  // Canvas probe: paints a colour onto a 1×1 canvas and reads the
  // sRGB pixel back. This is how we resolve anything the pure parser
  // can't — most importantly the theme's own colours, which Skeleton
  // defines in oklch() and `getComputedStyle` hands back unconverted.
  let colorProbeCtx: CanvasRenderingContext2D | null | undefined
  function resolveCssColorViaCanvas(value: string): Rgb | null {
    try {
      if (colorProbeCtx === undefined) {
        const canvas = document.createElement('canvas')
        canvas.width = 1
        canvas.height = 1
        colorProbeCtx = canvas.getContext('2d', { willReadFrequently: true })
      }
      const ctx = colorProbeCtx
      if (!ctx) return null
      // An invalid colour leaves fillStyle unchanged — prime with a
      // sentinel so "still the sentinel afterwards" means unparseable.
      ctx.fillStyle = '#010203'
      ctx.fillStyle = value
      if (ctx.fillStyle === '#010203' && value.trim().toLowerCase() !== '#010203')
        return null
      ctx.clearRect(0, 0, 1, 1)
      ctx.fillRect(0, 0, 1, 1)
      const d = ctx.getImageData(0, 0, 1, 1).data
      return { r: d[0], g: d[1], b: d[2], a: d[3] / 255 }
    } catch {
      return null
    }
  }

  // The (canvas, base-text) pair the contrast pass judges against —
  // read live from <body>, which carries the theme's page background
  // and base font colour. Fallbacks match app.css's surface-50/900
  // ends so a probe failure degrades to sane values, not to skipping.
  function themeBaseColors(): { background: Rgb; text: Rgb } {
    const styles = getComputedStyle(document.body)
    const dark = document.documentElement.dataset.mode === 'dark'
    const resolve = (value: string): Rgb | null =>
      parseCssColor(value) ?? resolveCssColorViaCanvas(value)
    const background =
      resolve(styles.backgroundColor) ??
      (dark ? { r: 30, g: 30, b: 30, a: 1 } : { r: 250, g: 250, b: 250, a: 1 })
    const text =
      resolve(styles.color) ??
      (dark ? { r: 237, g: 237, b: 237, a: 1 } : { r: 24, g: 24, b: 24, a: 1 })
    return { background, text }
  }

  // ── HTML sanitization + image blocking ───────────────────────────────
  //
  // DOMPurify strips scripts, event handlers, and any element that can
  // execute code or load external resources (iframe, object, form…).
  // We keep inline styles so newsletter formatting survives, but we
  // forbid <style> blocks — they can't be easily scoped and could
  // clobber the app's UI classes. Most real-world HTML email uses
  // inline styles anyway (most webmail strips <style> too, so senders know).
  //
  // After DOMPurify, a second pass with DOMParser:
  //   • shows the real address of every link (see links.ts)
  //   • unless showImages is true, hides everything that would be loaded
  //     from the internet (see remoteContent.ts)

  /** Walk the body's text nodes and replace any naked http(s)
   *  URL with an `<a href>` so the link-check pass picks it up
   *  and so the user gets a clickable target (matches the
   *  behaviour of every modern mail client).  Skips text inside
   *  existing `<a>`, `<script>`, or `<style>` so we never
   *  nest anchors or rewrite code samples. */
  function autolinkPlainTextUrls(doc: Document) {
    const walker = doc.createTreeWalker(doc.body, NodeFilter.SHOW_TEXT)
    const targets: Text[] = []
    while (walker.nextNode()) {
      const text = walker.currentNode as Text
      if (/https?:\/\//i.test(text.data) && !text.parentElement?.closest('a, script, style')) {
        targets.push(text)
      }
    }
    for (const text of targets) {
      text.replaceWith(
        ...linkify(text.data).map((segment) => {
          if (segment.kind === 'text') return segment.text
          const a = doc.createElement('a')
          a.setAttribute('href', segment.href)
          a.textContent = segment.text
          return a
        }),
      )
    }
  }

  function processEmailHtml(
    cleanHtml: string,
    showImages: boolean,
    inlineUrls: Record<string, string>,
    inlineLoading: boolean,
    adjustContrast: boolean,
  ): { html: string; hadBlocked: boolean; urls: string[] } {
    if (!cleanHtml) return { html: '', hadBlocked: false, urls: [] }
    try {
      const doc = new DOMParser().parseFromString(cleanHtml, 'text/html')

      // Auto-link plain-text URLs (#165 follow-up).  Many
      // senders put a URL straight into their message body as
      // plain text — Tiptap before its `autolink` config, most
      // CLI mailers, and any hand-written HTML that just embeds
      // the URL without wrapping it in <a>.  Without this pass
      // those URLs render as text and bypass the URLhaus link
      // check entirely (the extractor only walks `<a[href]>`).
      // We also annotate cid: / mailto: text-URLs?  No — only
      // http(s), since those are what URLhaus catalogues and
      // what the open-in-browser path handles.
      autolinkPlainTextUrls(doc)

      const hadBlocked = !showImages && blockRemoteContent(doc)

      // After the images, whose placeholder has a tooltip as well: in a
      // link the address is what the user needs to see.
      const urls = prepareLinks(doc)

      // Resolve `cid:` sources against the message's own image parts
      // (#471).  Runs after the remote-image pass — which skips
      // `cid:` deliberately, since these bytes are already in the
      // message and need no "Show images" consent — and before the
      // quote fold, so an inline image inside a quoted chunk is
      // resolved too.
      applyInlineImages(doc, inlineUrls, inlineLoading)

      foldQuotedBlocks(doc)

      // Re-tint inline colours that would vanish into the app-theme
      // canvas (#472) — "use mail theme" mode only; the white-canvas
      // mode already supplies the page senders designed against.
      // Last pass, so folded quotes get the same treatment.
      if (adjustContrast) {
        ensureReadableEmailText(doc.body, {
          ...themeBaseColors(),
          resolveColor: resolveCssColorViaCanvas,
        })
      }

      return { html: doc.body.innerHTML, hadBlocked, urls }
    } catch (e) {
      console.warn('processEmailHtml failed:', e)
      return { html: '', hadBlocked: false, urls: [] }
    }
  }

  /** The sanitised body.  On its own, because it only changes with the
   *  mail, while `processedHtml` runs again for images and themes. */
  const cleanBody = $derived.by(() => {
    if (email?.body_html) return sanitizeMailHtml(email.body_html)
    // Plain text goes the same way as HTML, so its URLs become links
    // that are checked by URLhaus and by the click handler (#165).
    if (email?.body_text) {
      return sanitizeMailHtml(
        `<pre style="white-space: pre-wrap; font-family: inherit; margin: 0;">${escapeHtml(email.body_text)}</pre>`,
      )
    }
    return ''
  })

  const showRemoteImages = $derived(
    showImagesForMessage ||
      ((trustedSender || autoLoadRemoteImages) && !!email && mayLoadUnasked(email)),
  )

  // Recompute whenever the email body, per-message toggle, trust
  // state, background mode, or active theme changes.
  let processedHtml = $derived.by(() => {
    // Referenced so a live theme / light-dark flip re-runs the
    // contrast pass against the new canvas (#472).
    void themeVersion
    return processEmailHtml(
      cleanBody,
      showRemoteImages,
      inlineImageUrls,
      inlineImagesLoading,
      !effectiveWhiteBackground,
    )
  })

  /** What the URLhaus check (#165) says about all links, from `MailBody`. */
  let linkSafetySummary = $state<LinkSafetySummary | null>(null)

  /** A click on an attachment that the text mentions (#93). */
  function openMentionedAttachment(ref: { cid: string; filename: string }) {
    const cid = ref.cid.toLowerCase()
    const filename = ref.filename.toLowerCase()
    const attachments = email?.attachments ?? []
    const att =
      attachments.find((a) => cid && a.content_id?.toLowerCase() === cid) ??
      attachments.find((a) => filename && a.filename.toLowerCase() === filename)
    if (att) void attachmentClicked(att)
    else console.warn('MailView: a mentioned attachment is not in the mail')
  }

  /** Single dispatch point for any user-driven attachment open
   *  request (cid:-anchor clicks, primary chip-button clicks).
   *  Type detection + per-tier behaviour live in
   *  `./attachmentOpen.ts`; this wrapper just resolves the
   *  bytes lazily via `download_email_attachment`.  Default for
   *  non-Office/non-PDF/non-Markdown types is now "Open in
   *  Desktop App" (#162) instead of falling through to
   *  Download — Save-to-disk stays available in the dropdown. */
  async function attachmentClicked(att: EmailAttachment) {
    if (!email || uid == null) return
    const stillOpen = whileOpen()
    actionError = ''
    setBusy(att.part_id, true)
    try {
      // #341 — route through `fetchAttachmentBytes` so encrypted
      // messages pull bytes from the decrypted inner MIME tree
      // rather than the outer envelope's `application/pgp-encrypted`
      // "Version: 1" header part.
      await openAttachment(att, () => fetchAttachmentBytes(att))
    } catch (e) {
      if (stillOpen()) actionError = formatAttachmentFetchError(e, m.mail_view_attachment_open_failed())
    } finally {
      setBusy(att.part_id, false)
    }
  }

  // ---------------------------------------------------------------------
  // Attachments — download to disk or save into a Nextcloud folder.
  // ---------------------------------------------------------------------

  // Per-attachment in-flight flags, keyed by part_id. Lets us show a
  // spinner / disable just the row the user clicked instead of locking
  // the whole list.
  let busyParts = $state<Set<number>>(new Set())
  // Set when the user clicks "Save to Nextcloud" on an attachment —
  // mounts the file picker in folder-pick mode. Once a folder is picked
  // we upload the bytes there.
  let savingAttachment = $state<EmailAttachment | null>(null)

  function setBusy(partId: number, busy: boolean) {
    const next = new Set(busyParts)
    if (busy) next.add(partId)
    else next.delete(partId)
    busyParts = next
  }

  function formatAttSize(bytes: number | null): string {
    if (bytes == null) return ''
    if (bytes < 1024) return `${bytes} B`
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`
    if (bytes < 1024 * 1024 * 1024) return `${(bytes / 1024 / 1024).toFixed(1)} MB`
    return `${(bytes / 1024 / 1024 / 1024).toFixed(2)} GB`
  }

  /** Always returns `null` now — every attachment falls through
   *  to `FileTypeIcon`, which knows how to draw a typed badge
   *  (PDF / DOC / XLS / …) when it recognises the format, and a
   *  plain document silhouette as the universal fallback for
   *  unrecognised content-types and extensionless filenames.
   *  The function is kept as a single seam so future per-type
   *  emoji can be reintroduced without re-threading the chip
   *  render below. */
  function attachmentEmoji(_att: EmailAttachment): string | null {
    return null
  }

  /**
   * Download an attachment to a user-chosen location on disk.
   *
   * One backend call (#477): `save_attachment_as` opens the native
   * "Save As" dialog (prefilled with the attachment filename),
   * fetches the bytes only after the user confirms — a cancel costs
   * no network fetch — and writes them to the chosen path.  The
   * dialog + IO live entirely on the Rust side so no raw filesystem
   * path crosses the IPC boundary.
   *
   * Why not a synthetic `<a download>` like the earliest version?
   * The WebView 2 / WebKit implementations that Tauri sits on top of
   * don't reliably prompt for a save location — the file either
   * lands in the system Downloads folder or the download fails
   * silently. The native dialog is the only consistent way to let
   * the user pick a path.
   */
  async function downloadAttachment(att: EmailAttachment) {
    if (!email) return
    // Use the `uid` prop directly — `email.id` is a composite string
    // like `{account}-{folder}-{uid}` and parseInt'ing it gives NaN,
    // which serializes to null and fails Tauri's u32 validation.
    if (uid == null) return

    // Same encryption gate `fetchAttachmentBytes` applies: on an
    // encrypted message with neither a session passphrase nor a
    // keychain auto-unlock entry in scope, surface the "re-decrypt
    // first" hint instead of a doomed IPC round-trip.
    const encrypted = emailNeedsDecryptedAttachmentFetch(email)
    if (encrypted && !sessionPassphrase && !autoUnlockForAccount) {
      actionError = m.mail_view_attachment_decrypt_required()
      return
    }

    const stillOpen = whileOpen()
    actionError = ''
    setBusy(att.part_id, true)
    try {
      await api.system.saveAttachmentAs({
        accountId: email.account_id,
        folder: email.folder,
        uid,
        partId: att.part_id,
        fileName: att.filename,
        pgpPassphrase: encrypted ? sessionPassphrase : null,
      })
    } catch (e) {
      if (stillOpen()) actionError = formatAttachmentFetchError(e, m.mail_view_attachment_download_failed())
    } finally {
      setBusy(att.part_id, false)
    }
  }

  /**
   * Open the Nextcloud picker in folder-pick mode. The picker calls
   * `onSavePicked` with the chosen folder; we then download the
   * attachment bytes and PUT them into that folder.
   */
  function startSaveToNextcloud(att: EmailAttachment) {
    savingAttachment = att
  }

  /** Pull bytes for the attachment and hand them to the backend's
   *  `print_attachment`, which writes the file to OS temp and
   *  opens it with the user's default app for that file type
   *  (Word for .docx, Edge / Acrobat for .pdf, Photos for images,
   *  Notepad for text, etc.). The user then hits Ctrl/Cmd-P from
   *  inside that app to get the system printer-chooser dialog. */
  async function printAttachment(att: EmailAttachment) {
    if (!email || uid == null) return
    const stillOpen = whileOpen()
    actionError = ''
    setBusy(att.part_id, true)
    try {
      const bytes = await fetchAttachmentBytes(att)
      await api.system.printAttachment({
        fileName: att.filename,
        bytes,
      })
    } catch (e) {
      if (stillOpen()) actionError = formatAttachmentFetchError(e, m.mail_view_attachment_print_failed())
    } finally {
      setBusy(att.part_id, false)
    }
  }

  /** Copy the attachment filename to the clipboard. Useful when the
   *  user wants to paste it into another app (e.g. as a reference
   *  in a Talk message) without saving the file first. */
  async function copyFilename(att: EmailAttachment) {
    try {
      await navigator.clipboard.writeText(att.filename)
    } catch (e) {
      console.warn('clipboard write failed', e)
    }
  }

  // ── Per-attachment action menu (chevron dropdown) ──
  // One menu open at a time, keyed by `part_id`. `null` = closed.
  // Anchor + position are captured at click time so the popup floats
  // next to the row that owns it without needing a portal.
  let openMenuFor = $state<number | null>(null)

  function toggleMenu(att: EmailAttachment) {
    openMenuFor = openMenuFor === att.part_id ? null : att.part_id
  }
  function closeMenu() {
    openMenuFor = null
  }

  /** Click handler that runs an action and closes the menu in one
   *  go. `void`-wraps async handlers so the inline onclick stays
   *  synchronous (Svelte warns otherwise). */
  function runAndClose(fn: () => void | Promise<void>) {
    return () => {
      closeMenu()
      void fn()
    }
  }

  async function onSavePicked(ncId: string, folderPath: string) {
    const att = savingAttachment
    savingAttachment = null
    if (!email || !att) return
    const stillOpen = whileOpen()
    actionError = ''
    setBusy(att.part_id, true)
    try {
      // Use the `uid` prop directly — `email.id` is a composite string
      // like `{account}-{folder}-{uid}` and parseInt'ing it gives NaN,
      // which serializes to null and fails Tauri's u32 validation.
      if (uid == null) return
      const bytes = await fetchAttachmentBytes(att)
      // Join the folder path with the filename, avoiding double slashes
      // when folderPath is just '/'.
      const base = folderPath.endsWith('/') ? folderPath : `${folderPath}/`
      const target = `${base}${att.filename}`
      await api.nextcloud.uploadToNextcloud({
        ncId,
        path: target,
        data: bytes,
        contentType: att.content_type || null,
      })
    } catch (e) {
      if (stillOpen()) actionError = formatAttachmentFetchError(e, m.mail_view_attachment_nextcloud_failed())
    } finally {
      setBusy(att.part_id, false)
    }
  }

  // ---------------------------------------------------------------------
  // Archive / Delete / Move-to-folder — top-bar actions that remove the
  // current message from the visible folder.  All three are optimistic
  // (#174): notify the parent to auto-advance immediately, then run
  // the IMAP command in the background.  IMAP errors land in the same
  // `error` banner the load path uses, and the backend's tombstone /
  // un-tombstone lifecycle restores the row in the list on failure.
  // ---------------------------------------------------------------------
  // Move-to-folder picker (#89).  The picker itself is a separate
  // modal component — `MoveFolderPicker` — that fetches folders and
  // renders them with the same icon/order conventions as the
  // sidebar.  We just hold a flag for "is the picker mounted" and
  // an `onpicked` handler that fires the move.
  let moveMenuOpen = $state(false)

  // Optimistic-action helper (#174).  Notify the parent FIRST so
  // the auto-advance + MailList tombstone-driven row removal both
  // run before the IMAP roundtrip.  If the IMAP call fails the
  // backend's `clear_message_pending` un-tombstones the cache row
  // so the list pull restores it; we surface the error message
  // here so the user knows the action didn't actually take.
  async function moveToFolder(destFolder: string) {
    if (!email || uid == null) return
    if (destFolder === email.folder) return // move-to-self is a noop
    const removed = { accountId: email.account_id, folder: email.folder, uid }
    onmessageremoved?.(removed)
    try {
      await api.mail.moveMessage({
        ...removed,
        destFolder,
      })
    } catch (e) {
      actionError = m.mail_view_remove_failed({ error: formatError(e) || m.mail_view_move_failed() })
    }
  }

  async function archiveMessage() {
    if (!email || uid == null) return
    const removed = { accountId: email.account_id, folder: email.folder, uid }
    // Whole-thread archive (#289 follow-up): when the parent's
    // selection-aware derivation has handed us a member-UID list,
    // the open message is the head of a multi-member thread and a
    // single archive click should sweep every member.  We fire
    // `onmessageremoved` for each UID FIRST (so MailList's
    // bound-envelope splice and the auto-advance logic both run
    // against the still-populated list), then dispatch the batched
    // backend call.  Falls back to the single-UID path otherwise
    // — no need to invoke the batch IPC for a single message.
    const members =
      threadMemberUids && threadMemberUids.length > 1
        ? threadMemberUids
        : null
    if (members) {
      for (const u of members) onmessageremoved?.({ ...removed, uid: u })
      try {
        await api.mail.archiveMessages({
          accountId: removed.accountId,
          folder: removed.folder,
          uids: members,
        })
      } catch (e) {
        actionError = m.mail_view_remove_failed({ error: formatError(e) || m.mail_view_archive_failed() })
      }
      return
    }
    onmessageremoved?.(removed)
    try {
      await api.mail.archiveMessage(removed)
    } catch (e) {
      actionError = m.mail_view_remove_failed({ error: formatError(e) || m.mail_view_archive_failed() })
    }
  }

  async function deleteMessage() {
    if (!email || uid == null) return
    // No confirm dialog yet — matches the "click = commit" shape of
    // the rest of the toolbar. A Trash-folder intermediate (and
    // undo) can come later; for now Delete is outright expunge.
    if (archived && !confirm(m.archives_delete({ count: 1 }))) return
    const removed = { accountId: email.account_id, folder: email.folder, uid }
    onmessageremoved?.(removed)
    try {
      await api.mail.deleteMessage(removed)
    } catch (e) {
      actionError = m.mail_view_remove_failed({ error: formatError(e) || m.mail_delete_failed() })
    }
  }
</script>

<main class="flex-1 flex flex-col overflow-hidden">
  {#if actionError}
    <div
      class="flex items-start gap-3 px-6 py-2 border-b border-error-500/40 bg-error-500/10 text-sm text-error-700 dark:text-error-300"
      role="alert"
    >
      <span class="flex-1 min-w-0 wrap-break-word">{actionError}</span>
      <button
        type="button"
        class="shrink-0"
        onclick={() => (actionError = '')}
        title={m.mail_view_error_dismiss()}
        aria-label={m.mail_view_error_dismiss()}
      ><Icon name="close" size={16} /></button>
    </div>
  {/if}
  {#if uid == null}
    <div class="flex-1 flex items-center justify-center text-surface-500">
      {m.mail_view_empty()}
    </div>
  {:else if loading}
    <div class="flex-1 flex items-center justify-center text-surface-500">{m.mail_view_loading()}</div>
  {:else if error}
    <div class="p-6 text-sm text-error-500">{error}</div>
  {:else if email}
    <!-- Email header -->
    <div class="p-6 border-b border-surface-200 dark:border-surface-700">
      <!-- `flex-wrap` (#454): on a narrow pane the badge/date cluster
           drops below the subject instead of clipping past the
           pane's right edge (the cluster is shrink-0 by design so
           the date never squashes). -->
      <div class="flex flex-wrap items-start justify-between mb-2 gap-x-4 gap-y-1">
        <!-- #644: the encryption / signature chips sit right after the
             subject, so a message's trust state reads together with
             what it is about.  Siblings of the <h2>, not inside it, so
             screen readers don't announce them as part of the subject.
             `flex-wrap` drops them under a long subject. -->
        <div class="flex flex-wrap items-center gap-x-3 gap-y-1 min-w-0">
          <h2 class="text-xl font-semibold flex items-center gap-2 min-w-0">
            {#if shownPinned}
              <span
                class="shrink-0 inline-flex items-center text-primary-500"
                title={m.mail_pinned_title()}
                aria-label={m.mail_pinned_title()}
              ><Icon name="pin" size={18} /></span>
            {/if}
            <span class="min-w-0">{email.subject || m.mail_no_subject()}</span>
          </h2>
          <CryptoChips
            part="chips"
            protection={email.protection}
            signatureStatus={email.signature_status}
            signerFingerprint={email.signer_fingerprint}
            decrypted={!!(email.body_text || email.body_html)}
          />
        </div>
        <div class="flex items-center gap-3 shrink-0">
          <!-- Priority badge (#414): the user's override wins over
               the sender-declared header value; normal shows
               nothing. -->
          {#if effectivePriority() === 'high'}
            <span
              class="inline-flex items-center gap-1 text-xs leading-none px-2 py-1 rounded-full bg-error-500/15 text-error-600 dark:text-error-400"
              title={m.mail_priority_high_badge()}
            >
              <Icon name="important" size={12} />
              <span class="font-medium">{m.mail_priority_high()}</span>
            </span>
          {:else if effectivePriority() === 'low'}
            <span
              class="inline-flex items-center gap-1 text-xs leading-none px-2 py-1 rounded-full bg-surface-200 text-surface-600 dark:bg-surface-700 dark:text-surface-300"
              title={m.mail_priority_low_badge()}
            >
              <span class="font-medium">{m.mail_priority_low()}</span>
            </span>
          {/if}
          <!-- #416 — sent-mail receipt status.  Only ever present for
               mail this client sent with "request read receipt" on
               (the status lookup is keyed on tracked Message-IDs).
               Green once a "displayed" report came back; neutral
               while pending — and the pending tooltip manages
               expectations, since recipients can decline and the
               receipt may simply never arrive. -->
          {#if receiptStatus}
            {#if receiptStatus.disposition === 'displayed'}
              <span
                class="inline-flex items-center gap-1 text-xs leading-none px-2 py-1 rounded-full bg-success-500/15 text-success-600 dark:text-success-400"
                title={receiptStatus.reporter ?? ''}
              >
                <Icon name="read" size={12} />
                <span class="font-medium">
                  {m.mail_view_receipt_read({
                    date: formatFullDate(
                      new Date(
                        (receiptStatus.disposition_at ?? receiptStatus.requested_at) * 1000,
                      ).toISOString(),
                    ),
                  })}
                </span>
              </span>
            {:else if receiptStatus.disposition == null}
              <span
                class="inline-flex items-center gap-1 text-xs leading-none px-2 py-1 rounded-full bg-surface-200 text-surface-600 dark:bg-surface-700 dark:text-surface-300"
                title={m.mail_view_receipt_requested_title()}
              >
                <Icon name="read" size={12} />
                <span class="font-medium">{m.mail_view_receipt_requested()}</span>
              </span>
            {:else}
              <!-- Any non-"displayed" disposition (deleted, processed,
                   …) — report receipt without claiming it was read. -->
              <span
                class="inline-flex items-center gap-1 text-xs leading-none px-2 py-1 rounded-full bg-surface-200 text-surface-600 dark:bg-surface-700 dark:text-surface-300"
                title={receiptStatus.disposition}
              >
                <Icon name="read" size={12} />
                <span class="font-medium">{m.mail_view_receipt_received()}</span>
              </span>
            {/if}
          {/if}
          <span class="text-sm text-surface-500">{formatFullDate(email.date)}</span>
        </div>
      </div>
      <div class="flex items-center gap-2 text-sm text-surface-600 dark:text-surface-400">
        <span class="font-medium">{email.from || m.mail_unknown_sender()}</span>
      </div>
      <!-- #57 — the "can't decrypt here" banner.  The status chips
           render next to the subject above (#644).  Renders nothing
           for plaintext mail. -->
      <CryptoChips part="banner" protection={email.protection} />
      {#if (email.protection === 'encrypted' || email.protection === 'signed-and-encrypted')
        && !email.body_text && !email.body_html}
        <!-- #57 — Decrypt prompt.  Appears when the receive path
             marked the message encrypted but body is empty (no
             bridge was supplied on first fetch, by design — we
             re-prompt for the passphrase on every decrypt).  Two-
             row layout: explanation line at the top, then the
             input + button on a second row so the user reads the
             "what's going on" copy before reaching for the field. -->
        <div
          class="mt-2 rounded-lg border border-primary-300 bg-primary-50 dark:border-primary-700 dark:bg-primary-900/30 p-3 flex flex-col gap-2"
        >
          <!-- Explanation copy uses the same muted surface tone as
               the From-line in the header so the badge reads as
               *secondary information* rather than competing with
               the subject for attention. -->
          <p class="text-sm text-surface-600 dark:text-surface-400">
            {archived ? m.mail_view_decrypt_hint_archive() : m.mail_view_decrypt_hint()}
          </p>
          <div class="flex items-center gap-2">
            <PasswordInput
              class="flex-1"
              inputClass="text-sm px-2 py-1.5 rounded-lg"
              placeholder={m.mail_view_decrypt_passphrase()}
              bind:value={decryptPassphrase}
              disabled={decrypting}
              onkeydown={(e) => {
                if (e.key === 'Enter' && decryptPassphrase) {
                  void runDecrypt()
                }
              }}
            />
            <!-- Hover keeps the resting outlined-surface look and
                 just brightens the border to the same lightest-
                 surface tone the input field uses when focused —
                 no fill, no text tint.  Any hue we tried (primary
                 or success) competed with the surrounding badge;
                 a neutral border bump signals "interactive" without
                 introducing a colour. -->
            <button
              type="button"
              class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center gap-1.5 hover:border-surface-50 shrink-0"
              disabled={decrypting || !decryptPassphrase}
              onclick={() => void runDecrypt()}
              title={m.mail_view_decrypt_tooltip()}
            >
              {decrypting ? m.mail_view_decrypting() : m.mail_view_decrypt()}
            </button>
          </div>
        </div>
        {#if decryptError}
          <div class="mt-1 text-xs text-error-500" data-test="decrypt-error">
            {decryptError}
          </div>
        {/if}
      {/if}
      {#if email.to.length > 0}
        <div class="text-xs text-surface-500 mt-1">
          {m.mail_header_to()}: {email.to.join(', ')}
        </div>
      {/if}
      {#if email.cc.length > 0}
        <div class="text-xs text-surface-500">
          {m.mail_header_cc()}: {email.cc.join(', ')}
        </div>
      {/if}
    </div>

    <!-- Action bar. The Drafts folder shows an "Edit" action instead
         of the reply/forward/mark-read cluster — a draft is the user's
         own unfinished work, so re-opening it in Compose is the only
         gesture that makes sense. -->
    <!-- `flex-wrap` (#454): the reading pane absorbs all the shrink
         when the window narrows (the sidebar + list columns are
         fixed-width), and the app shell clips overflow — without
         wrapping, the right-side buttons (move / archive / delete)
         silently vanish with no way to scroll them back. Wrapping
         keeps every action visible on a second row instead. -->
    <div class="flex flex-wrap items-center gap-2 px-6 py-2 border-b glass-panel text-sm">
      <!-- Toolbar action buttons (#179): icon-only with hover
           tooltips.  Labels live in `title` + `aria-label` so the
           strip stays compact and the visual rhythm is uniform.
           Edit-draft keeps its label because it's the *only*
           affordance in the Drafts variant — losing the word
           there would leave the toolbar with a single mystery
           pencil. -->
      {#if isDraftsFolder && !archived}
        <button
          class="btn btn-sm preset-filled-primary-500 inline-flex items-center gap-1.5"
          onclick={() => email && uid != null && oneditdraft?.({ ...email, uid, remote_images_shown: showRemoteImages })}
          title={m.mail_view_edit_draft_title()}
        ><Icon name="compose" size={16} /> {m.mail_view_edit_draft()}</button>
      {:else}
        <button
          class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center hover:bg-primary-500/15 hover:text-primary-500 hover:border-primary-500/40"
          onclick={() => email && uid != null && onreply?.({ ...email, uid, remote_images_shown: showRemoteImages })}
          title={m.mail_view_reply()}
          aria-label={m.mail_view_reply()}
        ><Icon name="reply" size={16} /></button>
        <button
          class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center hover:bg-primary-500/15 hover:text-primary-500 hover:border-primary-500/40"
          onclick={() => email && uid != null && onreplyall?.({ ...email, uid, remote_images_shown: showRemoteImages })}
          title={m.mail_view_reply_all()}
          aria-label={m.mail_view_reply_all()}
        ><Icon name="reply-all" size={16} /></button>
        <button
          class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center hover:bg-primary-500/15 hover:text-primary-500 hover:border-primary-500/40"
          onclick={() => email && uid != null && onforward?.({ ...email, uid, remote_images_shown: showRemoteImages })}
          title={m.mail_view_forward()}
          aria-label={m.mail_view_forward()}
        ><Icon name="forward" size={16} /></button>
        {#if onrespondwithmeeting}
          <button
            class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center hover:bg-primary-500/15 hover:text-primary-500 hover:border-primary-500/40"
            onclick={() => email && uid != null && onrespondwithmeeting?.({ ...email, uid, remote_images_shown: showRemoteImages })}
            title={m.mail_view_meeting_title()}
            aria-label={m.mail_view_meeting()}
          ><Icon name="respond-with-meeting" size={16} /></button>
        {/if}
        {#if onsavenote}
          <button
            class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center hover:bg-primary-500/15 hover:text-primary-500 hover:border-primary-500/40"
            onclick={() => email && onsavenote?.(email)}
            title={m.mail_view_note_title()}
            aria-label={m.mail_view_note()}
          ><Icon name="notes" size={16} /></button>
        {/if}
        {#if oncreatetask}
          <button
            class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center hover:bg-primary-500/15 hover:text-primary-500 hover:border-primary-500/40"
            onclick={() => email && uid != null && oncreatetask?.({ ...email, uid })}
            title={m.mail_view_task_title()}
            aria-label={m.mail_view_task()}
          ><Icon name="tasks" size={16} /></button>
        {/if}
        <button
          class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center hover:bg-primary-500/15 hover:text-primary-500 hover:border-primary-500/40"
          onclick={toggleRead}
          title={email.is_read ? m.mail_view_mark_unread_title() : m.mail_view_mark_read_title()}
          aria-label={email.is_read ? m.maillist_action_mark_unread() : m.maillist_action_mark_read()}
        ><Icon name={email.is_read ? 'unread' : 'read'} size={16} /></button>
        <!-- Flag / pin / priority (#414).  Flag + pin keep their
             icon lit while active so the toolbar doubles as the
             state indicator; priority opens a three-option
             popover anchored to the button. -->
        <button
          class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center hover:bg-amber-500/15 hover:text-amber-500 hover:border-amber-500/40 {shownFlagged ? 'text-amber-500 border-amber-500/40' : ''}"
          onclick={toggleFlagged}
          title={shownFlagged ? m.mail_action_unflag() : m.mail_action_flag()}
          aria-label={shownFlagged ? m.mail_action_unflag() : m.mail_action_flag()}
        ><Icon name="flag" size={16} /></button>
        <button
          class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center hover:bg-primary-500/15 hover:text-primary-500 hover:border-primary-500/40 {shownPinned ? 'text-primary-500 border-primary-500/40' : ''}"
          onclick={togglePinned}
          title={shownPinned ? m.mail_action_unpin() : m.mail_action_pin()}
          aria-label={shownPinned ? m.mail_action_unpin() : m.mail_action_pin()}
        ><Icon name="pin" size={16} /></button>
        <div class="relative">
          <button
            class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center hover:bg-primary-500/15 hover:text-primary-500 hover:border-primary-500/40 {effectivePriority() === 'high' ? 'text-error-500 border-error-500/40' : ''}"
            onclick={() => (priorityMenuOpen = !priorityMenuOpen)}
            title={m.mail_priority_label()}
            aria-label={m.mail_priority_label()}
          ><Icon name="important" size={16} /></button>
          {#if priorityMenuOpen}
            <!-- Stop mousedown from reaching the document-level
                 dismiss listener so the option handlers get to
                 run before the menu unmounts. -->
            <div
              class="absolute right-0 top-full mt-1 z-50 min-w-32 py-1 rounded-xl glass-float text-sm"
              role="menu"
              tabindex="-1"
              onmousedown={(e) => e.stopPropagation()}
            >
              {#each [
                { value: 'high' as const, label: m.mail_priority_high() },
                { value: 'normal' as const, label: m.mail_priority_normal() },
                { value: 'low' as const, label: m.mail_priority_low() },
              ] as opt (opt.value)}
                {@const active = (effectivePriority() ?? 'normal') === opt.value}
                <button
                  type="button"
                  class="flex w-full items-center gap-2 text-left px-3 py-1.5 hover:bg-surface-200 dark:hover:bg-surface-800 {active ? 'text-primary-500 font-medium' : ''}"
                  onclick={() => void setPriority(opt.value)}
                >
                  {#if active}<Icon name="success" size={14} />{:else}<span class="w-3.5"></span>{/if}
                  <span>{opt.label}</span>
                </button>
              {/each}
            </div>
          {/if}
        </div>
      {/if}
      <div class="flex-1"></div>
      {#if !inStandaloneWindow && email && uid != null}
        <!-- Pop the open mail into its own focused window (#104).
             Hidden when we're already *in* the standalone window —
             a click there would just spawn another identical
             window, which is never what you want. -->
        <button
          class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center hover:bg-primary-500/15 hover:text-primary-500 hover:border-primary-500/40"
          onclick={() => email && uid != null && openMailInStandaloneWindow(email.account_id, email.folder, uid)}
          title={m.mail_view_window_title()}
          aria-label={m.mail_view_window()}
        ><Icon name="full-screen" size={16} /></button>
      {/if}
      {#if email.body_html}
        <!-- Per-message background toggle — flips the white-canvas
             default just for the open mail.  Icon-only: `sun` for
             "switch to white" (bright canvas), `design-palette` for
             "switch to the app's theme" (whatever palette the user
             picked).  Title carries the action so hover tooltips
             still spell it out. -->
        <button
          class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center hover:bg-primary-500/15 hover:text-primary-500 hover:border-primary-500/40"
          onclick={() => (whiteBackgroundOverride = !effectiveWhiteBackground)}
          title={effectiveWhiteBackground
            ? m.mail_view_background_theme_title()
            : m.mail_view_background_white_title()}
          aria-label={effectiveWhiteBackground ? m.mail_view_background_theme() : m.mail_view_background_white()}
        ><Icon name={effectiveWhiteBackground ? 'design-palette' : 'sun'} size={16} /></button>
      {/if}
      <!-- Move to folder (#89) — single button that opens the
           `MoveFolderPicker` modal.  Picker presents folders with
           the same icons + ordering the sidebar uses, plus an
           inline filter for accounts with lots of folders. -->
      <button
        class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center hover:bg-primary-500/15 hover:text-primary-500 hover:border-primary-500/40"
        onclick={() => (moveMenuOpen = true)}
        title={m.mail_view_move_title()}
        aria-label={m.mail_view_move()}
      ><Icon name="move-to-folder" size={16} /></button>
      {#if !archived}
      <button
        class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center hover:bg-primary-500/15 hover:text-primary-500 hover:border-primary-500/40"
        onclick={archiveMessage}
        title={m.mail_view_archive_title()}
        aria-label={m.mail_view_archive()}
      ><Icon name="archive" size={16} /></button>
      {/if}
      <button
        class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center hover:bg-error-500/15 hover:text-error-500 hover:border-error-500/40"
        onclick={deleteMessage}
        title={archived
          ? m.archives_delete_tooltip()
          : m.mail_view_delete_title()}
        aria-label={m.maillist_action_delete()}
      ><Icon name="trash" size={16} /></button>
    </div>

    <LinkSafetyBox summary={linkSafetySummary} />

    <!-- Calendar invite (#58 / iMIP).  Mounted above the
         attachment list so the user reaches for Accept / Decline
         before scanning the rest of the message body. -->
    {#if invite && !isSentFolder}
      <div class="px-6 pt-3">
        <CalendarInviteCard
          invite={invite}
          onresponded={() => {
            // The replied invite stays visible (the response chip
            // tells the user what they sent) — no re-fetch needed
            // since the RSVP doesn't change the inbound mail.
          }}
        />
      </div>
    {/if}

    <!-- Attachments — only renders when the message actually has any. -->
    {#if email.attachments.length > 0}
      <div class="px-6 py-3 border-b border-surface-200 dark:border-surface-700">
        <div class="text-xs font-semibold text-surface-500 mb-2">
          {m.mail_attachment_count({ count: email.attachments.length })}
        </div>
        <ul class="flex flex-wrap gap-2">
          {#each email.attachments as att (att.part_id)}
            {@const busy = busyParts.has(att.part_id)}
            {@const isOffice = isOfficeAttachment(att)}
            {@const isPdf = isPdfAttachment(att)}
            {@const isMarkdown = isMarkdownAttachment(att)}
            {@const menuOpen = openMenuFor === att.part_id}
            {@const emoji = attachmentEmoji(att)}
            <li class="relative flex items-center gap-2 pl-3 pr-1 py-1.5 rounded-lg bg-surface-100 dark:bg-surface-800 text-sm">
              {#if emoji}
                <span class="text-base">{emoji}</span>
              {:else}
                <!-- Bytes are lazy-fetched only when the chip
                     mounts and only for sub-threshold sizes —
                     a 100 MiB MOV shouldn't trigger an IPC just
                     to render a 36×36 cell.  Images cap at 4 MiB
                     (typical phone photo); videos cap at 16 MiB
                     (most short clips that actually fit on a
                     mail server). -->
                {@const isVid = (att.content_type || '').startsWith('video/')}
                {@const sizeCap = isVid ? 16 * 1024 * 1024 : 4 * 1024 * 1024}
                {@const tooLarge = att.size != null && att.size > sizeCap}
                <AttachmentThumb
                  contentType={att.content_type}
                  filename={att.filename}
                  cacheKey={`${email!.account_id}::${email!.folder}::${uid}::${att.part_id}`}
                  persistTo={{
                    accountId: email!.account_id,
                    folder: email!.folder,
                    uid: uid!,
                    partId: att.part_id,
                  }}
                  bytesProvider={tooLarge
                    ? undefined
                    : () => fetchAttachmentBytes(att)}
                  class="w-9 h-9"
                />
              {/if}
              <span class="font-medium truncate max-w-60" title={att.filename}>{att.filename}</span>
              {#if att.size != null}
                <span class="text-xs text-surface-500">{formatAttSize(att.size)}</span>
              {/if}

              <!-- Primary action — picks the most natural open
                   verb for the attachment type. Same as a click on
                   the chip itself; the dropdown to the right
                   exposes everything else (Print, Download, Save
                   to NC, Copy filename). The standard
                   "click = open, ▾ = more" pattern.
                   #162: types we don't have a webview viewer for
                   default to "Open" (open-in-desktop-app), not
                   Download — Save-to-disk stays available below. -->
              {#if isOffice}
                <button
                  class="btn btn-sm preset-filled-primary-500 text-xs"
                  disabled={busy}
                  onclick={() => attachmentClicked(att)}
                  title={m.attachment_open_office_title()}
                >
                  {#if busy}
                    …
                  {:else}
                    <Icon name="open-in-browser" size={12} class="inline-block align-text-bottom mr-1" />{m.attachment_open_office()}
                  {/if}
                </button>
              {:else if isPdf}
                <button
                  class="btn btn-sm preset-filled-primary-500 text-xs"
                  disabled={busy}
                  onclick={() => attachmentClicked(att)}
                  title={m.attachment_open_pdf_title()}
                >
                  {#if busy}
                    …
                  {:else}
                    <Icon name="open-in-browser" size={12} class="inline-block align-text-bottom mr-1" />{m.attachment_open_pdf()}
                  {/if}
                </button>
              {:else if isMarkdown}
                <button
                  class="btn btn-sm preset-filled-primary-500 text-xs"
                  disabled={busy}
                  onclick={() => attachmentClicked(att)}
                  title={m.attachment_open_markdown_title()}
                >
                  {#if busy}
                    …
                  {:else}
                    <Icon name="open-in-browser" size={12} class="inline-block align-text-bottom mr-1" />{m.attachment_open_markdown()}
                  {/if}
                </button>
              {:else}
                <button
                  class="btn btn-sm preset-filled-primary-500 text-xs inline-flex items-center gap-1.5"
                  disabled={busy}
                  onclick={() => attachmentClicked(att)}
                  title={m.attachment_open_title()}
                >
                  {#if busy}
                    …
                  {:else}
                    <Icon name="open-on-desktop" size={12} /> {m.attachment_open()}
                  {/if}
                </button>
              {/if}

              <!-- Chevron toggle. Sits flush against the primary
                   button so they read as one pill with a split
                   click target. -->
              <button
                class="btn btn-sm preset-outlined-surface-500 text-xs px-2 inline-flex items-center"
                disabled={busy}
                aria-haspopup="menu"
                aria-expanded={menuOpen}
                aria-label={m.attachment_more_label()}
                onclick={() => toggleMenu(att)}
                title={m.attachment_more()}
              ><Icon name="more" size={14} /></button>

              {#if menuOpen}
                <!-- Click-outside catcher. Sits behind the menu so
                     anywhere outside dismisses, but the menu itself
                     (z-50) stays above and receives clicks. -->
                <button
                  type="button"
                  class="fixed inset-0 z-40 cursor-default"
                  aria-label={m.menu_close()}
                  onclick={closeMenu}
                ></button>
                <div
                  role="menu"
                  class="absolute right-0 top-full mt-1 z-50 min-w-52 rounded-xl glass-float py-1 text-sm"
                >
                  {#if isOffice}
                    <button
                      role="menuitem"
                      class="w-full text-left px-3 py-1.5 hover:bg-surface-200 dark:hover:bg-surface-800 inline-flex items-center gap-1.5"
                      onclick={runAndClose(() => attachmentClicked(att))}
                    ><Icon name="open-in-browser" size={14} /> {m.attachment_open_office()}</button>
                  {:else if isPdf}
                    <button
                      role="menuitem"
                      class="w-full text-left px-3 py-1.5 hover:bg-surface-200 dark:hover:bg-surface-800 inline-flex items-center gap-2"
                      onclick={runAndClose(() => attachmentClicked(att))}
                    ><Icon name="open-in-browser" size={14} /> {m.attachment_open_pdf()}</button>
                  {:else if isMarkdown}
                    <button
                      role="menuitem"
                      class="w-full text-left px-3 py-1.5 hover:bg-surface-200 dark:hover:bg-surface-800 inline-flex items-center gap-2"
                      onclick={runAndClose(() => attachmentClicked(att))}
                    ><Icon name="open-in-browser" size={14} /> {m.attachment_open_markdown()}</button>
                  {/if}
                  <button
                    role="menuitem"
                    class="w-full text-left px-3 py-1.5 hover:bg-surface-200 dark:hover:bg-surface-800 inline-flex items-center gap-2"
                    onclick={runAndClose(() => printAttachment(att))}
                    title={m.attachment_open_desktop_title()}
                  ><Icon name="open-on-desktop" size={14} /> {m.attachment_open_desktop()}</button>
                  <button
                    role="menuitem"
                    class="w-full text-left px-3 py-1.5 hover:bg-surface-200 dark:hover:bg-surface-800 inline-flex items-center gap-2"
                    onclick={runAndClose(() => downloadAttachment(att))}
                  ><Icon name="download" size={14} /> {m.attachment_save_disk()}</button>
                  <button
                    role="menuitem"
                    class="w-full text-left px-3 py-1.5 hover:bg-surface-200 dark:hover:bg-surface-800 inline-flex items-center gap-2"
                    onclick={runAndClose(() => startSaveToNextcloud(att))}
                  ><Icon name="cloud" size={14} /> {m.attachment_save_nextcloud()}</button>
                  <div class="my-1 border-t border-surface-200 dark:border-surface-700"></div>
                  <button
                    role="menuitem"
                    class="w-full text-left px-3 py-1.5 hover:bg-surface-200 dark:hover:bg-surface-800 inline-flex items-center gap-2"
                    onclick={runAndClose(() => copyFilename(att))}
                  ><Icon name="share-links" size={14} /> {m.attachment_copy_name()}</button>
                </div>
              {/if}
            </li>
          {/each}
        </ul>
      </div>
    {/if}

    <!-- #416 — read-receipt request banner (Ask mode).  Same amber
         advisory shape as the remote-images banner, but rendered
         outside the HTML-only branch because the request rides on
         plain-text mail just as often.  Disappears the moment the
         user picks either side (the response stamps `mdn_handled`),
         and never renders under the Never / Always policies. -->
    {#if email.mdn_requested_to && !email.mdn_handled && mdnMode === 'ask'}
      <div
        class="flex flex-wrap items-center gap-3 px-6 py-2 bg-amber-50 dark:bg-amber-900/20 border-b border-amber-200 dark:border-amber-700 text-sm text-amber-800 dark:text-amber-300"
      >
        <span class="shrink-0 inline-flex items-center gap-2">
          <Icon name="read" size={18} />
          {m.mail_view_mdn_banner({ sender: getSenderAddress(email.from) })}
        </span>
        <button
          class="btn btn-sm preset-outlined-surface-500"
          disabled={mdnBusy}
          onclick={() => void respondMdn(false)}
        >{mdnBusy ? m.mail_view_mdn_sending() : m.mail_view_mdn_send()}</button>
        <button
          class="btn btn-sm preset-outlined-surface-500"
          disabled={mdnBusy}
          onclick={() => void respondMdn(true)}
        >{m.mail_view_mdn_decline()}</button>
        {#if mdnError}
          <span class="text-xs text-error-500">{mdnError}</span>
        {/if}
      </div>
    {/if}

    <!-- Email body. Prefer HTML when present — multipart/alternative
         senders (GitHub, newsletters, almost everything modern) include
         a plain-text fallback for clients that can't render HTML, but
         the HTML is what carries the real formatting (layout, links,
         brand styles). DOMPurify + remote-image blocking make this
         safe; we fall back to plain text only when no HTML part exists. -->
    <div class="flex-1 overflow-y-auto">
      {#if processedHtml.html}
        {#if processedHtml.hadBlocked}
          <RemoteImagesBanner from={email.from} onshow={() => (showImagesForMessage = true)} />
        {/if}
        <MailBody
          html={processedHtml.html}
          urls={processedHtml.urls}
          checkLinks={linkCheckEnabled}
          bind:summary={linkSafetySummary}
          class="email-html-body text-sm leading-relaxed overflow-x-auto {effectiveWhiteBackground
            ? 'email-html-body--white'
            : 'email-html-body--native p-6'}"
          onattachment={openMentionedAttachment}
          ondeletemail={() => void deleteMessage()}
        />
      {:else if email.body_text}
        <!-- This branch is now reachable only when the
             plain-text body fed through processEmailHtml above
             produced an empty result for some reason (e.g.
             DOMPurify nuked a particularly weird wrapper).
             Falls back to the raw text so the message still
             reads — at the cost of skipping the URLhaus check
             for that specific malformed case. -->
        <pre class="whitespace-pre-wrap font-sans text-sm p-6">{email.body_text}</pre>
      {:else}
        <p class="text-sm text-surface-500 p-6">{m.mail_no_visible_body()}</p>
      {/if}
    </div>
  {/if}

  {#if savingAttachment}
    <!--
      The picker takes the usual onpicked/onclose pair, but we don't use
      onpicked here — the picker is opened in folder-pick mode (via
      onpickfolder), which short-circuits the per-file selection flow
      entirely. The empty onpicked is just to satisfy the prop.
    -->
    <NextcloudFilePicker
      onpicked={() => {}}
      onpickfolder={onSavePicked}
      onclose={() => (savingAttachment = null)}
    />
  {/if}

  {#if moveMenuOpen && email}
    <MoveFolderPicker
      accountId={email.account_id}
      currentFolder={email.folder}
      onpicked={(name) => void moveToFolder(name)}
      onclose={() => (moveMenuOpen = false)}
    />
  {/if}
</main>
