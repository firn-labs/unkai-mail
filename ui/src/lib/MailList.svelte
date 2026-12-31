<script lang="ts">
  /**
   * MailList — the middle panel listing message envelopes for a folder.
   *
   * On mount (and whenever the account/folder changes) it calls the
   * `fetch_envelopes` Tauri command, which opens an IMAP connection,
   * selects the folder, and fetches the newest N envelopes.
   *
   * Envelopes are lightweight — just sender, subject, date, flags —
   * which is why they're fast enough to list. Clicking a row fires
   * `onselect(uid)` so the parent can swap MailView to that message.
   */

  import { untrack } from 'svelte'
  import * as api from './api'
  import { anchorRect, cursorAnchor, keepOnScreen } from './coords'
  import { formatError } from './errors'
  import { groupByFolder, isSameMessage, messageKey, refOf, type MessageRef } from './messageRef'
  import { mergeEnvelopes, reconcileEnvelopes } from './envelopeMerge'
  import { fetchNextOlderRows, type OlderCursor } from './olderPages'
  import { openMailInStandaloneWindow } from './standaloneMailWindow'
  import Avatar from './Avatar.svelte'
  import type { FolderRole } from './folderRole'
  import { contactsStore, contactPhotoSrc } from './contactsStore.svelte'
  import { parseFromHeader, senderLabel } from './fromHeader'
  import { dayHeading, rowTime } from './mailGroups'
  import DatePicker from './DatePicker.svelte'
  import ReminderField from './ReminderField.svelte'
  import { REMINDER_TIMES } from './dateSuggestions'
  import { formatReminderTime, reminderMoment, reminderState, setReminders } from './mailReminders'
  import SelectionBar from './SelectionBar.svelte'
  import { removals } from './undo.svelte'
  import MoveFolderPicker from './MoveFolderPicker.svelte'
  import Icon, { type IconName } from './Icon.svelte'
  import { folderRolesStore } from './folderRolesStore.svelte'
  import { unifiedSpecialKind } from './unifiedFolders'
  import { isArchive } from './archives'
  import { m } from '../paraglide/messages'

  // ── Props ───────────────────────────────────────────────────
  interface EmailEnvelope {
    uid: number
    folder: string
    from: string
    /** `To:` recipients as `"Name <addr>"` display strings (#417) —
     *  same shape as `from`.  Feeds the participant-overlap check
     *  that gates the subject-based thread merges below.  Absent
     *  for cached rows that pre-date the v44 migration; those rows
     *  simply never merge via the subject fallback until a re-sync
     *  heals them (reference-based threading is unaffected). */
    to_addrs?: string[]
    subject: string
    date: string      // RFC 3339 string (serde serialises DateTime<Utc> this way)
    is_read: boolean
    is_starred: boolean
    /** IMAP `\Answered` flag (#255).  Drives the generic-reply
     *  fallback icon — true when *anyone* (Unkai, another
     *  client, the user's phone) has answered the message. */
    is_answered?: boolean
    /** Unkai-only reply kind (#255): `'reply'`, `'reply-all'`,
     *  `'meeting'`.  Stamped by the send path; takes precedence
     *  over `is_answered` for the icon decision. */
    replied_kind?: string | null
    /** Owning account id. Always populated for envelopes read out of
        the cache; left empty for envelopes coming straight from the
        IMAP/JMAP clients (those paths don't surface to the UI). */
    account_id: string
    /** RFC 5322 threading anchors (#277).  Optional — older
     *  cached envelopes predate the parser. */
    message_id?: string | null
    in_reply_to?: string | null
    references_ids?: string[]
    /** Local cache thread identity (#334).  Stable per
     *  conversation, computed by the cache on upsert from
     *  `references_ids[0]` / `message_id` / a `solo:` fallback.
     *  `null` for envelopes that haven't been warmed up yet
     *  (e.g. just-arrived rows on a JMAP path that doesn't fill
     *  threading headers) — the UI hides the conversation badge
     *  in that transient state. */
    thread_id?: string | null
    /** Number of cached members of this thread in
     *  `(account_id, folder)` (#334).  Read off a per-row SQL
     *  subquery so it stays correct even when the visible window
     *  doesn't contain every member.  Combined with the
     *  `references_ids.length` lower bound at render time so a
     *  thread whose root is in cache but whose newer replies
     *  aren't doesn't under-report. */
    thread_total_count?: number | null
    /** Kebab-case `unkai_crypto::Protection` lifted from
     *  `message_bodies` via the cache's LEFT JOIN (#57).
     *  `"encrypted"` / `"signed"` / `"signed-and-encrypted"` —
     *  drives the small PGP / Signed pill rendered under the
     *  date on each row.  `null` for plain mail and for
     *  envelopes whose body hasn't been fetched yet. */
    protection?: string | null
    /** Signature verdict for signed mail (#644): `"valid"`,
     *  `"invalid"`, `"unknown-signer"`, `"valid-untrusted-issuer"`,
     *  `"valid-expired-cert"`, `"signer-mismatch"`,
     *  `"revoked-key"`.  Filled in once the message has been
     *  opened (that is when the signature gets checked); `null`
     *  before that and for unsigned mail.  Colours the Signed pill. */
    signature_status?: string | null
    /** Local-only pin state (#414).  Pinned rows (and the threads
     *  they belong to) sort above everything else. */
    is_pinned?: boolean
    /** Sender-declared priority from the `X-Priority:` /
     *  `Importance:` headers (#414): `'high'` / `'low'`, absent =
     *  normal. */
    priority?: string | null
    /** User-set priority override (#414): `'high'` / `'normal'` /
     *  `'low'`, absent = untouched.  Wins over `priority` for the
     *  badge. */
    priority_override?: string | null
    /** Pending reminder time in unix-epoch seconds (#415), absent =
     *  no reminder.  Local-only like the pin; the backend clears it
     *  once the reminder fires. */
    reminder_at?: number | null
    /** Known once the body was read. */
    has_attachments?: boolean
  }

  /** Slim account row used to render the account label on each row in
      unified mode. We only need the id + display info. */
  interface Account {
    id: string
    display_name: string
    email: string
  }

  interface Props {
    /** Required when `unified` is true; otherwise unused. The list
        looks up each row's `account_id` here to render a short label. */
    accounts?: Account[]
    accountId: string
    folder?: string
    /** Aggregate INBOX across every account instead of fetching for a
        single account. The list shows an extra account label per row
        and reports the row's `account_id` back through `onselect`. */
    unified?: boolean
    /** The mail that is open. */
    selected: MessageRef | null
    /** Bumped by the parent to force a network re-fetch (manual refresh). */
    refreshToken?: number
    /** Bumped by the parent when a bulk operation rewrote the current
     *  folder's contents out from under the list (clear spam / mark
     *  all as read, #483 follow-up). Unlike `refreshToken`, whose
     *  merge-preserving refresh keeps rows the fresh batch doesn't
     *  mention (that's what protects infinite-scroll pagination), a
     *  reset drops the rendered rows and repaints from the
     *  post-operation cache — the only way rows that were *deleted*
     *  server-side actually disappear without a folder switch. */
    resetToken?: number
    /** The unified views mix accounts and folders, so the row's own
        account and folder come back, not the shown ones. */
    onselect: (mail: MessageRef) => void
    /** Bindable mirror of the rendered envelope list.  Lets the
        parent peek at "what's currently shown" without re-fetching —
        used by the auto-advance-after-delete logic to pick the next
        UID below the removed row. */
    envelopes?: EmailEnvelope[]
    /** Fires after the right-click "Move to folder…" picker (#89)
        successfully moves a message.  Same shape as `onmessagemoved`
        in `Sidebar`: parent uses it to drop the source-folder
        envelope and run the auto-advance flow when the moved row
        was the currently-open one. */
    onmessagemoved?: (moved: MessageRef) => void
    /** Bindable hint to the parent that the network refresh after
     *  the cache-paint is still in flight.  `App.svelte` ORs this
     *  with MailView's flag and shows it in the sync display (#161) — the
     *  inline "Refreshing…" strip used to live here. */
    refreshing?: boolean
    /** Bindable mirror of the post-merge thread membership map
     *  (#289 follow-up).  Keyed by `${account_id}::${folder}::${uid}`,
     *  value is every envelope in that thread's bucket newest-first
     *  (head is `[0]`).  App.svelte reads this to give MailView's
     *  archive button the thread member UIDs when the open mail is
     *  a thread head, so a single archive click can sweep the whole
     *  conversation.  Bindable rather than callback so the parent
     *  always sees the latest map without one-shot fire-and-forget
     *  semantics. */
    threadMembersByEnv?: Map<string, EmailEnvelope[]>
    /** Bindable: whether the filter lets a mail through.  The parent asks
     *  it which mail comes next. */
    shows?: (mail: EmailEnvelope) => boolean
    /** A reminder was set or removed in the menu. */
    onreminderchanged?: () => void
    /** Render conversation grouping (#334).  Default `true` — reply
     *  chains collapse under one row with an expand chevron.  Set
     *  `false` to fall back to the pre-#277 flat list where every
     *  envelope renders as its own row in date order.  Mirrors the
     *  user's `conversation_view_enabled` app preference; the
     *  parent passes the current value through. */
    conversationView?: boolean
    onconversationview?: (on: boolean) => void
    /** Take mails off the screen, with "Undo", and ask the server a moment
     *  later.  `failed` is what to say if that doesn't work. */
    onremove: (
      mails: MessageRef[],
      text: string,
      run: () => Promise<unknown>,
      failed: string,
    ) => void
    /** What the shown folder is for. */
    folderRole?: FolderRole
  }
  let {
    accounts = [],
    accountId,
    folder = 'INBOX',
    unified = false,
    selected: selectedMail,
    refreshToken = 0,
    resetToken = 0,
    onselect,
    envelopes = $bindable([]),
    onmessagemoved,
    refreshing = $bindable(false),
    threadMembersByEnv = $bindable(new Map<string, EmailEnvelope[]>()),
    shows = $bindable(() => true),
    onreminderchanged,
    conversationView = true,
    onconversationview,
    onremove,
    folderRole,
  }: Props = $props()

  const archived = $derived(isArchive(accountId) && !unified)
  /** Gates "Restore to Inbox" (#504). */
  const isTrashFolder = $derived(!archived && folderRole === 'trash')

  /** Deleting mail from an archive (#658) is final, so it asks first. */
  function confirmDelete(count: number): boolean {
    if (!archived) return true
    return confirm(m.archives_delete({ count }))
  }

  // ── Conversation-view grouping (#277) ───────────────────────
  // Bundles every envelope that shares an RFC 5322 thread root
  // into a single inbox row — the standard conversation-view
  // pattern.  The thread head is the *newest* message; siblings
  // are hidden until the user clicks the count chevron.
  //
  // `threadKeyOf` picks the most-stable identifier we have:
  //
  //   1. `references_ids[0]` — the chain's root, when this is a
  //      reply.  Two messages whose `References:` headers both
  //      start with `<root>` belong to the same thread, full stop.
  //   2. `message_id` — for top-of-thread originals.  Future
  //      replies to this mail will carry it as their first
  //      `References:` entry, so siblings still resolve correctly.
  //   3. `__solo:{account}:{uid}` — fallback for envelopes that
  //      pre-date the v31 schema migration (no parsed headers
  //      yet) or for one-off mails the server didn't tag.  Each
  //      gets its own bucket → behaves like the old flat list.
  let expandedThreads = $state<Set<string>>(new Set())

  /** Pick the conversation key for grouping (#334).  The cache now
   *  stamps a stable `thread_id` on every envelope during upsert —
   *  that's the authoritative grouping key.  We keep the header-
   *  derived fallback for envelopes that haven't gone through the
   *  warm-up pass yet (a JMAP-fetched row, or a brand-new envelope
   *  just received from the IMAP path that hasn't been read back
   *  out of the cache).  Eventually the cache stamps every row and
   *  the fallback path is dead, but the fallback keeps the UI
   *  resilient against any race / migration corner case. */
  function threadKeyOf(env: EmailEnvelope): string {
    if (env.thread_id) return env.thread_id
    if (env.references_ids && env.references_ids.length > 0) {
      return env.references_ids[0]
    }
    if (env.message_id) {
      return env.message_id
    }
    return `__solo:${env.account_id}:${env.uid}`
  }

  /** JWZ-style canonical subject: strip a leading reply / forward
   *  prefix and collapse whitespace so `"Re: Re: Test 3"` and
   *  `"Test 3 "` produce the same key (#277).
   *
   *  We strip iteratively (`Re: Re: …` happens) and match the
   *  most common prefixes across locales — `Re:`, `Fwd:`, `Fw:`,
   *  `AW:` (German), `WG:` (German forward), `SV:` (Swedish). */
  function canonicalSubject(s: string): string {
    let out = (s || '').trim()
    const prefixRe = /^(re|fwd?|aw|wg|sv)\s*(\[\d+\])?\s*:\s*/i
    while (prefixRe.test(out)) {
      out = out.replace(prefixRe, '').trim()
    }
    // Collapse interior whitespace runs to a single space so
    // double-spaces from copy-paste don't break matching.
    return out.replace(/\s+/g, ' ').toLowerCase()
  }

  /** Subject-based merge of buckets whose explicit-anchor chains
   *  are broken (#277).  After the first reference-keyed bucketing
   *  pass, walk the heads of every bucket: if a bucket's head is
   *  a reply (`subject.startsWith("Re:") || …`) AND its canonical
   *  subject equals another bucket's head canonical subject, the
   *  two are very likely the same thread that just lost its
   *  Message-ID anchor across the wire.  Merge them.
   *
   *  Floor of 4 chars on the canonical subject so trivial subjects
   *  (`"hi"`, `"?"`) don't cause a merge cascade.  This is the
   *  same subject-fallback rule every major conversation grouper
   *  implements — see [JWZ threading
   *  §5.B.iii](https://www.jwz.org/doc/threading.html). */
  function isReplyOrForward(subject: string): boolean {
    return /^(re|fwd?|aw|wg|sv)\s*(\[\d+\])?\s*:/i.test(subject || '')
  }

  // ── Participant-overlap gate for the subject fallback (#417) ──
  // A matching canonical subject alone over-groups: two unrelated
  // "Invoice" mails from different senders used to collapse into
  // one thread.  Both subject-merge passes below now additionally
  // require the two buckets to share at least one participant
  // (sender or recipient).  Reference-based threading (thread_id /
  // References) is untouched — it stays the authoritative path.

  /** The user's own account addresses, lowercased.  Excluded from
   *  participant sets because every mail in the mailbox shares
   *  "me" as sender or recipient — leaving them in would make any
   *  two same-subject mails overlap and defeat the gate. */
  const ownAddresses = $derived(
    new Set(
      accounts
        .map((a) => (a.email || '').trim().toLowerCase())
        .filter((s) => s.length > 0),
    ),
  )

  /** Bare lowercase address out of a `"Name <addr>"` display string. */
  function bareAddress(display: string): string {
    return parseFromHeader(display).email.toLowerCase()
  }

  /** Every distinct sender + recipient across a bucket's members,
   *  minus the user's own addresses.  Recomputed on demand so a
   *  bucket that just absorbed another automatically widens its
   *  participant set for later comparisons. */
  function bucketParticipants(arr: EmailEnvelope[]): Set<string> {
    const out = new Set<string>()
    for (const env of arr) {
      const from = bareAddress(env.from)
      if (from && !ownAddresses.has(from)) out.add(from)
      for (const t of env.to_addrs ?? []) {
        const a = bareAddress(t)
        if (a && !ownAddresses.has(a)) out.add(a)
      }
    }
    return out
  }

  /** True when the two buckets share at least one non-own
   *  participant.  Deliberately strict about missing data: a bucket
   *  whose participant set is empty (pre-#417 cached rows with no
   *  recipient data, or self-sent mail) never passes — a wrong
   *  merge is confusing and sticky, while a missed merge heals on
   *  the next sync once recipient data lands. */
  function participantsOverlap(
    a: EmailEnvelope[],
    b: EmailEnvelope[],
  ): boolean {
    const pa = bucketParticipants(a)
    if (pa.size === 0) return false
    const pb = bucketParticipants(b)
    for (const p of pb) {
      if (pa.has(p)) return true
    }
    return false
  }

  /** Thread keys we've already pulled the full membership for from
   *  the cache (#334).  Reset on folder change.  Used to skip the
   *  per-expand IPC round-trip on a thread the user has already
   *  expanded once. */
  let expandBackfilled = $state<Set<string>>(new Set())

  /** On-expand: pull every cached member of this thread into
   *  `envelopes` so the visible list matches the badge count.
   *  Cache-only (no IMAP) — fast, no network, no surprises.  Solo
   *  threads (`__solo:` keys) have no other members to find, so we
   *  skip the call.  Single-account only for now — unified mode
   *  spans multiple `(account_id, folder)` pairs and would need a
   *  shaped backfill that's not worth wiring until someone asks. */
  async function backfillThreadOnExpand(threadKey: string): Promise<void> {
    if (unified) return
    if (threadKey.startsWith('__solo:')) return
    if (expandBackfilled.has(threadKey)) return
    const idAtCall = accountId
    const folderAtCall = folder
    try {
      const members = await api.mail.getEnvelopesByThread({
        accountId: idAtCall,
        folder: folderAtCall,
        threadId: threadKey,
      })
      // Stale-response guard — same shape as `load()`.
      if (!isStillCurrent(idAtCall, folderAtCall, false)) return
      // Mark first so a second expand on the same thread (collapse
      // + re-expand) doesn't re-issue the round-trip.
      const next = new Set(expandBackfilled)
      next.add(threadKey)
      expandBackfilled = next
      if (members.length === 0) return
      envelopes = mergeEnvelopes(envelopes, members)
    } catch (e) {
      console.warn('get_envelopes_by_thread failed:', e)
    }
  }

  function toggleThread(key: string) {
    // Re-assign so Svelte 5 picks up the mutation — Set
    // mutations alone don't trigger reactivity.
    const next = new Set(expandedThreads)
    const expanding = !next.has(key)
    if (expanding) next.add(key)
    else next.delete(key)
    expandedThreads = next
    if (expanding) void backfillThreadOnExpand(key)
  }

  /** One row to actually paint.  Heads carry `siblingCount`
   *  and a fresh `threadKey`; siblings carry `siblingCount=0`
   *  and the same key as their head so the visual indent +
   *  toggle button can find each other.  `isLastSibling`
   *  marks the bottom-most child of an expanded thread —
   *  used to clip the dotted-line connector at the dot
   *  instead of letting it run to the row's bottom edge. */
  type RenderRow = {
    env: EmailEnvelope
    siblingCount: number
    isSibling: boolean
    isLastSibling: boolean
    threadKey: string
    /** True for every row inside the pinned block at the top of the
     *  list (#414 follow-up) — including expanded siblings of a
     *  pinned thread.  Drives the "Pinned" section header and the
     *  divider where the section ends. */
    pinnedSection?: boolean
  }

  /** Key of a row in `threadMembersByEnv` and the multi-selection. */
  function envKey(e: EmailEnvelope): string {
    return messageKey(refOf(e))
  }

  const shownEnvelopes = $derived(envelopes.filter(passes))

  const threadView = $derived.by(():
    | { rows: RenderRow[]; threadMembersByEnv: Map<string, EmailEnvelope[]> } => {
    // #334: Conversation grouping can be disabled by the user.  In
    // flat mode we emit one row per envelope and skip every
    // bucket / JWZ / orphan-merge pass.  Synthetic per-envelope
    // threadKey so the rest of the UI (selection, drag, archive-
    // affected-shownEnvelopes lookup) still has a stable handle to key
    // off; nothing groups by it because the keys are all distinct.
    if (!conversationView) {
      // #414: pinned rows first (stable within each partition, so
      // date order is preserved on both sides of the split).  Done
      // here — at render time — rather than by re-sorting
      // `shownEnvelopes`, because the merge helpers (`envelopeMerge.ts`)
      // keep that array in plain date order.
      const ordered = [
        ...shownEnvelopes.filter((e) => e.is_pinned),
        ...shownEnvelopes.filter((e) => !e.is_pinned),
      ]
      const rows: RenderRow[] = ordered.map((env) => ({
        env,
        siblingCount: 0,
        isSibling: false,
        isLastSibling: false,
        threadKey: `__solo:${env.account_id}:${env.uid}`,
        pinnedSection: !!env.is_pinned,
      }))
      // Each envelope is its own one-member "bucket" so consumers
      // that read `threadMembersByEnv` (Archive's sweep-the-thread
      // path) just see the single envelope and do nothing extra.
      const single = new Map<string, EmailEnvelope[]>()
      for (const env of shownEnvelopes) {
        single.set(envKey(env), [env])
      }
      return { rows, threadMembersByEnv: single }
    }
    // Bucket shownEnvelopes by thread key, preserving the bucket
    // order in which the *first* member appears (shownEnvelopes are
    // already date-sorted newest-first).
    const groups = new Map<string, EmailEnvelope[]>()
    for (const env of shownEnvelopes) {
      const key = threadKeyOf(env)
      const arr = groups.get(key)
      if (arr) arr.push(env)
      else groups.set(key, [env])
    }
    // Each bucket newest-first too — usually a no-op because
    // shownEnvelopes are already in that order, but explicit is
    // safer when an out-of-order arrival lands later.
    for (const arr of groups.values()) {
      arr.sort((a, b) => new Date(b.date).getTime() - new Date(a.date).getTime())
    }

    // JWZ-style subject-based merge pass (#277, gated on
    // participants since #417).  Some servers rewrite Message-IDs
    // on delivery (local-SMTP test rigs and a few conservative
    // gateway configs we've seen) so the inbox copy anchors a
    // different ID than the reply's `In-Reply-To` points at.
    // Standard practice in conversation groupers is to fall back
    // to subject matching when the header chain breaks — Unkai
    // does the same, but only folds a reply into a root it also
    // shares a participant with.
    //
    // For every reply-shaped bucket head (`Re:` / `Fwd:` / …),
    // look for another bucket whose head has the same canonical
    // subject AND whose participants overlap; merge the reply
    // bucket into that bucket.
    //
    // `byCanonicalRoot` indexes ALL *non-reply* heads (potential
    // thread roots) per canonical subject — keeping every
    // candidate (not just the first, as pre-#417) lets the
    // participant check pick the RIGHT "Invoice" root instead of
    // blindly taking whichever appeared first.  The 4-char floor
    // still avoids matching on trivial subjects like `"hi"`.
    const byCanonicalRoot = new Map<string, string[]>() // canon → root group keys
    for (const [key, arr] of groups) {
      const head = arr[arr.length - 1] // oldest in bucket = candidate root
      if (!head || isReplyOrForward(head.subject)) continue
      const canon = canonicalSubject(head.subject)
      if (canon.length < 4) continue
      const keys = byCanonicalRoot.get(canon)
      if (keys) keys.push(key)
      else byCanonicalRoot.set(canon, [key])
    }
    // `keyRedirect` maps a now-merged-away key to its merge
    // target so the seen-key bookkeeping below still resolves
    // to a group when an envelope's own `threadKey` was the
    // merged-away one.
    const keyRedirect = new Map<string, string>()
    const mergedAway = new Set<string>()
    for (const [key, arr] of groups) {
      if (mergedAway.has(key)) continue
      const head = arr[arr.length - 1]
      if (!head || !isReplyOrForward(head.subject)) continue
      const canon = canonicalSubject(head.subject)
      if (canon.length < 4) continue
      const candidates = byCanonicalRoot.get(canon)
      if (!candidates) continue
      // #417: first same-subject root the reply also shares a
      // participant with wins; no overlap anywhere → stays its
      // own thread.
      const targetKey = candidates.find(
        (c) =>
          c !== key &&
          !mergedAway.has(c) &&
          participantsOverlap(groups.get(c) ?? [], arr),
      )
      if (!targetKey) continue
      // Move every envelope into the target bucket.
      const target = groups.get(targetKey)
      if (!target) continue
      target.push(...arr)
      target.sort(
        (a, b) => new Date(b.date).getTime() - new Date(a.date).getTime(),
      )
      mergedAway.add(key)
      keyRedirect.set(key, targetKey)
    }
    for (const key of mergedAway) groups.delete(key)

    // Orphan-reply merge pass (#289, participant-gated since #417).
    // The pass above only fires when there's a non-reply head to
    // anchor the canonical-subject group on.  When the original got
    // archived or deleted on the server, every remaining bucket
    // head is a reply (`Re: Foo`), so two genuinely-same-thread
    // reply buckets stay separate even though their canonical
    // subjects match.  Fix: walk the surviving buckets, and for any
    // canonical subject appearing on multiple reply-shaped heads,
    // cluster the ones that share a participant — the *oldest*
    // bucket of a cluster (the closest-to-root surviving copy)
    // becomes its anchor.  Same ≥4-char floor.
    //
    // Pre-#417 this pass skipped canons that already had a pass-1
    // root, because without a participant check a second merge
    // opportunity meant a cascade risk on common subjects.  The
    // overlap gate now provides that safety, so orphaned reply
    // pairs cluster even when an *unrelated* root shares their
    // subject — each cluster keyed by who's actually in it.
    const orphanAnchors = new Map<string, string[]>() // canon → cluster anchor keys
    for (const [key, arr] of groups) {
      const head = arr[arr.length - 1]
      if (!head || !isReplyOrForward(head.subject)) continue
      const canon = canonicalSubject(head.subject)
      if (canon.length < 4) continue
      const anchors = orphanAnchors.get(canon)
      if (!anchors) {
        orphanAnchors.set(canon, [key])
        continue
      }
      // #417: join the first existing cluster this bucket shares a
      // participant with; none → start a new cluster for this canon.
      const existing = anchors.find(
        (a) => groups.has(a) && participantsOverlap(groups.get(a)!, arr),
      )
      if (!existing) {
        anchors.push(key)
        continue
      }
      // Pick the bucket whose oldest member is older — that's the
      // surviving anchor; merge the other into it.
      const existingArr = groups.get(existing)!
      const existingOldest = new Date(
        existingArr[existingArr.length - 1].date,
      ).getTime()
      const candidateOldest = new Date(arr[arr.length - 1].date).getTime()
      const anchorKey = candidateOldest < existingOldest ? key : existing
      const mergeKey = anchorKey === key ? existing : key
      const anchorArr = groups.get(anchorKey)
      const mergeArr = groups.get(mergeKey)
      if (!anchorArr || !mergeArr) continue
      anchorArr.push(...mergeArr)
      anchorArr.sort(
        (a, b) => new Date(b.date).getTime() - new Date(a.date).getTime(),
      )
      groups.delete(mergeKey)
      keyRedirect.set(mergeKey, anchorKey)
      anchors[anchors.indexOf(existing)] = anchorKey
    }

    /** Resolve an envelope's natural threadKey through the
     *  redirect chain to the post-merge canonical key. */
    function effectiveKey(env: EmailEnvelope): string {
      let key = threadKeyOf(env)
      // Defensive while-loop in case a redirect chain went two
      // hops (shouldn't happen with the single-pass merge, but
      // cheap insurance).
      let hops = 0
      while (keyRedirect.has(key) && hops < 8) {
        key = keyRedirect.get(key)!
        hops++
      }
      return key
    }
    // #414: emit whole thread blocks (head + expanded siblings)
    // and partition pinned blocks to the front afterwards.  A
    // thread counts as pinned when *any* member is pinned — the
    // user's pin must survive newer replies arriving and becoming
    // the visible head.  Block-level partitioning (not row-level)
    // keeps expanded siblings glued to their head.
    const blocks: { pinned: boolean; rows: RenderRow[] }[] = []
    const seen = new Set<string>()
    for (const env of shownEnvelopes) {
      const key = effectiveKey(env)
      if (seen.has(key)) continue
      seen.add(key)
      const group = groups.get(key)
      if (!group) continue
      const head = group[0]
      const siblings = group.slice(1)
      // #334: pick the authoritative member count for the badge.
      //  1. `thread_total_count` from the cache — what the local DB
      //     actually contains for this thread within this folder.
      //     This is the truth source: moves and deletes update it
      //     because the SQL aggregate is folder-scoped and skips
      //     `pending_action` tombstones.
      //  2. The visible group size — never under-report what's on
      //     screen (cold-cache races aside, this stays ≤ cachedTotal).
      //
      // We deliberately do NOT use the References-chain depth as a
      // lower bound: while it correctly reflects what *once existed*
      // in the conversation, it can't see deletions/moves, so it
      // over-reports for threads whose older members were
      // archived or trashed (the badge would say "4" when only 2
      // are actually in this folder).
      let cachedTotal = 0
      for (const m of group) {
        if (typeof m.thread_total_count === 'number' && m.thread_total_count > cachedTotal) {
          cachedTotal = m.thread_total_count
        }
      }
      const totalCount = Math.max(group.length, cachedTotal)
      const blockRows: RenderRow[] = [
        {
          env: head,
          siblingCount: totalCount - 1,
          isSibling: false,
          isLastSibling: false,
          threadKey: key,
        },
      ]
      if (expandedThreads.has(key)) {
        for (let i = 0; i < siblings.length; i++) {
          blockRows.push({
            env: siblings[i],
            siblingCount: 0,
            isSibling: true,
            isLastSibling: i === siblings.length - 1,
            threadKey: key,
          })
        }
      }
      blocks.push({ pinned: group.some((g) => g.is_pinned), rows: blockRows })
    }
    const out: RenderRow[] = [
      ...blocks.filter((b) => b.pinned),
      ...blocks.filter((b) => !b.pinned),
    ].flatMap((b) => b.rows.map((r) => ({ ...r, pinnedSection: b.pinned })))
    // Build a side-map from envelope identity to its post-merge
    // bucket (#289 follow-up).  `affectedEnvelopes` consults this
    // when the user drags or right-clicks a thread head so the
    // move expands to every member of the thread, not just the
    // visible head row.  The map is built in the same pass as the
    // rows so we don't pay a second bucketing for the side
    // affordance.
    const threadMembersByEnv = new Map<string, EmailEnvelope[]>()
    for (const env of shownEnvelopes) {
      const key = effectiveKey(env)
      const bucket = groups.get(key)
      if (bucket) threadMembersByEnv.set(envKey(env), bucket)
    }
    return { rows: out, threadMembersByEnv }
  })

  // ── Filter ──────────────────────────────────────────────────
  type ListFilter = 'all' | 'unread' | 'flagged' | 'attachment'
  let filter = $state<ListFilter>('all')
  /** Pages fetched for the filter without the user scrolling.  With few
   *  matches the list never fills up, and going on by itself would fetch
   *  the whole folder. */
  let filterPages = $state(0)
  const FILTER_PAGES = 4
  const filterPaused = $derived(filter !== 'all' && filterPages >= FILTER_PAGES)
  $effect(() => {
    void [filter, accountId, folder, unified]
    filterPages = 0
  })
  const filters = $derived<{ value: ListFilter; label: string }[]>([
    { value: 'all', label: m.maillist_filter_all() },
    { value: 'unread', label: m.maillist_filter_unread() },
    { value: 'flagged', label: m.maillist_filter_flagged() },
    { value: 'attachment', label: m.maillist_filter_attachment() },
  ])
  function passes(env: EmailEnvelope): boolean {
    if (removals.hides(refOf(env))) return false
    // Opening an unread mail marks it as read; it stays in the list
    // while it is open.
    if (isSameMessage(selectedMail, refOf(env))) return true
    switch (filter) {
      case 'unread':
        return !env.is_read
      case 'flagged':
        return env.is_starred
      case 'attachment':
        return !!env.has_attachments
      default:
        return true
    }
  }

  let renderRows = $derived(threadView.rows)
  /** The rows with the heading that starts above them. */
  const headedRows = $derived.by(() => {
    const now = new Date()
    let last = ''
    return renderRows.map((row) => {
      const heading = row.isSibling
        ? last
        : row.pinnedSection
          ? m.mail_pinned_title()
          : dayHeading(new Date(row.env.date), now)
      const starts = heading !== last
      last = heading
      return { ...row, heading: starts ? heading : null }
    })
  })
  shows = passes
  // Mirror the derived map into the bindable prop so App.svelte sees
  // each fresh bucketing pass.  `$effect` (not `$derived`) because
  // we already declared `threadMembersByEnv` as a bindable prop
  // above — derive-into-prop isn't supported, but a one-line effect
  // achieves the same observable behaviour.
  $effect(() => {
    threadMembersByEnv = threadView.threadMembersByEnv
  })

  /** Short label for the per-row account chip in unified mode. We
      prefer the display name and fall back to the email's local part
      so the chip stays compact even with long names. */
  function accountLabel(id: string): string {
    const a = accounts.find((x) => x.id === id)
    if (!a) return ''
    if (a.display_name) return a.display_name
    return a.email.split('@')[0] ?? a.email
  }

  // ── Fetch state ─────────────────────────────────────────────
  //
  // Two-phase load: first ask the cache (instant, offline-safe), then
  // kick off the network refresh in parallel. `loading` covers the
  // *initial* paint and is dropped as soon as either source returns.
  // `refreshing` stays true while the network call is still in flight
  // after the cache has rendered, so the UI can show a subtle hint
  // without blanking the list.
  let loading = $state(true)
  let error = $state('')

  // ── Multi-select (#89, follow-up) ─────────────────────────────
  // Ctrl/Cmd+clicking rows toggles them in this set; plain-clicking
  // any row clears the set and falls through to the existing
  // single-row select (`onselect`).  The set persists across the
  // session as long as the folder + account stay the same — we
  // clear it whenever the inputs change so a leftover selection
  // never leaks across folders.
  let multiSelected = $state<Set<string>>(new Set())

  $effect(() => {
    // Tracked so the effect re-runs on context change.
    void accountId
    void folder
    void unified
    multiSelected = new Set()
    filter = 'all'
  })

  function onRowClick(e: MouseEvent, env: EmailEnvelope) {
    if (e.ctrlKey || e.metaKey) {
      // Ctrl/Cmd+click → toggle in multi-select; never opens the row.
      // First ctrl-click on a fresh state promotes the currently-
      // open row into the set so the user's "selection" mental
      // model matches the standard mail-client behaviour: plain-
      // click A, ctrl-click B, drag → both A and B move.  Without
      // this promotion
      // A wasn't in the multi-set and got left behind on every
      // batch operation, which is what looked like "the last
      // selected mail won't move".
      const next = new Set(multiSelected)
      const key = envKey(env)
      if (next.size === 0 && selectedMail && messageKey(selectedMail) !== key) {
        next.add(messageKey(selectedMail))
      }
      if (next.has(key)) next.delete(key)
      else next.add(key)
      multiSelected = next
      return
    }
    // Plain click — clear multi-select and open as before.
    if (multiSelected.size > 0) multiSelected = new Set()
    onselect(refOf(env))
  }

  /** The checkbox behind the avatar.  Same set as with Ctrl+click, but it
   *  never takes the open mail along. */
  function toggleSelected(env: EmailEnvelope) {
    const next = new Set(multiSelected)
    if (!next.delete(envKey(env))) next.add(envKey(env))
    multiSelected = next
  }
  /** Only what is on screen: an action never touches a mail that the filter
   *  hides. */
  const selectedEnvelopes = $derived(
    multiSelected.size === 0 ? [] : shownEnvelopes.filter((e) => multiSelected.has(envKey(e))),
  )
  function clearSelection() {
    multiSelected = new Set()
  }
  function setFilter(value: ListFilter) {
    if (value === filter) return
    clearSelection()
    filter = value
  }

  function markSelected() {
    const read = selectedEnvelopes.some((e) => !e.is_read)
    for (const env of selectedEnvelopes) if (env.is_read !== read) void toggleEnvelopeRead(env)
    multiSelected = new Set()
  }

  /** Envelopes that should be acted on for an operation triggered
   *  on `env`.  Two affordances stack:
   *
   *  1. **Multi-select expansion** — when `env` is part of a
   *     multi-select group with more than one row, we operate on the
   *     whole group, matching the standard mail-client right-click
   *     + drag behaviour.
   *  2. **Thread-head expansion** (#289 follow-up) — when
   *     `opts.expandThread` is true and the targeted envelope is the
   *     head of a multi-member thread (the row that carries the
   *     count badge), we expand to every member of that thread so a
   *     move-via-drag or move-via-picker on the head moves the whole
   *     conversation, not just the visible row.  Layered on top of
   *     multi-select: each selected head's thread is expanded in
   *     turn, deduped by `(account_id, folder, uid)` so a sibling
   *     that's also separately selected isn't moved twice.
   *
   *  `expandThread` defaults to `false` so destructive paths (delete)
   *  and per-row toggles (read / unread) keep the previous one-row-
   *  at-a-time semantics.  Move-shaped paths (drag, right-click "Move
   *  to folder") opt in. */
  function affectedEnvelopes(
    env: EmailEnvelope,
    opts: { expandThread?: boolean } = {},
  ): EmailEnvelope[] {
    const expand = opts.expandThread === true
    /** Walk an envelope's thread membership and decide whether to
     *  expand: only when the envelope is the head (members[0]) of
     *  a multi-member bucket.  Returns the bucket when expanding,
     *  `[env]` otherwise.  Reference equality on `members[0]` is
     *  safe because the bucket holds the same envelope references
     *  from the bound list. */
    const expandIfHead = (e: EmailEnvelope): EmailEnvelope[] => {
      if (!expand) return [e]
      const members = threadMembersByEnv.get(envKey(e))
      if (members && members.length > 1 && members[0] === e) {
        return members
      }
      return [e]
    }

    if (selectedEnvelopes.length > 1 && multiSelected.has(envKey(env))) {
      const selected = selectedEnvelopes
      if (!expand) return selected
      const out: EmailEnvelope[] = []
      const seen = new Set<string>()
      for (const e of selected) {
        for (const m of expandIfHead(e)) {
          const k = envKey(m)
          if (seen.has(k)) continue
          seen.add(k)
          out.push(m)
        }
      }
      return out
    }
    return expandIfHead(env)
  }

  // ── Move-to-folder picker (#89) — opened via the right-click
  // "Move to folder…" entry.  We hold the envelope group being
  // moved here so the picker can target the right account even in
  // unified mode, and so `move_message` gets the correct source
  // `folder` field for each envelope.
  let movingGroup = $state<EmailEnvelope[] | null>(null)

  async function moveGroupToFolder(group: EmailEnvelope[], dest: string) {
    movingGroup = null
    // Group by (accountId, sourceFolder) so each subgroup goes
    // through a single batched IMAP MOVE on the backend
    // (`move_messages`).  Looping per-UID with `move_message` opened
    // a fresh IMAP connection every time and some servers were
    // dropping the last move in the burst due to rapid connection
    // recycling — the batched command does the whole subgroup in
    // one COPY + STORE + EXPUNGE round-trip.
    const moving = group.map(refOf).filter((mail) => mail.folder !== dest)
    const groups = groupByFolder(moving)

    // Optimistic UI (#174): snapshot the envelope set being moved
    // for restore-on-failure, then notify the parent for each
    // moved UID FIRST so its auto-advance fires against the
    // still-populated list.  The parent's
    // `App.onMessageRemoved` splices `mailListEnvelopes` (which
    // is bound back to our local `envelopes`), so the local
    // list updates without a separate splice here.  Each
    // backend call's `move_messages` IPC also tombstones the
    // matching cache rows so a folder switch mid-flight doesn't
    // briefly resurrect them.
    const movedKeys = new Set(moving.map(messageKey))
    const removedSnapshot = envelopes.filter((e) => movedKeys.has(envKey(e)))
    for (const e of removedSnapshot) onmessagemoved?.(refOf(e))

    const succeeded: number[] = []
    const failed = new Set<string>()
    const failures: unknown[] = []
    for (const g of groups) {
      try {
        const moved = await api.mail.moveMessages({
          accountId: g.accountId,
          folder: g.folder,
          uids: g.uids,
          destFolder: dest,
        })
        succeeded.push(...moved)
      } catch (err) {
        console.warn('move_messages failed', err)
        failures.push(err)
        for (const uid of g.uids) failed.add(messageKey({ ...g, uid }))
      }
    }
    if (failures.length > 0) {
      // Re-insert any envelopes whose subgroup failed.  We rebuild
      // the list rather than splice-by-index because successful
      // moves in earlier subgroups have already shifted indexes.
      const shown = new Set(envelopes.map(envKey))
      const restore = removedSnapshot.filter(
        (e) => failed.has(envKey(e)) && !shown.has(envKey(e)),
      )
      // Keep the user's date-sorted order — easier to merge than
      // try to re-establish exact original indexes against the
      // mutated list.
      const merged = [...envelopes, ...restore].sort(
        (a, b) => +new Date(b.date) - +new Date(a.date),
      )
      envelopes = merged
      error =
        succeeded.length === 0
          ? formatError(failures[0]) || m.sidebar_move_failed()
          : m.sidebar_move_partly_failed({ moved: succeeded.length, total: moving.length })
    }
    multiSelected = new Set()
  }

  // ── Drag source: serialize a list of {accountId, folder, uid}
  // into the dataTransfer payload so Sidebar's folder rows (#89)
  // can iterate moves on drop.  The payload is always an array —
  // single-row drags become a 1-element list.  When the dragged
  // row is part of a multi-select group, the whole group rides
  // along.  The custom `application/x-unkai-mail` MIME type means
  // the browser ignores the drag for non-Sidebar drop targets.
  function onMailDragStart(e: DragEvent, env: EmailEnvelope) {
    if (!e.dataTransfer) return
    // Dragging a row that *isn't* part of an existing multi-select
    // shouldn't drag the multi-select set — that would surprise the
    // user.  The affectedEnvelopes() rule already does the right
    // thing: it only expands to the group when the dragged row is
    // a member.
    //
    // Dragging a thread head, however, should sweep the whole
    // conversation into the move (#289 follow-up) — the head row
    // is the user's primary handle for the thread, and dragging
    // it without its siblings would silently leave them behind in
    // the source folder.  `expandThread: true` opts this drag into
    // that behaviour; multi-drag preview's "[+] N" badge then
    // reflects the actual total moved.
    const group = affectedEnvelopes(env, { expandThread: true })
    const payload = group.map(refOf)
    e.dataTransfer.setData(
      'application/x-unkai-mail',
      JSON.stringify(payload),
    )
    e.dataTransfer.effectAllowed = 'move'

    // Multi-drag preview: clone the row that triggered the drag
    // and stamp a "[+] N" badge in its bottom-right corner so the
    // user can see how many messages are moving.  Single-drag
    // keeps the default browser drag image — there's no count to
    // show and the row's own visual already conveys what's
    // moving.  The clone is appended offscreen and scheduled for
    // removal after the next frame (setDragImage needs the node
    // to be in the live DOM at the moment the browser snapshots
    // it; removing immediately would beat that snapshot).
    if (group.length <= 1) return
    const rowEl = e.currentTarget as HTMLElement | null
    if (!rowEl) return
    // The drag image — a clone of the row at full opacity.  No
    // badge inside the bitmap, because the OS rendering applies
    // its own opacity to whatever's in the drag image and that
    // would also fade the badge.  Instead the badge floats as a
    // separate live DOM element pinned to the bottom-right
    // corner of the drag image (see `attachFloatingBadge`) and
    // stays at 100% opacity.
    const rect = anchorRect(rowEl)
    const preview = buildRowDragImage(rowEl)
    const dragAnchor = 16 // matches the (16, 16) offset passed to setDragImage
    if (preview) {
      e.dataTransfer.setDragImage(preview, dragAnchor, dragAnchor)
    }
    attachFloatingBadge(group.length, rect.width, rect.height, dragAnchor)
  }

  /** Clone the source row off-screen at full opacity for use as
   *  the OS-level drag image.  No badge — the badge is rendered
   *  separately, see `attachFloatingBadge`. */
  function buildRowDragImage(rowEl: HTMLElement): HTMLElement | null {
    try {
      // Layout-space width: the clone lives in the zoomed DOM, so
      // sizing it in visual pixels would render it oversized.
      const rect = anchorRect(rowEl)
      const wrapper = document.createElement('div')
      wrapper.style.position = 'fixed'
      wrapper.style.top = '-9999px'
      wrapper.style.left = '-9999px'
      wrapper.style.width = `${rect.width}px`
      wrapper.style.pointerEvents = 'none'
      wrapper.style.boxShadow = '0 8px 20px rgb(0 0 0 / 0.18)'
      wrapper.style.borderRadius = '6px'
      wrapper.style.overflow = 'hidden'
      const clone = rowEl.cloneNode(true) as HTMLElement
      clone.style.width = `${rect.width}px`
      clone.style.background = getComputedStyle(rowEl).backgroundColor
      wrapper.appendChild(clone)
      document.body.appendChild(wrapper)
      // Tear down after the browser has snapshotted the bitmap.
      // `setTimeout(..., 0)` lands the cleanup on the next
      // macrotask, after dragstart's microtask checkpoint where
      // Edge WebView2 takes its snapshot.
      setTimeout(() => wrapper.remove(), 0)
      return wrapper
    } catch (e) {
      console.warn('drag-image clone failed:', e)
      return null
    }
  }

  /** Float a "[+] N" badge that tracks the cursor during a
   *  multi-drag.  Lives in the live DOM (not in the OS drag
   *  bitmap) so the OS' uniform drag-image opacity doesn't
   *  affect it — the badge renders at 100% opacity throughout
   *  the drag.  We listen for `dragover` on the document to
   *  update the badge's position and tear down on `dragend` /
   *  `drop`.  Idempotent: a previous badge from an aborted
   *  drag is removed before we attach a new one. */
  let floatingBadgeEl: HTMLElement | null = null
  let floatingBadgeCleanup: (() => void) | null = null
  function attachFloatingBadge(
    count: number,
    rowWidth: number,
    rowHeight: number,
    dragAnchor: number,
  ) {
    detachFloatingBadge()
    const themed = getComputedStyle(document.documentElement)
      .getPropertyValue('--color-primary-500')
      .trim()
    const accent = themed || '#3b82f6'

    const wrap = document.createElement('div')
    wrap.style.position = 'fixed'
    wrap.style.zIndex = '999999'
    wrap.style.pointerEvents = 'none'
    wrap.style.display = 'inline-flex'
    wrap.style.alignItems = 'center'
    wrap.style.gap = '4px'
    // Position at -9999 initially so the badge doesn't flash at
    // (0,0) in the upper-left between dragstart and the first
    // dragover event.
    wrap.style.top = '-9999px'
    wrap.style.left = '-9999px'

    const circle = document.createElement('span')
    circle.style.width = '20px'
    circle.style.height = '20px'
    circle.style.borderRadius = '999px'
    circle.style.display = 'inline-flex'
    circle.style.alignItems = 'center'
    circle.style.justifyContent = 'center'
    circle.style.background = accent
    circle.style.boxShadow = '0 2px 6px rgb(0 0 0 / 0.25)'
    circle.style.opacity = '0.8'
    // Render the `+` as inline SVG instead of a text glyph.
    // Text-rendered `+` characters carry the host font's
    // baseline / cap-height bias and end up visually off-centre
    // inside the circle even with flex alignment.  An SVG with
    // explicitly-positioned strokes lands perfectly centred
    // regardless of font.
    circle.innerHTML =
      '<svg width="10" height="10" viewBox="0 0 12 12" fill="none" stroke="white" stroke-width="2.5" stroke-linecap="round" aria-hidden="true">' +
      '<line x1="6" y1="2" x2="6" y2="10"/>' +
      '<line x1="2" y1="6" x2="10" y2="6"/>' +
      '</svg>'

    const num = document.createElement('span')
    num.style.fontWeight = '700'
    num.style.fontSize = '12px'
    num.style.padding = '1px 6px'
    num.style.borderRadius = '999px'
    num.style.background = 'white'
    num.style.color = accent
    num.style.boxShadow = '0 2px 6px rgb(0 0 0 / 0.25)'
    num.style.opacity = '0.8'
    num.textContent = String(count)

    wrap.appendChild(circle)
    wrap.appendChild(num)
    document.body.appendChild(wrap)
    floatingBadgeEl = wrap

    // Capture the badge's intrinsic dimensions once it's been
    // appended to the live DOM — needed below to anchor its
    // bottom-right edge precisely at the drag image's
    // bottom-right corner.  Falls back to a sensible default if
    // the layout query somehow returns 0 (it shouldn't, but the
    // pin should still produce a non-broken result).
    const badgeRect = anchorRect(wrap)
    const badgeW = badgeRect.width || 56
    const badgeH = badgeRect.height || 22

    // Pin the badge to the bottom-right of the drag image.  The
    // OS draws the drag image with its top-left at
    //   `cursor - (dragAnchor, dragAnchor)`,
    // so its bottom-right corner sits at
    //   `cursor + (rowWidth - dragAnchor, rowHeight - dragAnchor)`.
    // We then offset the badge so its OWN bottom-right edge
    // lands there (with a 6px inset so the badge doesn't
    // overhang the row clone's rounded corner).
    const inset = 6
    const onDocDragOver = (ev: DragEvent) => {
      if (!floatingBadgeEl) return
      // Some engines fire dragover with (0, 0) coordinates when
      // the cursor leaves the window briefly; ignore those so
      // the badge doesn't snap to the corner.
      if (ev.clientX === 0 && ev.clientY === 0) return
      const cursor = cursorAnchor(ev)
      const dragImageRight = cursor.x + (rowWidth - dragAnchor)
      const dragImageBottom = cursor.y + (rowHeight - dragAnchor)
      floatingBadgeEl.style.left = `${dragImageRight - badgeW - inset}px`
      floatingBadgeEl.style.top = `${dragImageBottom - badgeH - inset}px`
    }
    const onEnd = () => detachFloatingBadge()
    document.addEventListener('dragover', onDocDragOver, true)
    document.addEventListener('dragend', onEnd, true)
    document.addEventListener('drop', onEnd, true)
    floatingBadgeCleanup = () => {
      document.removeEventListener('dragover', onDocDragOver, true)
      document.removeEventListener('dragend', onEnd, true)
      document.removeEventListener('drop', onEnd, true)
    }
  }
  function detachFloatingBadge() {
    if (floatingBadgeEl) {
      floatingBadgeEl.remove()
      floatingBadgeEl = null
    }
    if (floatingBadgeCleanup) {
      floatingBadgeCleanup()
      floatingBadgeCleanup = null
    }
  }

  // Infinite-scroll pagination state (#194). It belongs to the folder
  // on screen: a refresh of the same folder keeps it, opening another
  // folder resets it (see the load effect below).
  const PAGE_SIZE = 50
  let loadingOlder = $state(false)
  /** The bottom of the folder was reached, nothing left to fetch. */
  let olderExhausted = $state(false)
  /** The last round failed. Automatic loading pauses until the next
   *  refresh or a click on the retry button, so an unreachable server
   *  isn't hammered on every scroll event. */
  let olderFailed = $state(false)
  /** How far down the folder has been fetched (#650). */
  let olderCursor: OlderCursor = {}
  /** Bumped on every reset so a round still in flight for the previous
   *  folder can't write into the new folder's pagination state. */
  let olderEpoch = 0
  let scrollContainer = $state<HTMLDivElement | null>(null)

  /** Snapshot of the (account, folder, unified) tuple the last
   *  time the load effect ran.  Used to distinguish "folder /
   *  account changed" (envelopes from the previous view must be
   *  cleared so they don't leak into the new folder) from
   *  "refreshToken bumped while folder unchanged" (envelopes
   *  must be PRESERVED so any older pages the user paginated to
   *  via infinite scroll survive — the merge path in `load()`
   *  handles that case). Without this distinction the previous
   *  fix to the refresh-clobber bug also caused mails from one
   *  folder to leak into the next on folder switch. */
  let lastFolderKey = $state('')

  /** Last `resetToken` value the load effect consumed — a bump
   *  means the parent wants replace-semantics for the next load
   *  (see the prop doc), which reuses the same clear-the-rows
   *  branch a folder switch takes. */
  let lastResetToken = $state(0)

  /** Shared stale-response predicate. A pending fetch's response is
   *  still relevant iff every dimension that selects which list the
   *  user is actually looking at still matches what the parent
   *  currently has:
   *
   *    - **mode** — toggling unified <-> single-account always
   *      replaces the visible list, so a stale response from the
   *      other mode never belongs.
   *    - **folder** — required in both modes; the unified-mode
   *      sentinel folders (#322) each route to a distinct list, so
   *      it's no longer safe to skip this check in unified mode
   *      (it used to be when "All Inboxes" was the only unified
   *      destination).
   *    - **account** — only meaningful in single-account mode;
   *      unified aggregates across accounts so the account dimension
   *      doesn't pin the view.
   */
  function isStillCurrent(id: string, f: string, isUnified: boolean): boolean {
    if (isUnified !== unified) return false
    if (f !== folder) return false
    if (!isUnified && id !== accountId) return false
    return true
  }

  // Re-fetch whenever the account, folder, unified flag, or
  // refreshToken changes.  Clears the rendered envelope list and
  // the pagination state IF the (account, folder, unified) tuple
  // changed — the merge path in `load()` only does the right thing
  // within a single folder.
  $effect(() => {
    refreshToken
    const key = `${unified ? '__all__' : accountId}::${folder}`
    if (key !== lastFolderKey || resetToken !== lastResetToken) {
      envelopes = []
      lastFolderKey = key
      lastResetToken = resetToken
      // #334: on-expand backfill is folder-scoped — start the new
      // folder with a fresh "haven't pulled the rest of any thread
      // yet" slate.
      expandBackfilled = new Set()
      // #334: suppress the conversation badge until the eager
      // prefetch for this folder has settled.  Without this the
      // badge briefly shows the cache-as-of-now count, then jumps
      // as the prefetch lands more thread members.
      prefetchSettled = false
      prefetchedFor = null
      olderEpoch++
      olderCursor = {}
      loadingOlder = false
      olderExhausted = false
    }
    olderFailed = false
    void load(accountId, folder, unified)
  })

  // Merging rules for refreshes vs. conversation backfill live in
  // `envelopeMerge.ts` (unit-tested). Refreshes go through
  // `reconcileEnvelopes`, which keeps paginated older pages (#194) but
  // drops rows the refreshed window proves expunged (#639); the
  // on-expand backfill uses the additive `mergeEnvelopes`. When the
  // *app itself* rewrote the folder (clear spam / mark all as read),
  // the parent bumps `resetToken` instead, which clears the list and
  // repaints from scratch.

  async function load(id: string, f: string, isUnified: boolean) {
    // The "Loading…" placeholder replaces the whole list, which also
    // throws away the scroll position. Only show it when there is
    // nothing to keep on screen (#650). Untracked because this part
    // still runs inside the load effect.
    loading = untrack(() => envelopes.length === 0)
    refreshing = false
    error = ''

    // Stale-response guard helper — `id`, `f`, and `isUnified` close
    // over the call's arguments while `accountId`/`folder`/`unified`
    // refer to whatever the parent currently has. Single function so
    // every load path (initial fetch, older-page fetch) routes
    // through the same predicate and can't drift apart.
    const stillCurrent = () => isStillCurrent(id, f, isUnified)

    // Resolve which backend command pair to call. Three cases:
    //   - Sentinel folder for a global "All Sent" / "All Drafts" view
    //     (#322): each account's actual Sent/Drafts folder name differs,
    //     so the backend resolves them per-account and aggregates by
    //     (account_id, folder) pairs.
    //   - Unified Inbox: every account's INBOX shares the same name,
    //     so a single-folder-name aggregator suffices.
    //   - Single account: plain per-account fetch.
    const specialKind = isUnified ? unifiedSpecialKind(f) : null

    // Cache first — usually instant, may return [] on cold start.
    try {
      const cached = await (specialKind !== null
        ? api.mail.getUnifiedSpecialCachedEnvelopes({ special: specialKind, limit: PAGE_SIZE })
        : isUnified
          ? api.mail.getUnifiedCachedEnvelopes({ folder: f, limit: PAGE_SIZE })
          : api.mail.getCachedEnvelopes({ accountId: id, folder: f, limit: PAGE_SIZE }))
      if (stillCurrent()) {
        envelopes = reconcileEnvelopes(envelopes, cached, PAGE_SIZE)
        if (envelopes.length > 0) loading = false
      }
    } catch (e: any) {
      // Cache miss is not an error — just ignore and wait for network.
      console.warn('get_cached_envelopes failed:', e)
    }

    // Network refresh. Always runs, even when the cache hit, so users
    // see new mail as soon as the server responds.
    refreshing = envelopes.length > 0
    try {
      const fresh = await (specialKind !== null
        ? api.mail.fetchUnifiedSpecialEnvelopes({ special: specialKind, limit: PAGE_SIZE })
        : isUnified
          ? api.mail.fetchUnifiedEnvelopes({ folder: f, limit: PAGE_SIZE })
          : api.mail.fetchEnvelopes({ accountId: id, folder: f, limit: PAGE_SIZE }))
      if (stillCurrent()) {
        envelopes = reconcileEnvelopes(envelopes, fresh, PAGE_SIZE)
      }
    } catch (e: any) {
      if (envelopes.length === 0) {
        error = formatError(e) || m.mail_load_failed()
      } else {
        console.warn('fetch_envelopes failed (showing cached):', e)
      }
    } finally {
      loading = false
      refreshing = false
    }
  }

  /** Fetch the next page of older envelopes (#194) and add it to
   *  `envelopes`. The backend also writes it to the cache. Triggered
   *  by the prefetch and near-bottom checks below, and by the retry
   *  button. */
  async function loadOlder() {
    if (loadingOlder || olderExhausted || envelopes.length === 0) return
    if (loading) return  // initial paint still in flight

    // Global "All Sent" / "All Drafts" (#322) don't support older-page
    // pagination yet — the per-account folder-name resolution would
    // need a parallel backend command to `fetch_older_unified_envelopes`.
    // The newest-PAGE_SIZE window is plenty for outgoing/draft volumes
    // in practice; defer pagination until a user actually asks for it.
    if (unified && unifiedSpecialKind(folder) !== null) {
      olderExhausted = true
      return
    }

    const epoch = olderEpoch
    const idAtCall = accountId
    const folderAtCall = folder
    const unifiedAtCall = unified
    const isStale = () =>
      epoch !== olderEpoch || !isStillCurrent(idAtCall, folderAtCall, unifiedAtCall)
    loadingOlder = true
    olderFailed = false
    try {
      const next = await fetchNextOlderRows<EmailEnvelope>({
        cursor: olderCursor,
        fetchPage: (cursor) =>
          unifiedAtCall
            ? api.mail.fetchOlderUnifiedEnvelopes({
                folder: folderAtCall,
                beforeUidPerAccount: cursor,
                limit: PAGE_SIZE,
              })
            : api.mail.fetchOlderEnvelopes({
                accountId: idAtCall,
                folder: folderAtCall,
                beforeUid: cursor[idAtCall] ?? null,
                limit: PAGE_SIZE,
              }),
        isNew: (row) =>
          !envelopes.some((e) => e.uid === row.uid && e.account_id === row.account_id),
        isStale,
      })
      if (isStale()) return

      olderCursor = next.cursor
      if (next.rows.length > 0) envelopes = mergeEnvelopes(envelopes, next.rows)
      if (!next.hasMore) olderExhausted = true
      else if (next.rows.length === 0) olderFailed = true
    } catch (e) {
      console.warn('loading older mail failed:', e)
      if (!isStale()) olderFailed = true
    } finally {
      if (epoch === olderEpoch) loadingOlder = false
    }
  }

  /** How far above the bottom we trigger the next "load older"
   *  round.  Generous (~2 viewports' worth of buffer) so the
   *  network round-trip lands well before the user actually
   *  scrolls into the unloaded region — they never see the
   *  spinner unless they're scrolling at hard-flick speed. */
  const PAGER_PREFETCH_PX = 1500

  /** Fire the next "load older" round if the user is within
   *  `PAGER_PREFETCH_PX` of the bottom. */
  function loadOlderIfNearBottom() {
    const el = scrollContainer
    // Height 0 = the list isn't laid out, so "near the bottom" would
    // be meaningless (and always true).
    if (!el || el.clientHeight === 0 || olderFailed) return
    const distanceFromBottom = el.scrollHeight - el.scrollTop - el.clientHeight
    if (distanceFromBottom < PAGER_PREFETCH_PX) {
      if (filterPaused) return
      if (filter !== 'all') filterPages++
      void loadOlder()
    }
  }
  function searchFurther() {
    filterPages = 0
    void loadOlder()
  }

  // Scroll events alone aren't enough (#650): when a page adds little
  // or no height (its mails fold into collapsed conversations, or the
  // window is tall) a user sitting at the bottom can't scroll any
  // further, so no event would ever ask for the next page. Check again
  // whenever the rows changed or a round finished; effects run after
  // the DOM update, so the measured height is current.
  $effect(() => {
    void envelopes
    if (loading || loadingOlder || olderExhausted || olderFailed || !prefetchSettled) return
    untrack(loadOlderIfNearBottom)
  })

  /** Eager prefetch (#194 follow-up): as soon as the initial
   *  load lands, kick off the next page in the background so
   *  the user can scroll past the first 50 rows without ever
   *  hitting a "Loading older messages…" pause. Re-fires when
   *  the folder / account / unified flag changes — each fresh
   *  open prefetches its own next page. The flag below stops
   *  it from looping past the first prefetch on any given
   *  folder; subsequent pages still come via the scroll-based
   *  trigger. */
  let prefetchedFor = $state<string | null>(null)
  /** Has the initial eager prefetch for the current folder *settled*
   *  (returned, regardless of outcome)?  #334: while it's in flight,
   *  the conversation-count badge can still be growing — a thread
   *  whose older members are about to arrive will report a too-low
   *  count from the cache.  We suppress the badge during this brief
   *  window so the user never sees a "2 → 4" jump; once the
   *  prefetch lands and the cache has the right shape, the badge
   *  pops in at the correct number. */
  let prefetchSettled = $state<boolean>(false)
  $effect(() => {
    const key = `${unified ? '__all__' : accountId}::${folder}`
    if (prefetchedFor === key) return
    if (loading || loadingOlder) return
    if (envelopes.length === 0) return
    if (olderExhausted) {
      // No older page to fetch — nothing to wait for; badge is as
      // stable as it'll ever get.
      prefetchedFor = key
      prefetchSettled = true
      return
    }
    prefetchedFor = key
    prefetchSettled = false
    void loadOlder().finally(() => {
      // Re-check the key in case the user changed folders before
      // the round-trip landed; in that case `lastFolderKey` has
      // moved on and our settle signal would be stale.
      const liveKey = `${unified ? '__all__' : accountId}::${folder}`
      if (liveKey === key) prefetchSettled = true
    })
  })

  // ── Answered-indicator (#255) ───────────────────────────────
  // Small icon prefixed to the subject when this message has
  // been answered.  Three sources of truth, in priority order:
  //
  //   1. `replied_kind` — Unkai stamped this when the user
  //      replied via Compose.  Carries the *kind* of reply
  //      (reply / reply-all / meeting), so we can pick the
  //      matching icon.
  //   2. `is_answered` — the IMAP `\Answered` system flag.
  //      True when *anyone* (Unkai, another mail client, the
  //      user's phone) has answered the message.  We don't
  //      know how, so fall back to the generic reply icon.
  //   3. neither — return null, the subject renders without an
  //      icon prefix.
  function answeredIconName(
    env: EmailEnvelope,
  ): 'reply' | 'reply-all' | 'respond-with-meeting' | null {
    switch (env.replied_kind) {
      case 'reply':
        return 'reply'
      case 'reply-all':
        return 'reply-all'
      case 'meeting':
        return 'respond-with-meeting'
    }
    return env.is_answered ? 'reply' : null
  }
  function answeredIconTitle(env: EmailEnvelope): string {
    switch (env.replied_kind) {
      case 'reply':
        return m.maillist_replied()
      case 'reply-all':
        return m.maillist_replied_all()
      case 'meeting':
        return m.maillist_replied_meeting()
    }
    return m.maillist_answered()
  }

  // ── Right-click context menu ──────────────────────────────────
  // Positioned absolutely at the click coordinates. Closing it is
  // delegated to a window-level click / keydown listener so any
  // interaction outside the menu dismisses it (no overlay element
  // needed). Menu actions act on the captured `env`, not on whatever
  // is currently selected — right-clicking row B while row A is open
  // should affect row B.
  let contextMenu = $state<{
    x: number
    y: number
    env: EmailEnvelope
  } | null>(null)

  function openContextMenu(e: MouseEvent, env: EmailEnvelope) {
    e.preventDefault()
    openMenuFor(env, cursorAnchor(e))
  }

  function openMenuFor(env: EmailEnvelope, at: { x: number; y: number }) {
    contextMenu = { ...at, env }
  }

  function closeContextMenu() {
    contextMenu = null
  }

  $effect(() => {
    if (!contextMenu) return
    const onDocClick = () => closeContextMenu()
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') closeContextMenu()
    }
    // `setTimeout` so the click that *opened* the menu doesn't also
    // close it on the same frame.
    const t = setTimeout(() => {
      window.addEventListener('click', onDocClick)
      window.addEventListener('keydown', onKey)
    }, 0)
    return () => {
      clearTimeout(t)
      window.removeEventListener('click', onDocClick)
      window.removeEventListener('keydown', onKey)
    }
  })

  /** Toggle a single envelope's read state from the context menu.
      Optimistic: flip the local row immediately so the bold styling
      updates without a round-trip, then call the backend. The
      backend in turn fires `unread-count-updated`, which the Sidebar
      listener uses to refresh the per-folder badge. */
  // ── Quick-action handlers (#98) ───────────────────────────────
  // Inline icon buttons on each mail-list row — Delete + Mark
  // read/unread + Move to folder — so the user can triage a stack
  // of mail without ever opening it.  All three follow the same
  // optimistic shape: the row visibly disappears / changes state
  // instantly, the backend call follows, errors get surfaced into
  // the existing error banner.
  //
  // Click handlers MUST `stopPropagation` so the row-level click /
  // dblclick / dragstart never fires alongside the action.

  function deleteAll(group: EmailEnvelope[]) {
    if (group.length === 0 || !confirmDelete(group.length)) return
    const mails = group.map(refOf)
    multiSelected = new Set()
    onremove(
      mails,
      m.undo_deleted({ count: mails.length }),
      // One after the other: there is no batched command for deleting, and
      // several IMAP sessions at once can be refused.
      async () => {
        for (const mail of mails) await api.mail.deleteMessage(mail)
      },
      m.mail_delete_failed(),
    )
  }

  function archiveAll(group: EmailEnvelope[]) {
    if (group.length === 0) return
    const mails = group.map(refOf)
    multiSelected = new Set()
    onremove(
      mails,
      m.undo_archived({ count: mails.length }),
      async () => {
        for (const g of groupByFolder(mails)) {
          await api.mail.archiveMessages({ accountId: g.accountId, folder: g.folder, uids: g.uids })
        }
      },
      m.mail_view_archive_failed(),
    )
  }

  /** Restore a trashed row back to the Inbox (#504).  Move-shaped,
      so it gets the same scoping as "Move to folder": multi-select group
      + whole-thread expansion when the target is a thread head.
      `moveGroupToFolder` supplies the optimistic removal, rollback
      on failure, and per-account batching — important in the
      unified Trash where each row's source folder differs.  The
      literal `INBOX` is canonical across IMAP servers (see
      `unifiedFolders.ts`), so it's the right destination for every
      account without a folder lookup.  We don't track which folder
      a message was deleted *from*, so Inbox is the honest,
      predictable target rather than a guessed "original" folder. */
  function quickRestore(env: EmailEnvelope) {
    void moveGroupToFolder(affectedEnvelopes(env, { expandThread: true }), 'INBOX')
  }

  async function toggleEnvelopeRead(env: EmailEnvelope) {
    const next = !env.is_read
    env.is_read = next
    closeContextMenu()
    try {
      await api.mail.setMessageRead({
        ...refOf(env),
        read: next,
      })
    } catch (e) {
      console.warn('set_message_read failed:', e)
      env.is_read = !next
    }
  }

  // ── Flag / pin / priority (#414) ──────────────────────────────
  // Same optimistic shape as toggleEnvelopeRead: mutate the row
  // in place (the `$state` proxy re-derives `threadView`, so a
  // pin toggle re-sorts the visible list immediately), then let
  // the backend call catch up; revert on failure.

  /** The priority the badge should show: the user's override wins
   *  over the sender-declared header value; `'normal'` (explicit
   *  or implied by absence) renders no badge. */
  function effectivePriority(env: EmailEnvelope): 'high' | 'low' | null {
    const p = env.priority_override ?? env.priority
    return p === 'high' || p === 'low' ? p : null
  }

  async function toggleEnvelopeFlagged(env: EmailEnvelope) {
    const next = !env.is_starred
    env.is_starred = next
    closeContextMenu()
    try {
      await api.mail.setMessageFlagged({
        ...refOf(env),
        flagged: next,
      })
    } catch (e) {
      console.warn('set_message_flagged failed:', e)
      env.is_starred = !next
    }
  }

  async function toggleEnvelopePinned(env: EmailEnvelope) {
    const next = !env.is_pinned
    env.is_pinned = next
    closeContextMenu()
    try {
      await api.mail.setMessagePinned({
        ...refOf(env),
        pinned: next,
      })
    } catch (e) {
      console.warn('set_message_pinned failed:', e)
      env.is_pinned = !next
    }
  }

  async function setEnvelopePriority(
    env: EmailEnvelope,
    priority: 'high' | 'normal' | 'low',
  ) {
    const prev = env.priority_override
    env.priority_override = priority
    closeContextMenu()
    try {
      await api.mail.setMessagePriority({
        ...refOf(env),
        priority,
      })
    } catch (e) {
      console.warn('set_message_priority failed:', e)
      env.priority_override = prev
    }
  }

  // ── Message reminders (#415) ───────────────────────────────────

  async function remind(rows: EmailEnvelope[], when: number | null): Promise<boolean> {
    const { saved, problem } = await setReminders(rows, when)
    // Also takes away the message of a try that failed before.
    error = problem
    if (saved) onreminderchanged?.()
    return saved
  }

  function setEnvelopeReminder(env: EmailEnvelope, when: number | null) {
    closeContextMenu()
    return remind([env], when)
  }

  /** The button in the bar of the selection, while its picker is open. */
  let bulkReminder = $state<HTMLElement | null>(null)
  const bulkReminders = $derived(reminderState(selectedEnvelopes))
  $effect(() => {
    if (selectedEnvelopes.length === 0) bulkReminder = null
  })
  async function remindSelected(when: number | null) {
    const rows = selectedEnvelopes
    bulkReminder = null
    clearSelection()
    // Another try takes the same mails again.
    if (!(await remind(rows, when)) && multiSelected.size === 0) multiSelected = new Set(rows.map(envKey))
  }

  /** Encryption and signature (#57, #644) as one mark.  Not checked yet
   *  and an unknown signer stay neutral. */
  function protectionMark(
    env: EmailEnvelope,
  ): { icon: IconName; title: string; tone: string } | null {
    if (env.protection === 'encrypted' || env.protection === 'signed-and-encrypted') {
      return { icon: 'encrypted', title: m.maillist_badge_pgp_title(), tone: '' }
    }
    if (env.protection !== 'signed') return null
    switch (env.signature_status) {
      case 'valid':
        return { icon: 'verified', title: m.maillist_badge_verified_title(), tone: 'text-ok' }
      case 'invalid':
        return { icon: 'warning', title: m.mail_view_chip_signed_invalid(), tone: 'text-err' }
      case 'signer-mismatch':
        return { icon: 'warning', title: m.mail_view_chip_signed_mismatch(), tone: 'text-err' }
      case 'revoked-key':
        return { icon: 'warning', title: m.mail_view_chip_signed_revoked(), tone: 'text-err' }
      case 'valid-expired-cert':
        return { icon: 'signed', title: m.mail_view_chip_signed_expired(), tone: 'text-warn' }
      case 'valid-untrusted-issuer':
        return { icon: 'signed', title: m.mail_view_chip_signed_untrusted(), tone: 'text-warn' }
      default:
        return { icon: 'signed', title: m.maillist_badge_signed_title(), tone: '' }
    }
  }

  // ── Header ──────────────────────────────────────────────────
  /** Unread mail in the whole folder, not only in the loaded part. */
  let folderUnread = $state(0)
  async function readFolderUnread() {
    try {
      if (unified) {
        folderUnread = folder === 'INBOX' ? await api.mail.getTotalUnread() : 0
        return
      }
      const [id, name] = [accountId, folder]
      const found = (await api.mail.getCachedFolders({ accountId: id })).find((f) => f.name === name)
      if (id === accountId && name === folder) folderUnread = found?.unread_count ?? 0
    } catch (e) {
      console.warn('reading the unread count of the folder failed', e)
    }
  }
  $effect(() => {
    void [accountId, folder, unified, refreshToken, resetToken]
    void readFolderUnread()
    const listening = api.onAppEvent('unread-count-updated', () => void readFolderUnread())
    return () => void listening.then((stop) => stop())
  })

  async function markAllRead() {
    const unread = envelopes.filter((e) => !e.is_read)
    for (const env of unread) env.is_read = true
    folderUnread = 0
    try {
      if (!unified) await api.mail.markFolderRead({ accountId, folder })
      else {
        while (unread.length > 0) {
          await api.mail.setMessageRead({ ...refOf(unread[0]), read: true })
          unread.shift()
        }
      }
    } catch (e) {
      error = formatError(e) || m.sidebar_mark_all_read_failed()
      for (const env of unread) env.is_read = false
      void readFolderUnread()
    }
  }
</script>

{#snippet bulkAction(icon: IconName, label: string, run: () => void, danger = false)}
  <button class={['uk-ib t', danger && 'd']} title={label} aria-label={label} onclick={run}>
    <Icon name={icon} size={16} />
  </button>
{/snippet}

<div class="uk-lh">
  <h2 class="uk-el max-w-[70%] flex-none" title={folder}>{folderRolesStore.nameOf(accountId, folder)}</h2>
  <span class="uk-grow uk-sm uk-m uk-el pt-[3px]">
    {folderUnread > 0 ? m.maillist_unread_count({ count: folderUnread }) : ''}
  </span>
  {#if onconversationview}
    <button
      class={['uk-ib t', conversationView && 'on']}
      aria-pressed={conversationView}
      title={m.maillist_group_threads()}
      aria-label={m.maillist_group_threads()}
      onclick={() => onconversationview(!conversationView)}
    >
      <Icon name="bullet-list" size={16} />
    </button>
  {/if}
  <button
    class="uk-ib t"
    title={m.maillist_mark_all_read()}
    aria-label={m.maillist_mark_all_read()}
    disabled={folderUnread === 0 && envelopes.every((e) => e.is_read)}
    onclick={() => void markAllRead()}
  >
    <Icon name="read" size={16} />
  </button>
</div>
<div class="uk-lf">
  <div class="uk-seg" role="group" aria-label={m.maillist_filter_label()}>
    {#each filters as f (f.value)}
      <button class={[filter === f.value && 'on']} aria-pressed={filter === f.value} onclick={() => setFilter(f.value)}>
        {f.label}
      </button>
    {/each}
  </div>
</div>

{#if error}
  <div class="uk-note err mx-3.5 mb-2" role="alert">
    <span class="uk-tx">{error}</span>
    <button class="uk-ib t" title={m.mail_view_error_dismiss()} aria-label={m.mail_view_error_dismiss()} onclick={() => (error = '')}>
      <Icon name="close" size={14} />
    </button>
  </div>
{/if}

<!-- Before the list, so that the Tab key doesn't have to pass every row. -->
<SelectionBar count={selectedEnvelopes.length} onclear={clearSelection}>
  {const allRead = $derived(selectedEnvelopes.every((e) => e.is_read))}
  {const count = $derived(selectedEnvelopes.length)}
  <!-- The same icons as on a single mail. -->
  {@render bulkAction(
    allRead ? 'unread' : 'read',
    allRead ? m.maillist_action_mark_group_unread({ count }) : m.maillist_action_mark_group_read({ count }),
    markSelected,
  )}
  {#if !archived}
    {@render bulkAction('archive', m.maillist_action_archive_group({ count }), () => archiveAll(selectedEnvelopes))}
  {/if}
  {@render bulkAction('move-to-folder', m.maillist_action_move_group({ count }), () => (movingGroup = selectedEnvelopes))}
  {#if !archived}
    <button
      class={['uk-ib t', bulkReminder && 'on']}
      title={m.maillist_action_remind_group({ count })}
      aria-label={m.maillist_action_remind_group({ count })}
      aria-haspopup="dialog"
      aria-expanded={!!bulkReminder}
      onclick={(e) => (bulkReminder = bulkReminder ? null : e.currentTarget)}
    >
      <Icon name="snooze" size={16} />
    </button>
  {/if}
  {@render bulkAction('trash', m.maillist_action_delete_group({ count }), () => deleteAll(selectedEnvelopes), true)}
</SelectionBar>
{#if bulkReminder}
  <DatePicker
    kind="datetime"
    anchor={bulkReminder}
    label={m.maillist_action_remind_group({ count: selectedEnvelopes.length })}
    suggestions={REMINDER_TIMES}
    confirm={m.mail_reminder_set_custom()}
    onchoose={(at) => void remindSelected(reminderMoment(at))}
    onclose={() => (bulkReminder = null)}
    note={bulkReminders.set ? remindersSet : undefined}
    action={bulkReminders.set ? removeReminders : undefined}
  />
{/if}
{#snippet remindersSet()}{bulkReminders.text}{/snippet}
{#snippet removeReminders()}
  <button type="button" class="uk-btn q sml px-2.5!" onclick={() => void remindSelected(null)}>
    {m.mail_reminder_remove_group({ count: bulkReminders.set })}
  </button>
{/snippet}

<div class="uk-scr uk-sel-room" bind:this={scrollContainer} onscroll={loadOlderIfNearBottom}>
  {#if loading}
    <p class="uk-empty">{m.shell_loading()}</p>
  {:else if envelopes.length === 0}
    <p class="uk-empty">{m.maillist_empty_in_folder({ folder: folderRolesStore.nameOf(accountId, folder) })}</p>
  {:else}
    {#each headedRows as row (`${row.env.account_id}:${row.env.folder}:${row.env.uid}:${row.isSibling ? 's' : 'h'}`)}
      {const env = $derived(row.env)}
      {const open = $derived(isSameMessage(selectedMail, refOf(env)))}
      {const multi = $derived(multiSelected.has(envKey(env)))}
      <!-- Sender (#305): the contact with this address if there is one,
           else what the mail says. -->
      {const from = $derived(parseFromHeader(env.from))}
      {const contact = $derived(from.email ? contactsStore.byEmail.get(from.email.toLowerCase()) : undefined)}
      {const name = $derived(contact?.display_name || senderLabel(from) || m.mail_unknown_sender())}
      {const priority = $derived(effectivePriority(env))}
      {const threadOpen = $derived(expandedThreads.has(row.threadKey))}
      {#if row.heading}
        <h3 class="uk-gh">{row.heading}</h3>
      {/if}
      <div class={['uk-mr', open && 'on', multi && 'chk', !env.is_read && 'un', row.isSibling && 'uk-sib']}>
        {#if !env.is_read}<span class="uk-ud" title={m.search_filter_unread()}></span>{/if}
        <!-- Not a <button>: some webviews (WebView2) don't start a drag on
             one, and rows are dragged to folders (#89). -->
        <div
          role="button"
          tabindex="0"
          class="uk-hit"
          aria-current={open}
          draggable="true"
          ondragstart={(e) => onMailDragStart(e, env)}
          onclick={(e) => onRowClick(e, env)}
          ondblclick={() => openMailInStandaloneWindow(env.account_id, env.folder, env.uid)}
          onkeydown={(e) => {
            if (e.target !== e.currentTarget) return
            if (e.key === 'Enter' || e.key === ' ') {
              e.preventDefault()
              onRowClick(e as unknown as MouseEvent, env)
            }
          }}
          oncontextmenu={(e) => openContextMenu(e, env)}
        >
          <span class="uk-nm uk-el" title={env.from}>{name}</span>
          <span class="uk-ti">{rowTime(new Date(env.date), new Date())}</span>
          <span class="uk-su uk-el">{env.subject || m.mail_no_subject()}</span>
          <span class="uk-fl">
            {#if !env.is_read}<span class="uk-vh">{m.search_filter_unread()}</span>{/if}
            {#if unified && env.account_id}
              <span class="uk-sm uk-el max-w-[90px]">{accountLabel(env.account_id)}</span>
            {/if}
            {#if priority === 'high'}
              <span class="text-err" title={m.mail_priority_high_badge()}><Icon name="important" size={14} /></span>
            {:else if priority === 'low'}
              <span title={m.mail_priority_low_badge()}><Icon name="caret-down" size={14} /></span>
            {/if}
            {#if answeredIconName(env)}
              <span title={answeredIconTitle(env)}><Icon name={answeredIconName(env)!} size={14} /></span>
            {/if}
            {#if env.reminder_at}
              <span title={m.mail_reminder_set_for({ time: formatReminderTime(env.reminder_at) })}>
                <Icon name="snooze" size={14} />
              </span>
            {/if}
            {#if protectionMark(env)}
              {const mark = $derived(protectionMark(env)!)}
              <span class={mark.tone} title={mark.title}><Icon name={mark.icon} size={14} /></span>
            {/if}
            {#if env.has_attachments}
              <span title={m.search_filter_attachment()}><Icon name="attachment" size={14} /></span>
            {/if}
            {#if env.is_starred}
              <span class="text-accent-text" title={m.mail_flagged_title()}><Icon name="flag" size={14} /></span>
            {/if}
            {#if row.siblingCount > 0 && prefetchSettled}
              <button
                class="uk-thread"
                aria-expanded={threadOpen}
                title={threadOpen ? m.maillist_thread_collapse() : m.maillist_thread_expand()}
                onclick={(e) => {
                  e.stopPropagation()
                  toggleThread(row.threadKey)
                }}
                ondblclick={(e) => e.stopPropagation()}
              >
                {row.siblingCount + 1}
                <Icon name="caret-down" size={12} class={threadOpen ? 'rotate-180' : ''} />
              </button>
            {/if}
          </span>
        </div>
        <button
          class="uk-pick"
          role="checkbox"
          aria-checked={multi}
          aria-label={m.maillist_select({ name })}
          onclick={() => toggleSelected(env)}
        >
          <Avatar photo={contactPhotoSrc(contact)} displayName={name} size={row.isSibling ? 26 : 34} />
          <span class="uk-cb"><Icon name="check" size={14} /></span>
        </button>
        <!-- Shown while the pointer is over the row (#98).  Everything else
             is in the menu, which a right-click opens too. -->
        <div class="uk-qa">
          <button
            class="uk-ib t"
            title={env.is_read ? m.maillist_action_mark_unread() : m.maillist_action_mark_read()}
            aria-label={env.is_read ? m.maillist_action_mark_unread() : m.maillist_action_mark_read()}
            onclick={() => void toggleEnvelopeRead(env)}
          >
            <Icon name={env.is_read ? 'unread' : 'read'} size={16} />
          </button>
          {#if isTrashFolder}
            <!-- Restore from trash (#504) -->
            <button
              class="uk-ib t"
              title={m.maillist_action_restore()}
              aria-label={m.maillist_action_restore()}
              onclick={() => quickRestore(env)}
            >
              <Icon name="undo" size={16} />
            </button>
          {:else if !archived}
            <button
              class="uk-ib t"
              title={m.maillist_action_archive()}
              aria-label={m.maillist_action_archive()}
              onclick={() => archiveAll(affectedEnvelopes(env, { expandThread: true }))}
            >
              <Icon name="archive" size={16} />
            </button>
          {/if}
          <button
            class="uk-ib t d"
            title={m.maillist_action_delete()}
            aria-label={m.maillist_action_delete()}
            onclick={() => deleteAll([env])}
          >
            <Icon name="trash" size={16} />
          </button>
          <button
            class="uk-ib t"
            title={m.maillist_more()}
            aria-label={m.maillist_more()}
            aria-haspopup="menu"
            onclick={(e) => {
              const box = anchorRect(e.currentTarget)
              openMenuFor(env, { x: box.left, y: box.bottom + 4 })
            }}
          >
            <Icon name="more" size={16} />
          </button>
        </div>
      </div>
    {:else}
      <p class="uk-empty">{m.maillist_filter_none()}</p>
    {/each}

    {#if filter === 'attachment'}
      <p class="uk-sm uk-m px-6 py-4 text-center text-pretty">{m.maillist_filter_attachment_hint()}</p>
    {/if}
    <!-- Where the endless scrolling (#194) stands -->
    {#if loadingOlder}
      <p class="uk-sm uk-m flex items-center justify-center gap-2 p-[18px]">
        <Icon name="loading" size={14} />
        {m.maillist_loading_older()}
      </p>
    {:else if olderFailed}
      <p class="uk-sm uk-m p-[18px] text-center">
        {m.maillist_load_older_failed()}
        <button class="uk-lnk" onclick={() => void loadOlder()}>{m.maillist_load_older_retry()}</button>
      </p>
    {:else if filterPaused && !olderExhausted}
      <p class="p-[18px] text-center">
        <button class="uk-btn sml" onclick={searchFurther}>{m.maillist_filter_older()}</button>
      </p>
    {:else if olderExhausted}
      <p class="uk-sm uk-m p-[18px] text-center">{m.maillist_end_of_folder()}</p>
    {/if}
  {/if}
</div>

{#if contextMenu}
  <!-- Two affordance scopes per right-click row (#289 follow-up):
       • `ctxGroup` — multi-select expansion only.  Drives read /
         unread (per-row toggle that converges on the right-clicked
         row's state) and Delete (which stays per-row by user
         preference — a stray whole-thread delete is hard to undo).
       • `ctxGroupForMove` — also expands a thread head to its
         full member list.  Drives "Move to folder…" so the user
         can sweep an entire conversation into another folder by
         right-clicking the head row.
       The two coexist because move is the only action where
       whole-thread expansion is the natural expectation. -->
  {const ctxGroup = $derived(affectedEnvelopes(contextMenu.env))}
  {const ctxGroupForMove = $derived(affectedEnvelopes(contextMenu.env, {
    expandThread: true,
  }))}
  {const groupSize = $derived(ctxGroup.length)}
  {const moveGroupSize = $derived(ctxGroupForMove.length)}
  <!-- Right-click menu. Stop propagation so a click *inside* the menu
       doesn't reach the window-level dismiss listener and close it
       before the action handler runs. `role="menu"` keeps screen
       readers oriented. -->
  <div
    class="uk-menu fixed! w-[300px]"
    style="top: {contextMenu.y}px; left: {contextMenu.x}px;"
    {@attach keepOnScreen}
    role="menu"
    tabindex="-1"
    onclick={(e) => e.stopPropagation()}
    onkeydown={(e) => e.key === 'Escape' && closeContextMenu()}
    oncontextmenu={(e) => e.preventDefault()}
  >
    <button
      type="button"
      class="uk-mi"
      onclick={() => {
        if (!contextMenu) return
        // For a single-row context menu just flip the row's read
        // flag.  For a multi-row group flip every row to the
        // *opposite* of the right-clicked row's current state, so
        // a mixed group converges to one consistent state in one
        // click (the standard mail-client behaviour).
        if (groupSize > 1) {
          const target = !contextMenu.env.is_read
          for (const env of ctxGroup) {
            if (env.is_read !== target) void toggleEnvelopeRead(env)
          }
          multiSelected = new Set()
          closeContextMenu()
        } else {
          void toggleEnvelopeRead(contextMenu.env)
        }
      }}
    >
      <Icon name={contextMenu.env.is_read ? 'unread' : 'read'} size={18} />
      <span>
        {#if groupSize > 1}
          {contextMenu.env.is_read
            ? m.maillist_action_mark_group_unread({ count: groupSize })
            : m.maillist_action_mark_group_read({ count: groupSize })}
        {:else}
          {contextMenu.env.is_read ? m.maillist_action_mark_unread() : m.maillist_action_mark_read()}
        {/if}
      </span>
    </button>
    <!-- Flag + pin toggles (#414).  Deliberately single-row (they
         act on the right-clicked row, not the multi-select group) —
         both states are per-message judgements, unlike the bulk
         read/delete triage gestures above. -->
    <button
      type="button"
      class="uk-mi"
      onclick={() => {
        if (!contextMenu) return
        void toggleEnvelopeFlagged(contextMenu.env)
      }}
    >
      <Icon name="flag" size={18} />
      <span>{contextMenu.env.is_starred ? m.mail_action_unflag() : m.mail_action_flag()}</span>
    </button>
    <button
      type="button"
      class="uk-mi"
      onclick={() => {
        if (!contextMenu) return
        void toggleEnvelopePinned(contextMenu.env)
      }}
    >
      <Icon name="pin" size={18} />
      <span>{contextMenu.env.is_pinned ? m.mail_action_unpin() : m.mail_action_pin()}</span>
    </button>
    <button
      type="button"
      class="uk-mi"
      onclick={() => {
        if (!contextMenu) return
        movingGroup = ctxGroupForMove
        closeContextMenu()
      }}
    >
      <Icon name="move-to-folder" size={18} />
      <span>
        {#if moveGroupSize > 1}
          {m.maillist_action_move_group({ count: moveGroupSize })}
        {:else}
          {m.maillist_action_move()}
        {/if}
      </span>
    </button>
    {#if !archived && !isTrashFolder}
      <button
        type="button"
        class="uk-mi"
        onclick={() => {
          archiveAll(ctxGroupForMove)
          closeContextMenu()
        }}
      >
        <Icon name="archive" size={18} />
        <span>
          {moveGroupSize > 1
            ? m.maillist_action_archive_group({ count: moveGroupSize })
            : m.maillist_action_archive()}
        </span>
      </button>
    {/if}
    {#if isTrashFolder}
      <!-- Restore from trash (#504).  Move-shaped, so it scopes to
           `ctxGroupForMove` — right-clicking a thread head restores
           the whole conversation, matching "Move to folder…" one
           entry up. -->
      <button
        type="button"
        class="uk-mi"
        onclick={() => {
          if (!contextMenu) return
          void moveGroupToFolder(ctxGroupForMove, 'INBOX')
          closeContextMenu()
        }}
      >
        <Icon name="undo" size={18} />
        <span>
          {#if moveGroupSize > 1}
            {m.maillist_action_restore_group({ count: moveGroupSize })}
          {:else}
            {m.maillist_action_restore()}
          {/if}
        </span>
      </button>
    {/if}
    <div class="uk-ms"></div>
    <!-- Priority picker (#414): a label row plus three inline
         choice buttons rather than a nested submenu — compact and
         one click, matching the menu's flat structure.  The active
         value highlights; picking one stores it as the user's
         override (including "Normal", which is how a sender's
         "high" gets downgraded). -->
    <div class="uk-mi hover:bg-transparent!">
      <Icon name="important" size={18} />
      <span class="uk-grow">{m.mail_priority_label()}</span>
      <span class="uk-seg -mr-1.5" role="group" aria-label={m.mail_priority_label()}>
        {#each [
          { value: 'low' as const, label: m.mail_priority_low() },
          { value: 'normal' as const, label: m.mail_priority_normal() },
          { value: 'high' as const, label: m.mail_priority_high() },
        ] as opt (opt.value)}
          {const active = $derived((effectivePriority(contextMenu.env) ?? 'normal') === opt.value)}
          <button
            class={['px-2!', active && 'on']}
            aria-pressed={active}
            onclick={() => contextMenu && void setEnvelopePriority(contextMenu.env, opt.value)}
          >
            {opt.label}
          </button>
        {/each}
      </span>
    </div>
    {#if !archived}
    <div class="uk-ms"></div>
    <!-- Reminder (#415) -->
    <!-- A half-typed time of one mail must not go to the next. -->
    {#key contextMenu}
      <ReminderField
        current={contextMenu.env.reminder_at ?? null}
        onset={(when) => contextMenu && void setEnvelopeReminder(contextMenu.env, when)}
      />
    {/key}
    {/if}
    <div class="uk-ms"></div>
    <button
      type="button"
      class="uk-mi d"
      onclick={() => {
        if (!contextMenu) return
        deleteAll(ctxGroup)
        closeContextMenu()
      }}
    >
      <Icon name="delete" size={18} />
      <span>
        {#if groupSize > 1}
          {m.maillist_action_delete_group({ count: groupSize })}
        {:else}
          {m.maillist_action_delete()}
        {/if}
      </span>
    </button>
  </div>
{/if}

{#if movingGroup && movingGroup.length > 0}
  {const head = $derived(movingGroup[0]!)}
  <MoveFolderPicker
    accountId={unified && head.account_id ? head.account_id : accountId}
    currentFolder={head.folder || folder}
    accounts={accounts}
    onpicked={(name) => {
      const group = movingGroup
      if (group) void moveGroupToFolder(group, name)
    }}
    onclose={() => (movingGroup = null)}
  />
{/if}
