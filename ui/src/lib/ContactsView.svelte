<script lang="ts">
  /**
   * ContactsView — list / edit / add / delete Nextcloud contacts.
   *
   * Reads from the local cache (`get_contacts`) so the list paints
   * instantly, then kicks off a fresh `sync_nextcloud_contacts` in the
   * background. Any edit the user makes writes through to both the
   * server (PUT / DELETE) and the cache, so we don't have to wait for
   * the next sync to see our own changes.
   */

  import * as api from './api'
  import type { ImportContactsReport } from './api/types'
  import { anchorRect, clampToViewport, cursorAnchor, keepOnScreen } from './coords'
  import { formatError } from './errors'
  import { formatAddress } from './fromHeader'
  import { m } from '../paraglide/messages'
  import { getLocale } from '../paraglide/runtime'
  import Avatar from './Avatar.svelte'
  import EmojiPicker from './EmojiPicker.svelte'
  import FileImportDialog from './FileImportDialog.svelte'
  import Icon, { type IconName } from './Icon.svelte'
  import SearchInput from './SearchInput.svelte'
  import Select from './Select.svelte'
  import DateField from './DateField.svelte'
  import AddressSuggestField from './AddressSuggestField.svelte'
  import { contactsStore, contactPhotoSrc } from './contactsStore.svelte'
  import { closeOnEscape } from './dialogs'
  import { resizableSidebar } from './resizableSidebar'

  // ── Types (mirror the Rust models) ──────────────────────────
  interface NextcloudAccount {
    id: string
    server_url: string
    username: string
    display_name?: string | null
  }
  interface ContactAddress {
    kind: string
    street: string
    locality: string
    region: string
    postal_code: string
    country: string
  }
  interface ContactPhone {
    /** "home" / "work" / "cell" / "fax" / "other" — pulled from the
        vCard `TEL;TYPE=…` parameter. */
    kind: string
    value: string
  }
  interface ContactEmail {
    /** "home" / "work" / "other" — pulled from the vCard
        `EMAIL;TYPE=…` parameter. */
    kind: string
    value: string
  }
  /** Mirrors `unkai_core::models::StructuredName`. */
  interface StructuredName {
    family: string
    given: string
    additional: string
    prefix: string
    suffix: string
  }
  /** Mirrors `unkai_core::models::ContactImpp`. */
  interface ContactImpp143 {
    kind: string
    value: string
  }
  interface Contact {
    id: string
    nextcloud_account_id: string
    display_name: string
    email: ContactEmail[]
    phone: ContactPhone[]
    organization: string | null
    photo_mime: string | null
    photo_data: number[] | null
    title?: string | null
    birthday?: string | null
    note?: string | null
    addresses?: ContactAddress[]
    urls?: string[]
    /** vCard CATEGORIES — the Contact Groups the contact
     *  belongs to.  Mutated by drag-drop onto a Contact Group
     *  row in the sidebar; sync goes back to NC via
     *  `add_contact_to_category`. */
    categories?: string[]
    /** CardDAV addressbook path the contact lives in. */
    addressbook?: string
    // ── #143 vCard 4 fields ────────────────────────────────
    structured_name?: StructuredName
    nickname?: string | null
    anniversary?: string | null
    gender?: string | null
    impp?: ContactImpp143[]
    role?: string | null
    languages?: string[]
    geo?: string | null
    timezone?: string | null
    /** PGP / X.509 keys (round-tripped today; no form UI yet). */
    keys?: string[]
  }
  interface ContactInput {
    display_name: string
    emails: ContactEmail[]
    phones: ContactPhone[]
    organization: string | null
    photo_mime: string | null
    photo_data: number[] | null
    /** Optional extended fields. The Rust side merges them over the
        cached vCard so omitting a field preserves whatever was on
        the server, instead of clearing it. */
    title?: string | null
    birthday?: string | null
    note?: string | null
    addresses?: ContactAddress[]
    urls?: string[]
    // ── #143 vCard 4 fields ────────────────────────────────
    structured_name?: StructuredName
    nickname?: string | null
    anniversary?: string | null
    gender?: string | null
    impp?: ContactImpp143[]
    role?: string | null
    languages?: string[]
    geo?: string | null
    timezone?: string | null
    categories?: string[]
    /** #57 — armored OpenPGP `KEY:` values to round-trip through
     *  the vCard.  Optional so callers that don't include the
     *  field leave existing keys intact via the backend's
     *  merge-over-cached-vCard semantics. */
    keys?: string[]
  }
  interface AddressbookSummary {
    path: string
    name: string
    display_name: string | null
  }

  interface Props {
    /** Open Compose with these recipients. */
    onmail: (to: string) => void
    /** Open the event editor with this person invited. */
    onmeet: (person: string) => void
  }
  let { onmail, onmeet }: Props = $props()

  // ── State ───────────────────────────────────────────────────
  let accounts = $state<NextcloudAccount[]>([])
  // Contact list lives on the shared `contactsStore` (`./contactsStore.svelte`)
  // so MailList rows (#305) can resolve sender → contact without
  // having to mount ContactsView first.  Reads still use the same
  // `contactsStore.list` shape that this view's local state used to
  // expose.
  const contacts = $derived(contactsStore.list)
  let loading = $state(true)
  let syncing = $state(false)
  let error = $state('')

  // Currently selected contact in the list. `null` = nothing selected.
  // `'new'` is a sentinel meaning "showing the create form" — easier
  // than a separate boolean since the editor pane is one component.
  let selectedId = $state<string | 'new' | null>(null)

  // Form state — bound to inputs. When `selectedId` changes we
  // copy the matching contact's fields into these so edits don't
  // mutate the cached row until the user saves.
  let formName = $state('')
  // ── #143: extended vCard 4 fields ────────────────────────────
  // `display_name` (formerly the only name field) is auto-derived
  // from the structured-name parts at save time when the user
  // fills those in but leaves `formName` blank.  When both are
  // filled, the explicit `formName` wins so users can override
  // the derivation (e.g. "Jane S." instead of "Jane Smith").
  let formFamily = $state('')
  let formGiven = $state('')
  let formAdditional = $state('')
  let formPrefix = $state('')
  let formSuffix = $state('')
  let formNickname = $state('')
  let formAnniversary = $state('')
  let formGender = $state('')
  let formRole = $state('')
  let formTimezone = $state('')
  /** IMPP rows — same shape as phone / email but with a wider
   *  kind set (matrix / xmpp / telegram / signal / skype / whatsapp
   *  / other) so the user can group platform-by-platform. */
  interface ContactImpp {
    kind: string
    value: string
  }
  let formImpp = $state<ContactImpp[]>([])
  /** Languages typed as a chip list, comma- or newline-separated
   *  on input.  Kept as a Vec on the wire (RFC 6350 LANG is one
   *  property per language). */
  let formLanguages = $state<string[]>([])
  let formLanguageDraft = $state('')
  /** Categories chip list — same UX as languages. */
  let formCategories = $state<string[]>([])
  let formCategoryDraft = $state('')
  /** MIME of a freshly-uploaded photo.  Pairs with
   *  `selectedPhotoBytes`; we keep them as separate cells so the
   *  upload pipeline can update them in lockstep without having
   *  to round-trip through the cached contact. */
  let formPhotoMime = $state<string | null>(null)
  // Same per-row treatment as phones — each email carries a kind
  // picker (Home / Work / Other) so the vCard `EMAIL;TYPE=…`
  // round-trips and Nextcloud Contacts groups identically.
  let formEmails = $state<ContactEmail[]>([])
  // Phones are now per-row records so each carries a kind picker
  // ("home" / "work" / "mobile" / "fax" / "other"), matching what
  // Nextcloud Contacts shows.
  let formPhones = $state<ContactPhone[]>([])
  let formOrg = $state('')
  let formTitle = $state('')
  let formBirthday = $state('')
  let formNote = $state('')
  /** OpenPGP keys (#57).  One row per `KEY:` value on the
   *  vCard — armored ASCII pasted by the user.  Same shape as
   *  `formWebsites` so the add / remove / save patterns can be
   *  reused.  Wrapped in an object because Svelte's `bind:value`
   *  on a primitive `string` in an array can't write back through
   *  `bind:` without a wrapping shape. */
  let formKeys = $state<{ value: string }[]>([])

  /** Websites — one row per URL, mirroring the phone / email
   *  per-row pattern so the user can add and remove entries
   *  without juggling a multi-line textarea. */
  let formWebsites = $state<{ value: string }[]>([])
  // Addresses are an array of records, edited in place. We model a
  // single concatenated free-text field per address keeping
  // street/locality/region/postal/country on separate lines so the
  // form stays readable without exploding into one input per slot.
  let formAddresses = $state<ContactAddress[]>([])
  let formAccountId = $state('')       // only used for create
  let formAddressbookUrl = $state('')  // only used for create
  let formAddressbookName = $state('') // only used for create

  /** Tracks the privacy toggle for online address suggestions
   *  (#259, sharing the gate with #280's location autocomplete).
   *  Off by default; flipping it on in General Settings opts the
   *  user into Nominatim queries.  `AddressSuggestField` honours
   *  this flag so a contact form opened with the toggle off
   *  stays a plain set of inputs that never touch the network. */
  let geocodingEnabled = $state(false)
  $effect(() => {
    void api.settings.getAppSettings()
      .then((s) => {
        geocodingEnabled = s.location_geocoding_enabled === true
      })
      .catch(() => {
        geocodingEnabled = false
      })
  })
  // Photo bytes for the selected contact, lazy-loaded via
  // `get_contact_photo`. Only fetched so we can round-trip them
  // through `update_contact` — display uses the `contact-photo://`
  // URI scheme, which streams bytes straight to `<img>` without
  // touching JSON IPC. Without this round-trip the vCard rebuild
  // on save would drop the avatar.
  let selectedPhotoBytes = $state<number[] | null>(null)
  /** True after the user clicks "Remove photo" — needed because a
   *  null photo payload means "no change" to the backend merge (so
   *  a save racing the lazy byte load can't wipe the avatar), so
   *  removal has to be signalled explicitly: buildInput sends
   *  `photo_mime: ''` (the empty-string-clears contract, #522). */
  let photoRemoved = $state(false)
  let saving = $state(false)
  let formError = $state('')
  let deleteConfirm = $state(false)
  /** #143 follow-up: tri-state mode for the right pane.
   *
   *   - `selectedId === null`              → empty state
   *   - `selectedId === 'new'`             → creation form
   *   - `selectedId` set + `editing=false` → read-only view
   *   - `selectedId` set + `editing=true`  → edit form
   *
   *  The flag is reset to `false` whenever the user picks a
   *  different contact so navigation always lands in the
   *  read-only view first; the Edit button toggles it back on.
   */
  let editing = $state(false)

  // Cache per-account addressbooks so switching the "save to" account
  // in the new-contact form doesn't re-hit the server.
  let addressbooksByAccount = $state<Record<string, AddressbookSummary[]>>({})

  // ── Import from file (#484) ──────────────────────────────────
  // Modal state: target account + addressbook + the picked file's
  // absolute path (the dialog hands us a path; the Rust command does
  // the file IO, same split as the theme / settings-bundle imports).
  let importForm = $state<{
    accountId: string
    addressbookUrl: string
    addressbookName: string
    path: string
  } | null>(null)
  let importBusy = $state(false)
  let importError = $state('')
  let importReport = $state<ImportContactsReport | null>(null)

  // ── Categories + mailing lists (#133 redesign) ───────────────
  interface ContactCategoryView {
    name: string
    memberCount: number
    useAsMailingList: boolean
  }
  interface MailingListView {
    id: string
    source: 'category' | 'team' | 'manual'
    name: string
    members: { displayName: string; email: string }[]
    hiddenFromAutocomplete: boolean
    emoji: string | null
  }
  type ContactsTab = 'contacts' | 'lists'
  let activeTab = $state<ContactsTab>('contacts')
  /** Distinct addressbook paths across the cached contacts —
   *  populated lazily once `accounts` resolves so the sidebar
   *  can render one row per CardDAV collection.  Each row is
   *  `{ ncId, path, name, displayName? }`. */
  let allAddressbooks = $state<
    { ncId: string; path: string; name: string; displayName: string | null }[]
  >([])
  let categories = $state<ContactCategoryView[]>([])
  let mailingLists = $state<MailingListView[]>([])
  /** Currently-active sidebar selection on the Contacts tab.
   *  Strings: `'all'` | `'addressbook:<account>::<name>'` | `'category:<name>'`. */
  let selectedScope = $state<string>('all')
  /** `name` is the last part of the address book's URL.  Two accounts
   *  often have a book of the same name. */
  function bookScope(ncId: string, name: string): string {
    return `addressbook:${ncId}::${name}`
  }

  /** Drag state for the drop-a-contact-on-a-Contact Group
   *  flow.  Carries the *app-side* contact id (`nc::uid`)
   *  since the IPC takes the composite id, not the bare UID. */
  let draggedContactId = $state<string | null>(null)
  let dragHoverCategory = $state<string | null>(null)
  /** Everyone, or the people of one address book. */
  function selectScope(scope: string) {
    openMenuFor = null
    activeTab = 'contacts'
    selectedScope = scope
  }
  /** The people of a list, a group or a team. */
  function selectList(id: string) {
    openMenuFor = null
    if (selectedListId !== id) {
      pickerOpen = false
      memberQuery = ''
    }
    activeTab = 'lists'
    selectedListId = id
  }
  /** Selected mailing list on the Lists tab — the middle
   *  column shows its members. */
  let selectedListId = $state<string | null>(null)
  /** Member-search filter shown above the member list in the
   *  middle column when a list is selected. */
  let memberQuery = $state('')
  /** Open / closed state for the inline "+ Add Contact"
   *  picker — when on, the middle column flips from "show
   *  members" to "pick contacts to add". */
  let pickerOpen = $state(false)
  let pickerQuery = $state('')
  /** Which row's three-dot menu is open (Lists tab + Contacts
   *  tab Contact Groups).  String id keys keep the lookup
   *  cheap and let one popover replace another by simply
   *  reassigning. */
  let openMenuFor = $state<string | null>(null)
  /** Page-relative anchor for the open three-dot menu — set
   *  by the trigger's onclick.  `position: fixed` lets the
   *  menu escape the sidebar's `overflow-y-auto` clip; the
   *  alternative (absolute inside an overflow-clipped parent)
   *  cuts off menus that pop past the sidebar's edge. */
  let menuTop = $state(0)
  let menuLeft = $state(0)
  /** Inline rename state for a mailing-list row.  When set, the
   *  matching row's name span renders an `<input>` instead. */
  let renamingListId = $state<string | null>(null)
  let renameValue = $state('')
  /** Anchor + open state for the per-row emoji picker popover. */
  let emojiPickerFor = $state<string | null>(null)
  let emojiPickerTop = $state(0)
  let emojiPickerLeft = $state(0)
  $effect(() => {
    if (!emojiPickerFor) return
    const onDoc = () => (emojiPickerFor = null)
    const handle = setTimeout(() => document.addEventListener('mousedown', onDoc), 0)
    return () => {
      clearTimeout(handle)
      document.removeEventListener('mousedown', onDoc)
    }
  })
  // Close any open three-dot menu when the user clicks
  // anywhere outside one — same idiom we use elsewhere for
  // popover dismissal.  The menu's own `onclick` calls
  // `e.stopPropagation()` so item picks don't immediately
  // close before their handler fires.
  $effect(() => {
    if (!openMenuFor) return
    const onDoc = () => (openMenuFor = null)
    document.addEventListener('mousedown', onDoc)
    return () => document.removeEventListener('mousedown', onDoc)
  })
  /** Mailing-list rows partitioned by source so each section
   *  can render its own header.  No search filter here — the
   *  Lists tab's search box was moved to the right pane (it
   *  filters members of the selected list, not lists
   *  themselves), so this derived just splits by source. */
  const filteredMailingLists = $derived({
    manual: mailingLists.filter((m) => m.source === 'manual'),
    category: mailingLists.filter((m) => m.source === 'category'),
    team: mailingLists.filter((m) => m.source === 'team'),
  })
  const selectedList = $derived(
    selectedListId ? mailingLists.find((m) => m.id === selectedListId) ?? null : null,
  )

  async function loadSidebarData() {
    // Addressbooks: list per NC account, dedupe by composite
    // (ncId, path).  We don't show empty addressbooks the user
    // hasn't synced yet — the contacts list is the source of
    // truth.
    try {
      const seen = new Set<string>()
      const rows: typeof allAddressbooks = []
      for (const a of accounts) {
        try {
          const books = await api.contacts.listNextcloudAddressbooks({ ncId: a.id })
          for (const b of books) {
            const k = `${a.id}::${b.path}`
            if (seen.has(k)) continue
            seen.add(k)
            rows.push({
              ncId: a.id,
              path: b.path,
              name: b.name,
              displayName: b.display_name,
            })
          }
        } catch (e) {
          console.warn('list_nextcloud_addressbooks failed for', a.id, e)
        }
      }
      allAddressbooks = rows
    } catch (e) {
      console.warn('addressbooks load failed', e)
    }
    try {
      categories = await api.contacts.listContactCategories()
    } catch (e) {
      console.warn('list_contact_categories failed', e)
    }
    try {
      mailingLists = await api.contacts.listMailingLists()
    } catch (e) {
      console.warn('list_mailing_lists failed', e)
    }
  }

  // ── Contact Group (CATEGORIES) CRUD ────────────────────────
  let groupForm = $state<{ name: string; query: string; picked: string[] } | null>(null)
  async function createCategory() {
    const name = groupForm?.name.trim()
    if (!groupForm || !name) return
    saving = true
    try {
      for (const id of groupForm.picked) {
        await api.contacts.addContactToCategory({ contactId: id, category: name })
      }
      groupForm = null
    } catch (e) {
      formError = formatError(e) || m.contact_groups_add_failed()
    } finally {
      saving = false
      await reloadContacts()
      await loadSidebarData()
    }
    selectList(`cat:${name}`)
  }
  async function deleteCategory(name: string) {
    if (!confirm(m.contact_groups_delete_confirm({ name }))) return
    try {
      await api.contacts.deleteContactCategory({ name })
      await reloadContacts()
      if (selectedListId === `cat:${name}`) selectScope('all')
      mailingLists = mailingLists.filter((l) => l.id !== `cat:${name}`)
    } catch (e) {
      formError = formatError(e) || m.contact_groups_delete_failed()
    }
  }
  async function toggleCategoryAsList(name: string, currentlyOn: boolean) {
    try {
      await api.contacts.setCategoryUseAsMailingList({
        name,
        enabled: !currentlyOn,
      })
      categories = categories.map((c) =>
        c.name === name ? { ...c, useAsMailingList: !currentlyOn } : c,
      )
      // Optimistic local update — refetching list_mailing_lists
      // would round-trip OCS + Circles and stall the swatch.
      mailingLists = mailingLists.map((m) =>
        m.id === `cat:${name}` ? { ...m, hiddenFromAutocomplete: currentlyOn } : m,
      )
    } catch (e) {
      formError = formatError(e) || m.mailing_lists_hide_failed()
    }
  }
  async function addContactIdToCategory(contactId: string, name: string) {
    try {
      await api.contacts.addContactToCategory({ contactId, category: name })
      await reloadContacts()
    } catch (e) {
      formError = formatError(e) || m.contact_groups_add_failed()
    }
  }

  // ── Manual mailing list CRUD ──────────────────────────────
  let newListForm = $state<{ name: string; emoji: string | null } | null>(null)
  let newListBusy = $state(false)
  let newListError = $state('')

  function openNewMailingListForm() {
    newListForm = { name: '', emoji: null }
    newListError = ''
  }

  async function commitNewMailingList() {
    if (!newListForm) return
    const name = newListForm.name.trim()
    if (!name) return
    if (accounts.length === 0) {
      newListError = m.mailing_lists_new_no_account()
      return
    }
    newListBusy = true
    newListError = ''
    const ncId = accounts[0].id
    let books = addressbooksByAccount[ncId]
    if (!books) {
      try {
        books = await api.contacts.listNextcloudAddressbooks({ ncId })
        addressbooksByAccount[ncId] = books
      } catch (e) {
        newListError = formatError(e) || m.mailing_lists_addressbooks_failed()
        newListBusy = false
        return
      }
    }
    const book = books[0]
    if (!book) {
      newListError = m.mailing_lists_new_no_addressbook()
      newListBusy = false
      return
    }
    const chosenEmoji = newListForm.emoji
    try {
      const created = await api.contacts.createContactGroup({
        ncId,
        addressbookUrl: book.path,
        addressbookName: book.name,
        displayName: name,
        memberUids: [],
      })
      // Persist the chosen emoji against the unified
      // mailing-list id (`list:<vcardUid>`).  Best-effort:
      // failures here only mean the row falls back to its
      // source icon, not that the create itself failed.
      if (chosenEmoji && created?.id) {
        try {
          await api.contacts.setMailingListEmoji({
            id: `list:${created.id}`,
            emoji: chosenEmoji,
          })
        } catch (e) {
          console.warn('set_mailing_list_emoji failed', e)
        }
      }
      try {
        mailingLists = await api.contacts.listMailingLists()
      } catch (e) {
        console.warn('list_mailing_lists refresh failed', e)
      }
      newListForm = null
    } catch (e) {
      newListError = formatError(e) || m.mailing_lists_new_failed()
    } finally {
      newListBusy = false
    }
  }
  async function deleteManualMailingList(id: string, name: string) {
    if (!confirm(m.mailing_lists_delete_confirm({ name }))) return
    // Manual rows use `list:<vcard-uid>` ids; the underlying
    // group_id (composite contact id) is `nc::uid`.  Strip the
    // prefix to get back to the contact-handle id.
    const groupId = id.startsWith('list:') ? id.slice(5) : id
    try {
      await api.contacts.deleteContactGroup({ groupId })
      mailingLists = mailingLists.filter((m) => m.id !== id)
    } catch (e) {
      formError = formatError(e) || m.mailing_lists_delete_failed()
    }
  }
  /** Add a contact to the currently-selected mailing list.
   *  Manual lists go through `update_contact_group`; category
   *  lists go through `add_contact_to_category`.  Teams are
   *  read-only — the caller never reaches this for a team.
   *  Updates the UI optimistically so the row appears instantly;
   *  the CardDAV PUT happens in the background. */
  async function addContactToSelectedList(contactId: string) {
    if (!selectedList) return
    const ml = selectedList
    const target = contacts.find((c) => c.id === contactId)
    if (!target) return
    const memberView = {
      displayName: target.display_name,
      email: target.email[0]?.value ?? '',
    }
    if (ml.source === 'manual') {
      mailingLists = mailingLists.map((m) =>
        m.id === ml.id ? { ...m, members: [...m.members, memberView] } : m,
      )
      try {
        await changeMembers(ml, (group) => {
          if (group.nextcloudAccountId !== target.nextcloud_account_id) {
            throw new Error(m.mailing_lists_member_other_account())
          }
          return [...new Set([...group.memberUids, bareUidOfContact(target.id)])]
        })
      } catch (e) {
        // Roll back the optimistic add on failure.
        mailingLists = mailingLists.map((m) =>
          m.id === ml.id ? { ...m, members: m.members.filter((mm) => mm !== memberView) } : m,
        )
        formError = formatError(e) || m.mailing_lists_member_add_failed()
      }
    } else if (ml.source === 'category') {
      mailingLists = mailingLists.map((m) =>
        m.id === ml.id && memberView.email
          ? { ...m, members: [...m.members, memberView] }
          : m,
      )
      contactsStore.list = contacts.map((c) => {
        if (c.id !== contactId) return c
        const cats = c.categories ?? []
        return cats.includes(ml.name) ? c : { ...c, categories: [...cats, ml.name] }
      })
      try {
        await api.contacts.addContactToCategory({ contactId, category: ml.name })
      } catch (e) {
        await reloadContacts()
        formError = formatError(e) || m.contact_groups_add_failed()
      }
    }
  }

  /** Remove a member (by email) from the currently-selected
   *  mailing list.  Same source split as `addContactToSelectedList`. */
  async function removeContactFromSelectedList(email: string) {
    if (!selectedList) return
    const ml = selectedList
    const lower = email.toLowerCase()
    if (ml.source === 'manual') {
      const before = ml.members
      mailingLists = mailingLists.map((m) =>
        m.id === ml.id
          ? { ...m, members: m.members.filter((mm) => mm.email.toLowerCase() !== lower) }
          : m,
      )
      try {
        await changeMembers(ml, (group) => {
          const gone = new Set(
            group.members
              .filter((m) => m.email.toLowerCase() === lower)
              .map((m) => bareUidOfContact(m.id)),
          )
          return group.memberUids.filter((uid) => !gone.has(uid))
        })
      } catch (e) {
        mailingLists = mailingLists.map((m) =>
          m.id === ml.id ? { ...m, members: before } : m,
        )
        formError = formatError(e) || m.mailing_lists_member_remove_failed()
      }
    } else if (ml.source === 'category') {
      const target = contacts.find(
        (c) =>
          c.categories?.includes(ml.name) &&
          c.email.some((e) => e.value.toLowerCase() === lower),
      )
      if (!target) return
      mailingLists = mailingLists.map((m) =>
        m.id === ml.id
          ? { ...m, members: m.members.filter((mm) => mm.email.toLowerCase() !== lower) }
          : m,
      )
      contactsStore.list = contacts.map((c) =>
        c.id === target.id
          ? { ...c, categories: (c.categories ?? []).filter((cat) => cat !== ml.name) }
          : c,
      )
      try {
        await api.contacts.removeContactFromCategory({
          contactId: target.id,
          category: ml.name,
        })
      } catch (e) {
        await reloadContacts()
        formError = formatError(e) || m.contact_groups_remove_failed()
      }
    }
  }
  /** Change the members of a manual list.  It is the UIDs of the server
   *  that count: the list on screen has no members without an address. */
  async function changeMembers(
    ml: MailingListView,
    change: (group: ContactGroup) => string[],
  ): Promise<void> {
    const groupId = ml.id.replace(/^list:/, '')
    const groups: ContactGroup[] = await api.contacts.listContactGroups()
    const group = groups.find((g) => g.id === groupId)
    if (!group) throw new Error(m.mailing_lists_gone())
    await api.contacts.updateContactGroup({
      groupId,
      displayName: null,
      memberUids: change(group),
    })
  }
  interface ContactGroup {
    id: string
    nextcloudAccountId: string
    memberUids: string[]
    members: { id: string; email: string }[]
  }

  /** Bare vCard UID.  Contact ids look like `nc::uid`. */
  function bareUidOfContact(id: string): string {
    const at = id.indexOf('::')
    return at < 0 ? id : id.slice(at + 2)
  }

  async function toggleMailingListHidden(id: string, currently: boolean) {
    try {
      await api.contacts.setMailingListHidden({ id, hidden: !currently })
      mailingLists = mailingLists.map((m) =>
        m.id === id ? { ...m, hiddenFromAutocomplete: !currently } : m,
      )
    } catch (e) {
      formError = formatError(e) || m.mailing_lists_hide_failed()
    }
  }

  function startRenameMailingList(ml: MailingListView) {
    renamingListId = ml.id
    renameValue = ml.name
  }

  async function commitRenameMailingList(ml: MailingListView) {
    const next = renameValue.trim()
    renamingListId = null
    if (!next || next === ml.name) return
    try {
      await api.contacts.renameMailingList({ id: ml.id, newName: next })
      // Category renames change the row's id (cat:<old> →
      // cat:<new>); refetch picks up the new id while keeping
      // per-row settings in sync.  Manual lists keep their id.
      if (ml.source === 'category') {
        if (selectedListId === ml.id) selectedListId = `cat:${next}`
        mailingLists = await api.contacts.listMailingLists()
        await reloadContacts()
      } else {
        mailingLists = mailingLists.map((m) =>
          m.id === ml.id ? { ...m, name: next } : m,
        )
      }
    } catch (e) {
      formError = formatError(e) || m.mailing_lists_rename_failed()
    }
  }

  /** Swap the open three-dot menu for the emoji picker at the same
   *  fixed anchor — the menu is where the user's attention already
   *  is, and its coordinates are the only ones still valid once the
   *  menu unmounts. */
  function openEmojiPickerAtMenu(ml: MailingListView) {
    emojiPickerTop = menuTop
    emojiPickerLeft = menuLeft
    emojiPickerFor = ml.id
    openMenuFor = null
  }

  async function pickMailingListEmoji(ml: MailingListView, emoji: string | null) {
    emojiPickerFor = null
    try {
      await api.contacts.setMailingListEmoji({ id: ml.id, emoji })
      mailingLists = mailingLists.map((m) =>
        m.id === ml.id ? { ...m, emoji } : m,
      )
    } catch (e) {
      formError = formatError(e) || m.mailing_lists_emoji_failed()
    }
  }

  // Naive free-text filter over the loaded list. Server-side search
  // isn't needed at this scale (addressbooks are usually hundreds,
  // not thousands, of contacts).
  let query = $state('')
  const filteredContacts = $derived.by(() => {
    const q = query.trim().toLowerCase()
    let scope = contacts
    if (selectedScope.startsWith('addressbook:')) {
      scope = contacts.filter(
        (c) => bookScope(c.nextcloud_account_id, c.addressbook ?? '') === selectedScope,
      )
    } else if (selectedScope.startsWith('category:')) {
      const name = selectedScope.slice('category:'.length)
      scope = contacts.filter((c) => c.categories?.includes(name))
    }
    if (!q) return scope
    return scope.filter(
      (c) =>
        c.display_name.toLowerCase().includes(q) ||
        c.email.some((e) => e.value.toLowerCase().includes(q)) ||
        (c.organization ?? '').toLowerCase().includes(q),
    )
  })

  $effect(() => {
    void init()
  })


  async function init() {
    loading = true
    error = ''
    try {
      accounts = await api.nextcloud.getNextcloudAccounts()
      if (accounts.length === 0) {
        error = m.contacts_view_no_account()
        loading = false
        return
      }
      await reloadContacts()
      // Default the create-form account selector to the first NC so
      // the user doesn't have to pick when they only have one.
      formAccountId = accounts[0].id
      void loadAddressbooksFor(formAccountId)
    } catch (e) {
      error = formatError(e) || m.contacts_view_load_failed()
    } finally {
      loading = false
    }
    // Kick off a refresh in the background so new/changed contacts
    // from other devices land without the user having to visit the
    // Nextcloud settings page.
    void syncInBackground()
  }

  async function reloadContacts() {
    await contactsStore.load()
    await loadSidebarData()
  }

  /** `askAgain` is for the sync button, see `api.contacts`. */
  async function syncInBackground(askAgain = false) {
    if (syncing) return
    syncing = true
    try {
      for (const a of accounts) {
        try {
          await api.contacts.syncNextcloudContacts({ ncId: a.id, askAgain })
        } catch (e) {
          console.warn('sync_nextcloud_contacts failed for', a.id, e)
        }
      }
      await reloadContacts()
    } finally {
      syncing = false
    }
  }

  async function loadAddressbooksFor(ncId: string) {
    if (addressbooksByAccount[ncId]) {
      applyAddressbookDefault(ncId)
      return
    }
    try {
      const books = await api.contacts.listNextcloudAddressbooks({ ncId })
      addressbooksByAccount[ncId] = books
      applyAddressbookDefault(ncId)
    } catch (e) {
      console.warn('list_nextcloud_addressbooks failed', e)
    }
  }

  function applyAddressbookDefault(ncId: string) {
    const books = addressbooksByAccount[ncId] ?? []
    if (books.length > 0) {
      formAddressbookUrl = books[0].path
      formAddressbookName = books[0].name
    } else {
      formAddressbookUrl = ''
      formAddressbookName = ''
    }
  }

  // ── Import from file (#484) ──────────────────────────────────

  function openImport() {
    importError = ''
    importReport = null
    const accountId = accounts[0]?.id ?? ''
    importForm = { accountId, addressbookUrl: '', addressbookName: '', path: '' }
    if (accountId) void setImportAccount(accountId)
  }

  /** Load (or reuse) the account's addressbooks and default the
      target to the first one. Deliberately doesn't share
      `applyAddressbookDefault` — that helper writes the *create
      form's* fields, and clobbering them from the import modal
      would surprise the next "New contact". */
  async function setImportAccount(ncId: string) {
    if (!importForm) return
    importForm.accountId = ncId
    let books = addressbooksByAccount[ncId]
    if (!books) {
      try {
        books = await api.contacts.listNextcloudAddressbooks({ ncId })
        addressbooksByAccount[ncId] = books
      } catch (e) {
        importError = formatError(e)
        books = []
      }
    }
    // The user may have switched accounts while the listing was in
    // flight — don't apply a stale default.
    if (!importForm || importForm.accountId !== ncId) return
    importForm.addressbookUrl = books[0]?.path ?? ''
    importForm.addressbookName = books[0]?.name ?? ''
  }

  function onImportAddressbookChange(path: string) {
    if (!importForm) return
    const books = addressbooksByAccount[importForm.accountId] ?? []
    importForm.addressbookUrl = path
    importForm.addressbookName = books.find((b) => b.path === path)?.name ?? ''
  }

  async function pickImportFile() {
    const picked = await api.contacts.pickContactsFile()
    if (picked && importForm) {
      importForm.path = picked
      importReport = null
      importError = ''
    }
  }

  /** Display name for the picked file — the dialog returns an
      absolute path; the basename is all the modal needs to show. */
  function importFileName(path: string): string {
    return path.split(/[\\/]/).pop() ?? path
  }

  async function runImport() {
    if (!importForm || !importForm.path || !importForm.addressbookUrl || importBusy) return
    importBusy = true
    importError = ''
    try {
      importReport = await api.contacts.importContactsFile({
        ncId: importForm.accountId,
        addressbookUrl: importForm.addressbookUrl,
        addressbookName: importForm.addressbookName,
        path: importForm.path,
      })
      await reloadContacts()
    } catch (e) {
      importError = formatError(e)
    } finally {
      importBusy = false
    }
  }

  function selectContact(id: string) {
    selectedId = id
    deleteConfirm = false
    formError = ''
    // Always land in read-only view when the user picks a
    // contact — explicit click on Edit toggles into the form.
    editing = false
    const c = contacts.find((x) => x.id === id)
    if (!c) return
    formName = c.display_name
    formEmails = c.email.map((e) => ({ ...e }))
    formPhones = c.phone.map((p) => ({ ...p }))
    formOrg = c.organization ?? ''
    formTitle = c.title ?? ''
    formBirthday = c.birthday ?? ''
    formNote = c.note ?? ''
    formWebsites = (c.urls ?? []).map((u) => ({ value: u }))
    formKeys = (c.keys ?? []).map((k) => ({ value: k }))
    formAddresses = (c.addresses ?? []).map((a) => ({ ...a }))
    selectedPhotoBytes = null
    photoRemoved = false
    formPhotoMime = c.photo_mime ?? null
    // We still need the bytes (not just a URL) so save can re-emit
    // them in the vCard — without this, an edit drops the avatar.
    if (c.photo_mime) void loadSelectedPhotoBytes(id)
    // ── #143 ───────────────────────────────────────────────
    formFamily = c.structured_name?.family ?? ''
    formGiven = c.structured_name?.given ?? ''
    formAdditional = c.structured_name?.additional ?? ''
    formPrefix = c.structured_name?.prefix ?? ''
    formSuffix = c.structured_name?.suffix ?? ''
    formNickname = c.nickname ?? ''
    formAnniversary = c.anniversary ?? ''
    formGender = c.gender ?? ''
    formRole = c.role ?? ''
    formTimezone = c.timezone ?? ''
    formImpp = (c.impp ?? []).map((i) => ({ ...i }))
    formLanguages = [...(c.languages ?? [])]
    formCategories = [...(c.categories ?? [])]
    formLanguageDraft = ''
    formCategoryDraft = ''
  }

  function startNew() {
    selectedId = 'new'
    deleteConfirm = false
    formError = ''
    // Creation always opens the editable form.
    editing = true
    formName = ''
    formEmails = []
    formPhones = []
    formOrg = ''
    formTitle = ''
    formBirthday = ''
    formNote = ''
    formWebsites = []
    formKeys = []
    formAddresses = []
    selectedPhotoBytes = null
    photoRemoved = false
    formPhotoMime = null
    // ── #143 ───────────────────────────────────────────────
    formFamily = ''
    formGiven = ''
    formAdditional = ''
    formPrefix = ''
    formSuffix = ''
    formNickname = ''
    formAnniversary = ''
    formGender = ''
    formRole = ''
    formTimezone = ''
    formImpp = []
    formLanguages = []
    formLanguageDraft = ''
    formCategories = []
    formCategoryDraft = ''
    if (!formAccountId && accounts.length > 0) {
      formAccountId = accounts[0].id
    }
    if (formAccountId) void loadAddressbooksFor(formAccountId)
  }

  /** Add a blank address row. Defaults to "home" so the picker has
      something selected — RFC 6350's TYPE param is optional but
      Nextcloud Contacts always groups by it, so we may as well too. */
  function addAddress() {
    formAddresses = [
      ...formAddresses,
      {
        kind: 'home',
        street: '',
        locality: '',
        region: '',
        postal_code: '',
        country: '',
      },
    ]
  }

  function removeAddress(idx: number) {
    formAddresses = formAddresses.filter((_, i) => i !== idx)
  }

  /** Add a blank phone row. Defaults to "cell" — by far the most
      common kind for a freshly-added number on a personal contact. */
  function addPhone() {
    formPhones = [...formPhones, { kind: 'cell', value: '' }]
  }

  function removePhone(idx: number) {
    formPhones = formPhones.filter((_, i) => i !== idx)
  }

  /** Add a blank email row. Defaults to "home" — typical for a
      personal contact entry; the user can flip to Work / Other. */
  function addEmail() {
    formEmails = [...formEmails, { kind: 'home', value: '' }]
  }

  function removeEmail(idx: number) {
    formEmails = formEmails.filter((_, i) => i !== idx)
  }

  function cancelEdit() {
    formError = ''
    deleteConfirm = false
    selectedPhotoBytes = null
    if (selectedId === 'new') {
      // Creation cancel — drop back to the empty state.
      selectedId = null
      editing = false
    } else if (selectedId) {
      // Editing an existing contact — flip back to view mode
      // and re-hydrate the form fields from the cached row so
      // any in-progress (now-discarded) changes don't bleed
      // into the next edit.
      const id = selectedId
      editing = false
      selectContact(id)
    } else {
      editing = false
    }
  }

  /** Switch from view mode into the edit form for the
   *  currently-selected contact.  Wired to the Edit button in
   *  the read-only view's top-right corner. */
  function startEdit() {
    if (!selectedId || selectedId === 'new') return
    editing = true
    formError = ''
    deleteConfirm = false
  }

  /**
   * Esc handler for the contact-editor side panel (#192).  Wired
   * via `<svelte:window onkeydown>` in the template.  Inert
   * while `saving` is in flight (mid-CardDAV PUT) so the user
   * can't bail and end up with an indeterminate save state, and
   * inert if a popover (`role="listbox"` autocomplete or one of
   * the inline emoji / kind menus) is open so it owns Esc.
   */
  function onContactsKeydown(e: KeyboardEvent) {
    if (e.key !== 'Escape') return
    // The import modal sits above everything — Escape closes it
    // first (unless an import is mid-flight) and never falls
    // through to the edit form underneath.
    if (importForm) {
      if (!importBusy) importForm = null
      e.preventDefault()
      return
    }
    if (selectedId === null) return
    if (saving) return
    if (document.querySelector('[role="listbox"]')) return
    e.preventDefault()
    cancelEdit()
  }

  // Pull just the bytes via IPC so we can round-trip them on save.
  // Display elsewhere uses `contactPhotoSrc()` against the URI scheme.
  async function loadSelectedPhotoBytes(id: string) {
    try {
      const photo = await api.contacts.getContactPhoto({ contactId: id })
      if (selectedId !== id) return
      selectedPhotoBytes = photo?.data ?? null
    } catch (e) {
      console.warn('get_contact_photo failed', e)
    }
  }

  // `contactPhotoSrc` (custom URI scheme → `<img src>`) and the
  // by-email lookup index both live on `contactsStore` so MailList
  // can use them too (#305).

  function onAccountChange() {
    void loadAddressbooksFor(formAccountId)
  }

  function onAddressbookChange(value: string) {
    const books = addressbooksByAccount[formAccountId] ?? []
    const picked = books.find((b) => b.path === value)
    formAddressbookUrl = value
    formAddressbookName = picked?.name ?? ''
  }

  function buildInput(): ContactInput {
    // The form now owns the photo MIME via `formPhotoMime`, which
    // is loaded from the cached contact on open (#143) and
    // overwritten by the click-to-upload pipeline.  Combined with
    // `selectedPhotoBytes`, that gives us a complete photo
    // payload regardless of whether the avatar came from the
    // server or from a fresh upload.
    //
    // Fold un-committed chip drafts in at save time — typing a
    // language / category and clicking Save without pressing
    // Enter would otherwise silently drop the value (#522).
    const languages = [...formLanguages]
    const langDraft = formLanguageDraft.trim()
    if (langDraft && !languages.some((l) => l.toLowerCase() === langDraft.toLowerCase())) {
      languages.push(langDraft)
    }
    const categories = [...formCategories]
    const catDraft = formCategoryDraft.trim()
    if (catDraft && !categories.some((c) => c.toLowerCase() === catDraft.toLowerCase())) {
      categories.push(catDraft)
    }
    return {
      display_name: formName.trim(),
      // Drop empty-value rows the same way phones do — an unfilled
      // "Add email" slot shouldn't ship to the server as a blank.
      emails: formEmails
        .filter((e) => e.value.trim())
        .map((e) => ({ kind: e.kind, value: e.value.trim() })),
      // Drop empty-value rows so an unfilled "Add phone" slot
      // doesn't end up as a blank entry on the server.
      phones: formPhones
        .filter((p) => p.value.trim())
        .map((p) => ({ kind: p.kind, value: p.value.trim() })),
      organization: formOrg.trim() || null,
      // Photo: bytes present = replace; `photo_mime: ''` with no
      // bytes = explicit removal (empty-string-clears contract);
      // both null = leave the server's photo alone (protects a
      // save that races the lazy photo-byte load).
      photo_mime: photoRemoved ? '' : formPhotoMime,
      photo_data: !photoRemoved && formPhotoMime ? selectedPhotoBytes : null,
      // The optional scalar fields below MUST send the empty string
      // (not null) when cleared: the Rust merge treats an explicit
      // empty string as "delete this property" but cannot tell JSON
      // null from an omitted key (serde maps both to None), and an
      // omitted key means "preserve whatever the server has" — so a
      // null here made clearing a saved note/title/etc. impossible
      // (#522).
      title: formTitle.trim(),
      birthday: formBirthday.trim(),
      note: formNote.trim(),
      urls: formWebsites
        .map((w) => w.value.trim())
        .filter((u) => u.length > 0),
      // #57 — OpenPGP keys round-trip through the vCard's `KEY:`
      // property.  Empty rows the user added but never filled in
      // are dropped here so they don't end up as phantom KEY lines
      // on the server.
      keys: formKeys
        .map((k) => k.value.trim())
        .filter((v) => v.length > 0),
      // Strip empty rows so the user can't end up with a phantom
      // address from forgetting to fill in the slots they added.
      addresses: formAddresses.filter(
        (a) =>
          a.street.trim() ||
          a.locality.trim() ||
          a.region.trim() ||
          a.postal_code.trim() ||
          a.country.trim(),
      ),
      // ── #143 ─────────────────────────────────────────────
      structured_name: {
        family: formFamily.trim(),
        given: formGiven.trim(),
        additional: formAdditional.trim(),
        prefix: formPrefix.trim(),
        suffix: formSuffix.trim(),
      },
      // Same empty-string-clears contract as title / birthday /
      // note above.
      nickname: formNickname.trim(),
      anniversary: formAnniversary.trim(),
      gender: formGender.trim(),
      role: formRole.trim(),
      timezone: formTimezone.trim(),
      impp: formImpp
        .filter((i) => i.value.trim())
        .map((i) => ({ kind: i.kind, value: i.value.trim() })),
      languages,
      categories,
    }
  }

  // ── #143: photo upload + chip-input helpers ─────────────────

  /** Click-to-upload: the backend opens the file picker and reads the
   *  picture.  The next save writes it to the contact. */
  async function pickPhoto() {
    try {
      const picked = await api.contacts.pickContactPhoto()
      if (!picked) return
      selectedPhotoBytes = picked.data
      formPhotoMime = picked.mime
      photoRemoved = false
    } catch (e) {
      formError = formatError(e)
    }
  }

  /** Data URL for the freshly-picked photo, used by the form's
   *  avatar `<img>` so the user sees the new picture before
   *  save.  Falls back to the existing photoSrc when no fresh
   *  upload has happened yet. */
  function formAvatarSrc(): string | null {
    // After an explicit removal the cached photo must not bleed
    // back in through the fallback below — the preview showing
    // the old avatar made "Remove photo" look like a no-op.
    if (photoRemoved) return null
    if (selectedPhotoBytes && formPhotoMime) {
      // Build a data URL from the in-memory bytes.  Small enough
      // for typical avatars (a few hundred KB) that the base64
      // round-trip cost is negligible.
      const bin = new Uint8Array(selectedPhotoBytes)
      let s = ''
      for (let i = 0; i < bin.length; i++) s += String.fromCharCode(bin[i])
      return `data:${formPhotoMime};base64,${btoa(s)}`
    }
    if (selectedContact && contactPhotoSrc(selectedContact)) return contactPhotoSrc(selectedContact)
    return null
  }

  function commitChipDraft(
    list: string[],
    draft: string,
    onChange: (next: string[], nextDraft: string) => void,
  ) {
    const t = draft.trim()
    if (!t) {
      onChange(list, '')
      return
    }
    if (list.some((x) => x.toLowerCase() === t.toLowerCase())) {
      onChange(list, '')
      return
    }
    onChange([...list, t], '')
  }
  function removeChip(list: string[], idx: number, set: (next: string[]) => void) {
    set(list.filter((_, i) => i !== idx))
  }
  /** Category suggestion popover (#143 follow-up): clicking the
   *  category input shows the categories already in use across the
   *  user's other contacts, filtered as they type, so the user
   *  doesn't have to remember the exact spelling. */
  let categoryFieldFocused = $state(false)
  /** All distinct categories currently in use across the loaded
   *  contacts.  Sorted alphabetically for a stable suggestion
   *  list. */
  const allKnownCategories = $derived.by(() => {
    const set = new Set<string>()
    for (const c of contacts) {
      for (const cat of c.categories ?? []) {
        if (cat) set.add(cat)
      }
    }
    return [...set].sort((a, b) => a.localeCompare(b))
  })
  /** Subset of `allKnownCategories` shown in the popover: drops
   *  ones already attached to this contact, then case-insensitive-
   *  filters by whatever the user has typed in the chip draft. */
  const filteredCategorySuggestions = $derived.by(() => {
    const draft = formCategoryDraft.trim().toLowerCase()
    const taken = new Set(formCategories.map((c) => c.toLowerCase()))
    return allKnownCategories.filter(
      (cat) =>
        !taken.has(cat.toLowerCase()) &&
        (!draft || cat.toLowerCase().includes(draft)),
    )
  })

  function addImpp() {
    formImpp = [...formImpp, { kind: 'matrix', value: '' }]
  }
  function removeImpp(idx: number) {
    formImpp = formImpp.filter((_, i) => i !== idx)
  }
  function addWebsite() {
    formWebsites = [...formWebsites, { value: '' }]
  }
  function removeWebsite(idx: number) {
    formWebsites = formWebsites.filter((_, i) => i !== idx)
  }
  function addKey() {
    formKeys = [...formKeys, { value: '' }]
  }
  function removeKey(idx: number) {
    formKeys = formKeys.filter((_, i) => i !== idx)
  }

  // Shared option lists for the modern <Select> popover (#143).
  // Derived getters so paraglide-localised labels track the active
  // locale at render time.
  const emailKindOptions = $derived([
    { value: 'home', label: m.contact_form_kind_home() },
    { value: 'work', label: m.contact_form_kind_work() },
    { value: 'other', label: m.contact_form_kind_other() },
  ])
  const phoneKindOptions = $derived([
    { value: 'cell', label: m.contact_form_kind_mobile() },
    { value: 'work', label: m.contact_form_kind_work() },
    { value: 'home', label: m.contact_form_kind_home() },
    { value: 'fax', label: m.contact_form_kind_fax() },
    { value: 'other', label: m.contact_form_kind_other() },
  ])
  const imppKindOptions = $derived([
    { value: 'matrix', label: m.contact_form_kind_matrix() },
    { value: 'xmpp', label: m.contact_form_kind_xmpp() },
    { value: 'telegram', label: m.contact_form_kind_telegram() },
    { value: 'signal', label: m.contact_form_kind_signal() },
    { value: 'skype', label: m.contact_form_kind_skype() },
    { value: 'whatsapp', label: m.contact_form_kind_whatsapp() },
    { value: 'other', label: m.contact_form_kind_other() },
  ])
  const addressKindOptions = $derived([
    { value: 'home', label: m.contact_form_kind_home() },
    { value: 'work', label: m.contact_form_kind_work() },
    { value: 'other', label: m.contact_form_kind_other() },
  ])

  /** Human-readable label for a kind tag (`home`, `work`,
   *  `cell`, etc.).  Used by the read-only view to render
   *  per-row prefixes like "Home: jane@example.com".
   *  Falls back to a capitalised version of the raw tag for
   *  values we don't have a localised string for. */
  function kindLabel(kind: string): string {
    switch ((kind ?? '').toLowerCase()) {
      case 'home':
        return m.contact_form_kind_home()
      case 'work':
        return m.contact_form_kind_work()
      case 'other':
        return m.contact_form_kind_other()
      case 'cell':
      case 'mobile':
        return m.contact_form_kind_mobile()
      case 'fax':
        return m.contact_form_kind_fax()
      case 'matrix':
        return m.contact_form_kind_matrix()
      case 'xmpp':
        return m.contact_form_kind_xmpp()
      case 'telegram':
        return m.contact_form_kind_telegram()
      case 'signal':
        return m.contact_form_kind_signal()
      case 'skype':
        return m.contact_form_kind_skype()
      case 'whatsapp':
        return m.contact_form_kind_whatsapp()
      default:
        return kind ? kind.charAt(0).toUpperCase() + kind.slice(1) : ''
    }
  }
  /** Build the same family / given / etc.-joined string the
   *  Rust side derives at save time so view mode shows the
   *  exact heading the saved card carries.  When the contact
   *  has only `display_name` (no structured-name parts), this
   *  returns empty and callers fall back to `display_name`. */
  function structuredFullName(c: Contact): string {
    const sn = c.structured_name
    if (!sn) return ''
    const parts = [sn.prefix, sn.given, sn.additional, sn.family, sn.suffix]
      .map((p) => (p ?? '').trim())
      .filter((p) => p.length > 0)
    return parts.join(' ')
  }
  /** Date of a vCard, which can be without a year (`--05-04`). */
  function formatDay(value: string): string {
    const parts = /^(\d{4}|--)-?(\d{2})-?(\d{2})/.exec(value)
    if (!parts) return value
    const [, year, month, day] = parts
    const date = new Date(year === '--' ? 2000 : Number(year), Number(month) - 1, Number(day))
    return date.toLocaleDateString(getLocale(), {
      day: 'numeric',
      month: 'long',
      year: year === '--' ? undefined : 'numeric',
    })
  }

  /** All that is known about a person, as label and value. */
  function details(c: Contact) {
    const rows: { label: string; value: string; href?: string }[] = []
    const add = (label: string, value: string | null | undefined, href?: string) => {
      if (value?.trim()) rows.push({ label, value: value.trim(), href })
    }
    const kinds = (label: string, kind: string) =>
      kind && kind !== 'other' ? `${label}, ${kindLabel(kind)}` : label
    for (const e of c.email) add(kinds(m.contact_view_email(), e.kind), e.value, `mailto:${e.value}`)
    for (const p of c.phone) add(kinds(m.contact_view_phone(), p.kind), p.value, `tel:${p.value.replace(/[^+\d]/g, '')}`)
    for (const i of c.impp ?? []) add(kindLabel(i.kind), i.value)
    add(m.contact_form_label_nickname(), c.nickname)
    add(m.contact_form_label_birthday(), c.birthday && formatDay(c.birthday))
    add(m.contact_form_label_anniversary(), c.anniversary && formatDay(c.anniversary))
    add(m.contact_form_label_gender(), c.gender)
    add(m.contact_form_label_role(), c.role)
    for (const a of c.addresses ?? []) {
      const town = [a.postal_code, a.locality].filter((x) => x?.trim()).join(' ')
      add(
        kinds(m.contact_view_address(), a.kind),
        [a.street, town, a.region, a.country].filter((x) => x?.trim()).join(', '),
      )
    }
    for (const url of c.urls ?? []) add(m.contact_view_website(), url, url)
    add(m.contact_form_label_languages(), (c.languages ?? []).join(', '))
    add(m.contact_form_label_timezone(), c.timezone)
    return rows
  }

  /** Best-effort upsert of every newly-pasted `KEY:` value into the
   *  recipient-crypto caches so Compose can find it without waiting
   *  for a CardDAV sync round-trip.
   *
   *  One vCard `KEY:` field carries either an OpenPGP key (#57) or an
   *  X.509 certificate (#338), so we try *both* importers per value
   *  and let each reject what isn't its format: `pgp_import_public_key`
   *  parses armored OpenPGP and errors on a PEM cert;
   *  `smime_import_public_cert` parses X.509 PEM/DER and errors on an
   *  OpenPGP block.  Whichever matches lands the value in its cache;
   *  the other's error is logged and ignored.  All failures are
   *  per-value and non-fatal — a malformed paste shouldn't roll back
   *  the contact edit, since the vCard write already succeeded.  The
   *  `email_hint` ties each entry to the contact's primary email so
   *  the Compose recipient lookup resolves it. */
  async function pushKeysToCryptoCache(contact: Contact) {
    const primaryEmail = contact.email[0]?.value ?? null
    for (const value of contact.keys ?? []) {
      try {
        await api.crypto.pgpImportPublicKey({
          armoredKey: value,
          emailHint: primaryEmail,
        })
      } catch (e) {
        console.warn('pgp_import_public_key failed for contact key', e)
      }
      try {
        await api.crypto.smimeImportPublicCert({
          certData: value,
          emailHint: primaryEmail,
        })
      } catch (e) {
        console.warn('smime_import_public_cert failed for contact key', e)
      }
    }
  }

  async function saveContact() {
    formError = ''
    const input = buildInput()
    if (!input.display_name) {
      formError = m.contact_form_name_required()
      return
    }

    saving = true
    try {
      if (selectedId === 'new') {
        if (!formAccountId || !formAddressbookUrl || !formAddressbookName) {
          formError = m.contact_form_addressbook_required()
          return
        }
        const created = await api.contacts.createContact({
          ncId: formAccountId,
          addressbookUrl: formAddressbookUrl,
          addressbookName: formAddressbookName,
          input,
        })
        await reloadContacts()
        // Land on the freshly-created contact in view mode so
        // the user can immediately see the saved record without
        // a stray editable form sticking around.
        selectContact(created.id)
        // #57 — best-effort push of any pasted PGP keys into the
        // recipient-key cache so Compose can encrypt to this
        // contact without waiting for the next CardDAV sync.
        void pushKeysToCryptoCache(created)
      } else if (selectedId) {
        const updated = await api.contacts.updateContact({
          contactId: selectedId,
          input,
        })
        await reloadContacts()
        // Re-select to refresh the view-mode display from the
        // cached row, then flip out of edit mode.
        selectContact(updated.id)
        void pushKeysToCryptoCache(updated)
      }
    } catch (e) {
      formError = formatError(e) || m.contact_form_save_failed()
    } finally {
      saving = false
    }
  }

  async function deleteSelected() {
    if (!selectedId || selectedId === 'new') return
    saving = true
    formError = ''
    try {
      await api.contacts.deleteContact({ contactId: selectedId })
      await reloadContacts()
      selectedId = null
      deleteConfirm = false
    } catch (e) {
      formError = formatError(e) || m.contact_view_delete_failed()
    } finally {
      saving = false
    }
  }

  function accountLabel(id: string): string {
    const a = accounts.find((x) => x.id === id)
    if (!a) return id
    return a.display_name ?? a.username
  }

  const selectedContact = $derived(
    selectedId && selectedId !== 'new'
      ? (contacts.find((c) => c.id === selectedId) ?? null)
      : null,
  )

  // ── The list of people ──────────────────────────────────────
  const familyName = (c: Contact) =>
    c.structured_name?.family?.trim() || c.display_name.trim().split(/\s+/).at(-1) || ''
  /** By family name, with the letter above the first of each. */
  const lettered = $derived.by(() => {
    const collator = new Intl.Collator(getLocale(), { sensitivity: 'base' })
    let last = ''
    return filteredContacts
      .map((c) => ({ c, family: familyName(c) }))
      .sort((a, b) => collator.compare(a.family, b.family) || collator.compare(a.c.display_name, b.c.display_name))
      .map(({ c, family }) => {
        // "Ö" is listed under "O".
        const first = family.normalize('NFD').charAt(0).toUpperCase()
        const letter = /\p{L}/u.test(first) ? first : '#'
        const heading = letter === last ? null : letter
        last = letter
        return { c, heading }
      })
  })
  const listTitle = $derived.by(() => {
    if (activeTab === 'lists') return selectedList?.name ?? ''
    const book = allAddressbooks.find((b) => bookScope(b.ncId, b.name) === selectedScope)
    return book ? (book.displayName ?? book.name) : m.contacts_view_all()
  })
  const bookSize = (b: { ncId: string; name: string }) =>
    contacts.filter((c) => bookScope(c.nextcloud_account_id, c.addressbook ?? '') === bookScope(b.ncId, b.name)).length

  function openListMenu(e: MouseEvent, id: string) {
    e.preventDefault()
    e.stopPropagation()
    const button = e.type === 'click' ? anchorRect(e.currentTarget as HTMLElement) : null
    const at = clampToViewport(button ? { x: button.left, y: button.bottom + 4 } : cursorAnchor(e), 240, 230)
    menuLeft = at.x
    menuTop = at.y
    openMenuFor = id
  }
  const address = (c: Contact) => formatAddress(c.display_name, c.email[0].value)
</script>

<svelte:window onkeydown={onContactsKeydown} />

{#snippet listRow(ml: MailingListView, icon: IconName)}
  {const people = $derived(ml.members.length)}
  {#if renamingListId === ml.id}
    <div class="uk-nr hover:bg-transparent!">
      <Icon name={icon} size={18} />
      <!-- svelte-ignore a11y_autofocus -->
      <input
        type="text"
        class="uk-fld h-7! px-2!"
        aria-label={m.mailing_lists_rename()}
        bind:value={renameValue}
        autofocus
        onkeydown={(e) => {
          if (e.key === 'Enter') {
            e.preventDefault()
            void commitRenameMailingList(ml)
          } else if (e.key === 'Escape') {
            e.preventDefault()
            e.stopPropagation()
            renamingListId = null
          }
        }}
        onblur={() => {
          if (renamingListId === ml.id) void commitRenameMailingList(ml)
        }}
      />
    </div>
  {:else}
    <!-- A person dragged onto a group joins it. -->
    <div
      class="uk-nw"
      role="listitem"
      oncontextmenu={(e) => ml.source !== 'team' && openListMenu(e, ml.id)}
      ondragover={(e) => {
        if (!draggedContactId || ml.source !== 'category') return
        e.preventDefault()
        dragHoverCategory = ml.name
      }}
      ondragleave={() => {
        if (dragHoverCategory === ml.name) dragHoverCategory = null
      }}
      ondrop={(e) => {
        e.preventDefault()
        const id = draggedContactId
        dragHoverCategory = null
        draggedContactId = null
        if (id && ml.source === 'category') void addContactIdToCategory(id, ml.name)
      }}
    >
      <button
        class={[
          'uk-nr',
          activeTab === 'lists' && selectedListId === ml.id && 'on',
          ml.hiddenFromAutocomplete && 'text-(--uk-muted)!',
          ml.source === 'category' && dragHoverCategory === ml.name && 'shadow-[inset_0_0_0_1.5px_var(--uk-acc)]',
        ]}
        onclick={() => selectList(ml.id)}
      >
        {#if ml.emoji}<span class="w-[18px] text-center">{ml.emoji}</span>{:else}<Icon name={icon} size={18} />{/if}
        <span class="uk-el">{ml.name}</span>
        <span class="uk-n font-normal!">{people}</span>
      </button>
      {#if ml.source !== 'team'}
        <button
          class={['uk-ib t uk-hov', openMenuFor === ml.id && 'on']}
          title={m.contacts_view_more_actions()}
          aria-label={m.contacts_view_more_actions()}
          aria-haspopup="menu"
          onmousedown={(e) => openMenuFor === ml.id && e.stopPropagation()}
          onclick={(e) => (openMenuFor === ml.id ? (openMenuFor = null) : openListMenu(e, ml.id))}
        >
          <Icon name="more" size={16} />
        </button>
      {/if}
    </div>
  {/if}
{/snippet}

{#snippet person(name: string, second: string, photo: string | null, on: boolean, open: (() => void) | null, drag?: string)}
  <div class={['uk-mr min-h-12!', on && 'on', !open && 'hover:bg-transparent!']}>
    <button
      class="uk-r min-w-0 flex-1 gap-2.5! rounded-[10px] px-2.5 py-1.5"
      disabled={!open}
      aria-current={on}
      draggable={!!drag}
      ondragstart={(e) => {
        if (!drag) return
        draggedContactId = drag
        e.dataTransfer?.setData('text/plain', name)
        if (e.dataTransfer) e.dataTransfer.effectAllowed = 'copy'
      }}
      ondragend={() => {
        draggedContactId = null
        dragHoverCategory = null
      }}
      onclick={() => open?.()}
    >
      <Avatar {photo} displayName={name || '?'} size={34} />
      <span class="uk-col">
        <span class={['uk-el', on && 'font-semibold']}>{name || m.contact_form_no_name()}</span>
        <span class="uk-sm uk-m uk-el">{second}</span>
      </span>
    </button>
  </div>
{/snippet}

<aside class="uk-side" aria-label={m.contacts_view_title()}>
  <button class="uk-btn pri flex-none" disabled={accounts.length === 0} onclick={startNew}>
    <Icon name="plus" size={18} />
    {m.contact_form_new_heading()}
  </button>
  <button class={['uk-nr mt-1', activeTab === 'contacts' && selectedScope === 'all' && 'on']} onclick={() => selectScope('all')}>
    <Icon name="contacts" size={18} />
    <span class="uk-el">{m.contacts_view_all()}</span>
    <span class="uk-n font-normal!">{contacts.length}</span>
  </button>

  {#if allAddressbooks.length > 0}
    <div class="uk-nh"><span>{m.contacts_view_addressbooks()}</span></div>
    {#each allAddressbooks as b (`${b.ncId}::${b.name}`)}
      <button
        class={['uk-nr', activeTab === 'contacts' && selectedScope === bookScope(b.ncId, b.name) && 'on']}
        title={accountLabel(b.ncId)}
        onclick={() => selectScope(bookScope(b.ncId, b.name))}
      >
        <Icon name="address-book" size={18} />
        <span class="uk-el">{b.displayName ?? b.name}</span>
        <span class="uk-n font-normal!">{bookSize(b)}</span>
      </button>
    {/each}
  {/if}

  <!-- Groups are the categories in the cards, lists are cards of their own,
       teams come from Nextcloud. -->
  <div class="uk-nh">
    <span>{m.contact_groups_title()}</span>
    <button
      class="uk-ib t"
      title={m.contact_groups_new()}
      aria-label={m.contact_groups_new()}
      disabled={contacts.length === 0}
      onclick={() => (groupForm = { name: '', query: '', picked: [] })}
    >
      <Icon name="plus" size={16} />
    </button>
  </div>
  {#each filteredMailingLists.category as ml (ml.id)}{@render listRow(ml, 'group')}{/each}

  <div class="uk-nh">
    <span>{m.mailing_lists_title()}</span>
    <button
      class="uk-ib t"
      title={m.mailing_lists_new()}
      aria-label={m.mailing_lists_new()}
      disabled={accounts.length === 0}
      onclick={() => openNewMailingListForm()}
    >
      <Icon name="plus" size={16} />
    </button>
  </div>
  {#each filteredMailingLists.manual as ml (ml.id)}{@render listRow(ml, 'email-envelope')}{/each}

  {#if filteredMailingLists.team.length > 0}
    <div class="uk-nh"><span>{m.mailing_lists_teams()}</span></div>
    {#each filteredMailingLists.team as ml (ml.id)}{@render listRow(ml, 'team')}{/each}
  {/if}
</aside>

<main class={['uk-sheet', selectedId && 'uk-rd']}>
  <section
    class="uk-list"
    aria-label={listTitle}
    {@attach resizableSidebar({ key: 'contacts.listColumn', defaultWidth: 320, min: 240, max: 600 })}
  >
    <div class="uk-lh">
      <h2 class="uk-grow uk-el">{listTitle}</h2>
      {#if activeTab === 'lists' && selectedList && selectedList.source !== 'team'}
        <button
          class={['uk-ib t', pickerOpen && 'on']}
          title={pickerOpen ? m.contacts_view_add_member_done() : m.contacts_view_add_member()}
          aria-label={pickerOpen ? m.contacts_view_add_member_done() : m.contacts_view_add_member()}
          aria-pressed={pickerOpen}
          onclick={() => {
            pickerOpen = !pickerOpen
            pickerQuery = ''
          }}
        >
          <Icon name={pickerOpen ? 'check' : 'plus'} size={16} />
        </button>
      {/if}
      <button
        class="uk-ib t"
        disabled={accounts.length === 0 || syncing}
        title={syncing ? m.contacts_view_syncing() : m.contacts_view_sync_title()}
        aria-label={syncing ? m.contacts_view_syncing() : m.contacts_view_sync()}
        onclick={() => void syncInBackground(true)}
      >
        <Icon name={syncing ? 'loading' : 'sync'} size={16} />
      </button>
      <button
        class="uk-ib t"
        disabled={accounts.length === 0}
        title={m.contact_import_button()}
        aria-label={m.contact_import_button()}
        onclick={openImport}
      >
        <Icon name="upload" size={16} />
      </button>
    </div>
    <div class="uk-lf">
      {#if activeTab === 'contacts'}
        <SearchInput bind:value={query} placeholder={m.contacts_view_search_placeholder()} />
      {:else if pickerOpen}
        <SearchInput bind:value={pickerQuery} placeholder={m.contacts_view_search_add_placeholder()} />
      {:else}
        <SearchInput bind:value={memberQuery} placeholder={m.contacts_view_search_members_placeholder()} />
      {/if}
    </div>

    <div class="uk-scr pb-3">
      {#if loading}
        <p class="uk-empty">{m.contacts_view_loading()}</p>
      {:else if error}
        <div class="uk-note err mx-3.5" role="alert"><span class="uk-tx">{error}</span></div>
      {:else if activeTab === 'contacts'}
        {#if contacts.length === 0}
          <p class="uk-empty">{m.contacts_view_empty()}</p>
        {:else if filteredContacts.length === 0}
          <p class="uk-empty">{m.contacts_view_no_matches({ query })}</p>
        {:else}
          {#each lettered as { c, heading } (c.id)}
            {#if heading}<h3 class="uk-gh">{heading}</h3>{/if}
            {@render person(
              c.display_name,
              c.organization || c.email[0]?.value || '',
              contactPhotoSrc(c),
              selectedId === c.id,
              () => selectContact(c.id),
              c.id,
            )}
          {/each}
        {/if}
      {:else if selectedList}
        {const ml = $derived(selectedList)}
        {#if pickerOpen}
          {const inList = $derived(new Set(ml.members.map((x) => x.email.toLowerCase()).filter(Boolean)))}
          {const q = $derived(pickerQuery.trim().toLowerCase())}
          {const pickable = $derived(
            contacts.filter(
              (c) =>
                !c.email.some((e) => inList.has(e.value.toLowerCase())) &&
                (!q || c.display_name.toLowerCase().includes(q) || c.email.some((e) => e.value.toLowerCase().includes(q))),
            ),
          )}
          {#each pickable as c (c.id)}
            {@render person(c.display_name, m.mailing_lists_member_add(), contactPhotoSrc(c), false, () => void addContactToSelectedList(c.id))}
          {:else}
            <p class="uk-empty">{q ? m.contacts_view_no_matches({ query: pickerQuery }) : m.mailing_lists_all_added()}</p>
          {/each}
        {:else}
          {const q = $derived(memberQuery.trim().toLowerCase())}
          {const members = $derived(ml.members.filter((x) => !q || x.displayName.toLowerCase().includes(q) || x.email.toLowerCase().includes(q)))}
          {#each members as member, i (`${member.email}::${i}`)}
            <!-- Someone who is only an address has nothing to open. -->
            {const known = $derived(member.email ? contactsStore.byEmail.get(member.email.toLowerCase()) : undefined)}
            <div class="group relative">
              {@render person(
                member.displayName || member.email,
                member.email || m.mailing_lists_member_no_email(),
                known ? contactPhotoSrc(known) : null,
                !!known && selectedId === known.id,
                known ? () => selectContact(known.id) : null,
              )}
              {#if ml.source !== 'team' && member.email}
                <button
                  class="uk-ib t d absolute! right-4 top-1/2 -translate-y-1/2 opacity-0 group-hover:opacity-100 focus-visible:opacity-100"
                  title={m.mailing_lists_member_remove()}
                  aria-label={m.mailing_lists_member_remove()}
                  onclick={() => void removeContactFromSelectedList(member.email)}
                >
                  <Icon name="close" size={14} />
                </button>
              {/if}
            </div>
          {:else}
            <p class="uk-empty">{q ? m.contacts_view_no_matches({ query: memberQuery }) : m.mailing_lists_no_members()}</p>
          {/each}
        {/if}
      {/if}
    </div>
  </section>

  <section class="uk-read">
    {#if selectedId === null}
      <p class="uk-empty">{m.contacts_view_pick_hint()}</p>
    {:else if !editing && selectedId !== 'new' && selectedContact}
      {const c = $derived(selectedContact)}
      <div class="uk-bar">
        <button class="uk-ib uk-only-s" title={m.mail_view_back()} aria-label={m.mail_view_back()} onclick={() => (selectedId = null)}>
          <Icon name="arrow-left" size={18} />
        </button>
        {#if c.email.length > 0}
          <button class="uk-btn sml" onclick={() => onmail(address(c))}>
            <Icon name="email-envelope" size={16} />
            {m.contact_view_email()}
          </button>
          <button class="uk-btn sml q" onclick={() => onmeet(address(c))}>
            <Icon name="calendar" size={16} />
            {m.compose_event()}
          </button>
        {/if}
        <span class="uk-grow"></span>
        {#if deleteConfirm}
          <span class="uk-s2 uk-el pr-1">{m.contact_view_delete_question()}</span>
          <button class="uk-btn sml dng" disabled={saving} onclick={deleteSelected}>{m.contact_view_delete_confirm()}</button>
          <button class="uk-btn sml q" disabled={saving} onclick={() => (deleteConfirm = false)}>{m.contact_view_delete_keep()}</button>
        {:else}
          <button class="uk-btn sml q" onclick={startEdit}>{m.contact_view_button_edit()}</button>
          <button
            class="uk-ib d"
            title={m.contact_view_button_delete()}
            aria-label={m.contact_view_button_delete()}
            onclick={() => (deleteConfirm = true)}
          >
            <Icon name="trash" size={18} />
          </button>
        {/if}
      </div>
      <div class="uk-scr">
        <article class="uk-doc max-w-[760px]! gap-7!">
          <header class="uk-r gap-5!">
            <Avatar photo={contactPhotoSrc(c)} displayName={c.display_name || '?'} size={80} />
            <div class="uk-col gap-0.5">
              <h1>{structuredFullName(c) || c.display_name || m.contact_form_no_name()}</h1>
              {#if c.title}<span class="uk-s2">{c.title}</span>{/if}
              {#if c.organization}<span class="uk-m">{c.organization}</span>{/if}
            </div>
          </header>
          {#if formError}
            <div class="uk-note err" role="alert"><span class="uk-tx">{formError}</span></div>
          {/if}

          <dl class="uk-kv gap-y-3.5!">
            {#each details(c) as d, i (i)}
              <dt>{d.label}</dt>
              <dd class="select-text">
                {#if d.href}<a class="uk-lnk" href={d.href}>{d.value}</a>{:else}{d.value}{/if}
              </dd>
            {/each}
            {#if c.categories?.length}
              <dt>{m.contact_view_groups()}</dt>
              <dd class="uk-r flex-wrap">
                {#each c.categories as name (name)}<span class="uk-chip">{name}</span>{/each}
              </dd>
            {/if}
            {#if c.note}
              <dt>{m.contact_form_label_notes()}</dt>
              <dd class="select-text whitespace-pre-wrap">{c.note}</dd>
            {/if}
            <dt>{m.contact_form_label_addressbook()}</dt>
            <dd>
              {allAddressbooks.find((b) => b.ncId === c.nextcloud_account_id && b.name === c.addressbook)?.displayName ??
                accountLabel(c.nextcloud_account_id)}
            </dd>
          </dl>

          <section class="uk-col items-start gap-2.5">
            <h2 class="text-[15px] font-semibold leading-5">{m.contact_form_label_pgp_keys()}</h2>
            {#if c.keys?.length}
              <ul class="uk-col w-full gap-2">
                {#each c.keys as key, i (i)}
                  <li class="uk-prev">
                    <span class="text-ok"><Icon name="verified" size={16} /></span>
                    <span class="uk-grow">{key.includes('CERTIFICATE') ? m.contact_view_smime_cert() : m.contact_view_pgp_key()}</span>
                    <span class="uk-mono uk-m uk-el max-w-[50%]">{key.replace(/-----[^-]+-----/g, '').trim().slice(0, 48)}</span>
                  </li>
                {/each}
              </ul>
            {:else}
              <p class="uk-s2">{m.contact_view_no_key()}</p>
              <button
                class="uk-btn sml"
                onclick={() => {
                  startEdit()
                  addKey()
                }}
              >
                {m.contact_view_add_key()}
              </button>
            {/if}
          </section>
        </article>
      </div>
    {:else}
      <div class="uk-bar">
        <span class="uk-grow"></span>
        <button class="uk-btn sml q" disabled={saving} onclick={cancelEdit}>{m.contact_form_button_cancel()}</button>
        <button class="uk-btn pri sml" disabled={saving} onclick={saveContact}>
          {saving ? m.contact_form_button_saving() : m.contact_form_button_save()}
        </button>
      </div>
      <div class="uk-scr">
      <div class="uk-doc max-w-[640px]! gap-7!">
        <!-- ── #143: avatar banner (click to upload) ─────────── -->
        <div class="flex items-center gap-4">
          <button
            type="button"
            class="group relative size-20 flex-none overflow-hidden rounded-full"
            title={m.contact_form_avatar_title()}
            aria-label={m.contact_form_avatar_aria()}
            onclick={() => void pickPhoto()}
          >
            <Avatar photo={formAvatarSrc()} displayName={formName || `${formGiven} ${formFamily}`.trim() || '?'} size={80} />
            <span class="absolute inset-0 grid place-items-center bg-black/55 text-xs text-white opacity-0 transition-opacity group-hover:opacity-100 group-focus-visible:opacity-100">
              {m.contact_form_avatar_overlay()}
            </span>
          </button>
          <div class="flex flex-col flex-1 min-w-0">
            <h2 class="uk-el text-[23px] font-semibold leading-[30px]">
              {selectedId === 'new'
                ? m.contact_form_new_heading()
                : formName || `${formGiven} ${formFamily}`.trim() || m.contact_form_no_name()}
            </h2>
            {#if selectedContact}
              <span class="uk-sm uk-m uk-el">
                {m.contact_form_from_account({ account: accountLabel(selectedContact.nextcloud_account_id) })}
              </span>
            {/if}
            {#if selectedPhotoBytes || formPhotoMime}
              <button
                type="button"
                class="uk-btn sml q dng -ml-3 self-start"
                onclick={() => {
                  selectedPhotoBytes = null
                  formPhotoMime = null
                  photoRemoved = true
                }}
              >{m.contact_form_remove_photo()}</button>
            {/if}
          </div>
        </div>

        <!-- ── Personal ──────────────────────────────────────── -->
        <section class="uk-col gap-3.5">
          <h3 class="text-[15px] font-semibold">{m.contact_form_section_personal()}</h3>
          <div class="uk-col gap-3.5">
            <div class="grid grid-cols-2 gap-3">
              <label class="uk-lab">
                <span>{m.contact_form_label_prefix()}</span>
                <input class="uk-fld" bind:value={formPrefix} placeholder={m.contact_form_placeholder_prefix()} />
              </label>
              <label class="uk-lab">
                <span>{m.contact_form_label_suffix()}</span>
                <input class="uk-fld" bind:value={formSuffix} placeholder={m.contact_form_placeholder_suffix()} />
              </label>
            </div>
            <div class="grid grid-cols-2 gap-3">
              <label class="uk-lab">
                <span>{m.contact_form_label_given_name()}</span>
                <input class="uk-fld" bind:value={formGiven} placeholder={m.contact_form_placeholder_given_name()} />
              </label>
              <label class="uk-lab">
                <span>{m.contact_form_label_family_name()}</span>
                <input class="uk-fld" bind:value={formFamily} placeholder={m.contact_form_placeholder_family_name()} />
              </label>
            </div>
            <label class="uk-lab">
              <span>{m.contact_form_label_additional_names()}</span>
              <input class="uk-fld" bind:value={formAdditional} placeholder={m.contact_form_hint_additional_names()} />
            </label>
            <label class="uk-lab">
              <span>{m.contact_form_label_display_name()} <span class="uk-m">({m.contact_form_hint_display_name_auto()})</span></span>
              <input class="uk-fld" bind:value={formName} placeholder={m.contact_form_placeholder_display_name()} />
            </label>
            <label class="uk-lab">
              <span>{m.contact_form_label_nickname()}</span>
              <input class="uk-fld" bind:value={formNickname} placeholder={m.contact_form_placeholder_nickname()} />
            </label>
            <div class="grid grid-cols-2 gap-3">
              <div class="uk-lab">
                <span>{m.contact_form_label_birthday()}</span>
                <DateField ariaLabel={m.contact_form_label_birthday()} bind:value={formBirthday} />
              </div>
              <div class="uk-lab">
                <span>{m.contact_form_label_anniversary()}</span>
                <DateField ariaLabel={m.contact_form_label_anniversary()} bind:value={formAnniversary} />
              </div>
            </div>
            <label class="uk-lab">
              <span>{m.contact_form_label_gender()}</span>
              <input class="uk-fld" bind:value={formGender} placeholder={m.contact_form_placeholder_gender()} />
            </label>
          </div>
        </section>

        <!-- ── Communication ─────────────────────────────────── -->
        <section class="uk-col gap-3.5">
          <h3 class="text-[15px] font-semibold">{m.contact_form_section_communication()}</h3>
          <div class="uk-col gap-3.5">
            <div class="uk-col gap-2">
              <span class="uk-sm uk-s2">{m.contact_form_label_emails()}</span>
              {#each formEmails as email, i (i)}
                <div class="flex items-center gap-2">
                  <div class="w-28 shrink-0">
                    <Select bind:value={email.kind} options={emailKindOptions} />
                  </div>
                  <input
                    class="uk-fld flex-1"
                    type="email"
                    bind:value={email.value}
                    placeholder="jane@example.com"
                  />
                  <button
                    type="button"
                    class="uk-ib d"
                    aria-label={m.contact_form_button_remove()}
                    title={m.contact_form_button_remove()}
                    onclick={() => removeEmail(i)}
                  ><Icon name="trash" size={16} /></button>
                </div>
              {/each}
              <button type="button" class="uk-btn sml self-start" onclick={addEmail}><Icon name="plus" size={16} />{m.contact_form_button_add_email()}</button>
            </div>

            <div class="uk-col gap-2">
              <span class="uk-sm uk-s2">{m.contact_form_label_phones()}</span>
              {#each formPhones as phone, i (i)}
                <div class="flex items-center gap-2">
                  <div class="w-28 shrink-0">
                    <Select bind:value={phone.kind} options={phoneKindOptions} />
                  </div>
                  <input
                    class="uk-fld flex-1"
                    bind:value={phone.value}
                    placeholder="+1 555 0100"
                  />
                  <button
                    type="button"
                    class="uk-ib d"
                    aria-label={m.contact_form_button_remove()}
                    title={m.contact_form_button_remove()}
                    onclick={() => removePhone(i)}
                  ><Icon name="trash" size={16} /></button>
                </div>
              {/each}
              <button type="button" class="uk-btn sml self-start" onclick={addPhone}><Icon name="plus" size={16} />{m.contact_form_button_add_phone()}</button>
            </div>

            <div class="uk-col gap-2">
              <span class="uk-sm uk-s2">{m.contact_form_label_impp()}</span>
              {#each formImpp as im, i (i)}
                <div class="flex items-center gap-2">
                  <div class="w-32 shrink-0">
                    <Select bind:value={im.kind} options={imppKindOptions} />
                  </div>
                  <input
                    class="uk-fld flex-1"
                    bind:value={im.value}
                    placeholder={m.contact_form_placeholder_impp()}
                  />
                  <button
                    type="button"
                    class="uk-ib d"
                    aria-label={m.contact_form_button_remove()}
                    title={m.contact_form_button_remove()}
                    onclick={() => removeImpp(i)}
                  ><Icon name="trash" size={16} /></button>
                </div>
              {/each}
              <button type="button" class="uk-btn sml self-start" onclick={addImpp}><Icon name="plus" size={16} />{m.contact_form_button_add_impp()}</button>
            </div>
          </div>
        </section>

        <!-- ── Work ─────────────────────────────────────────── -->
        <section class="uk-col gap-3.5">
          <h3 class="text-[15px] font-semibold">{m.contact_form_section_work()}</h3>
          <div class="uk-col gap-3.5">
            <div class="grid grid-cols-2 gap-3">
              <label class="uk-lab">
                <span>{m.contact_form_label_organization()}</span>
                <input class="uk-fld" bind:value={formOrg} placeholder={m.contact_form_placeholder_organization()} />
              </label>
              <label class="uk-lab">
                <span>{m.contact_form_label_job_title()}</span>
                <input class="uk-fld" bind:value={formTitle} placeholder={m.contact_form_placeholder_job_title()} />
              </label>
            </div>
            <label class="uk-lab">
              <span>{m.contact_form_label_role()} <span class="uk-m">({m.contact_form_hint_role()})</span></span>
              <input class="uk-fld" bind:value={formRole} placeholder={m.contact_form_placeholder_role()} />
            </label>
            <div>
              <span class="uk-sm uk-s2 mb-1.5 block">{m.contact_form_label_categories()}</span>
              <!-- Chips matching the read-only view's category
                   pills, with an inline X per chip to remove —
                   same pattern as the languages chip list below. -->
              {#if formCategories.length > 0}
                <div class="flex flex-wrap gap-1.5 mb-2">
                  {#each formCategories as cat, i (cat)}
                    <span class="uk-chip pr-1!">
                      {cat}
                      <button
                        type="button"
                        class="uk-ib t size-5!"
                        aria-label={m.contact_form_button_remove()}
                        title={m.contact_form_button_remove()}
                        onclick={() => removeChip(formCategories, i, (next) => (formCategories = next))}
                      ><Icon name="close" size={12} /></button>
                    </span>
                  {/each}
                </div>
              {/if}
              <div class="relative">
                <input
                  class="uk-fld"
                  bind:value={formCategoryDraft}
                  placeholder={m.contact_form_placeholder_chip()}
                  onfocus={() => (categoryFieldFocused = true)}
                  onblur={() => {
                    // Defer the close so a click on a suggestion fires
                    // before the input loses focus and removes it.
                    setTimeout(() => (categoryFieldFocused = false), 120)
                  }}
                  onkeydown={(e) => {
                    if (e.key === 'Enter' || e.key === ',') {
                      e.preventDefault()
                      commitChipDraft(formCategories, formCategoryDraft, (next, draft) => {
                        formCategories = next
                        formCategoryDraft = draft
                      })
                    } else if (e.key === 'Escape') {
                      categoryFieldFocused = false
                    }
                  }}
                />
                {#if categoryFieldFocused && filteredCategorySuggestions.length > 0}
                  <ul
                    class="uk-menu inset-x-0 mt-1 max-h-48 overflow-y-auto"
                    role="listbox"
                  >
                    {#each filteredCategorySuggestions as suggestion (suggestion)}
                      <li
                        role="option"
                        aria-selected="false"
                        class="uk-mi cursor-pointer"
                        onmousedown={(e) => {
                          // mousedown beats blur — if we waited for click
                          // the input would have already closed the popover.
                          e.preventDefault()
                          formCategories = [...formCategories, suggestion]
                          formCategoryDraft = ''
                        }}
                      >{suggestion}</li>
                    {/each}
                  </ul>
                {/if}
              </div>
            </div>
          </div>
        </section>

        <!-- ── Address & Web ────────────────────────────────── -->
        <section class="uk-col gap-3.5">
          <h3 class="text-[15px] font-semibold">{m.contact_form_section_address_web()}</h3>
          <div class="uk-col gap-3.5">
            <div class="uk-col gap-2">
              <span class="uk-sm uk-s2">{m.contact_form_label_addresses()}</span>
              {#each formAddresses as addr, i (i)}
                <div class="uk-card uk-col gap-2 overflow-visible! p-3">
                  <div class="uk-r justify-between">
                    <div class="w-32 shrink-0">
                      <Select bind:value={addr.kind} options={addressKindOptions} />
                    </div>
                    <button
                      type="button"
                      class="uk-ib d"
                      aria-label={m.contact_form_button_remove()}
                      title={m.contact_form_button_remove()}
                      onclick={() => removeAddress(i)}
                    ><Icon name="trash" size={16} /></button>
                  </div>
                  <AddressSuggestField
                    street={addr.street}
                    enabled={geocodingEnabled}
                    placeholder={m.contact_form_placeholder_street()}
                    onstreetchange={(v) => {
                      addr.street = v
                    }}
                    onpick={(parts) => {
                      addr.street = parts.street
                      addr.locality = parts.locality
                      addr.region = parts.region
                      addr.postal_code = parts.postal_code
                      addr.country = parts.country
                    }}
                  />
                  <div class="grid grid-cols-2 gap-2">
                    <input class="uk-fld" bind:value={addr.locality} placeholder={m.contact_form_placeholder_city()} />
                    <input class="uk-fld" bind:value={addr.region} placeholder={m.contact_form_placeholder_region()} />
                  </div>
                  <div class="grid grid-cols-2 gap-2">
                    <input class="uk-fld" bind:value={addr.postal_code} placeholder={m.contact_form_placeholder_postal()} />
                    <input class="uk-fld" bind:value={addr.country} placeholder={m.contact_form_placeholder_country()} />
                  </div>
                </div>
              {/each}
              <button type="button" class="uk-btn sml self-start" onclick={addAddress}><Icon name="plus" size={16} />{m.contact_form_button_add_address()}</button>
            </div>

            <div class="uk-col gap-2">
              <span class="uk-sm uk-s2">{m.contact_form_label_websites()}</span>
              {#each formWebsites as site, i (i)}
                <div class="flex items-center gap-2">
                  <input
                    class="uk-fld flex-1"
                    type="url"
                    bind:value={site.value}
                    placeholder="https://example.com"
                  />
                  <button
                    type="button"
                    class="uk-ib d"
                    aria-label={m.contact_form_button_remove()}
                    title={m.contact_form_button_remove()}
                    onclick={() => removeWebsite(i)}
                  ><Icon name="trash" size={16} /></button>
                </div>
              {/each}
              <button type="button" class="uk-btn sml self-start" onclick={addWebsite}><Icon name="plus" size={16} />{m.contact_form_button_add_website()}</button>
            </div>
          </div>
        </section>

        <!-- ── Encryption (#57) ─────────────────────────────── -->
        <section class="uk-col gap-3.5">
          <h3 class="text-[15px] font-semibold">{m.contact_form_section_encryption()}</h3>
          <div class="uk-col gap-3.5">
            <div class="uk-col gap-2">
              <span class="uk-sm uk-s2">{m.contact_form_label_pgp_keys()}</span>
              {#each formKeys as key, i (i)}
                <div class="flex items-start gap-2">
                  <textarea
                    class="uk-fld uk-mono flex-1"
                    rows="4"
                    bind:value={key.value}
                    placeholder={m.contact_form_placeholder_pgp_key()}
                  ></textarea>
                  <button
                    type="button"
                    class="uk-ib d"
                    aria-label={m.contact_form_button_remove()}
                    title={m.contact_form_button_remove()}
                    onclick={() => removeKey(i)}
                  ><Icon name="trash" size={16} /></button>
                </div>
              {/each}
              <button type="button" class="uk-btn sml self-start" onclick={addKey}><Icon name="plus" size={16} />{m.contact_form_button_add_pgp_key()}</button>
              <p class="uk-sm uk-m text-pretty">
                {m.contact_form_hint_pgp_keys()}
              </p>
            </div>
          </div>
        </section>

        <!-- ── Other ────────────────────────────────────────── -->
        <section class="uk-col gap-3.5">
          <h3 class="text-[15px] font-semibold">{m.contact_form_section_other()}</h3>
          <div class="uk-col gap-3.5">
            <div>
              <span class="uk-sm uk-s2 mb-1.5 block">{m.contact_form_label_languages()}</span>
              <div class="flex flex-wrap gap-1.5 mb-2">
                {#each formLanguages as lang, i (lang)}
                  <span class="uk-chip pr-1!">
                    {lang}
                    <button
                      type="button"
                      class="uk-ib t size-5!"
                      aria-label={m.contact_form_button_remove()}
                      title={m.contact_form_button_remove()}
                      onclick={() => removeChip(formLanguages, i, (next) => (formLanguages = next))}
                    ><Icon name="close" size={12} /></button>
                  </span>
                {/each}
              </div>
              <input
                class="uk-fld"
                bind:value={formLanguageDraft}
                placeholder={m.contact_form_placeholder_languages()}
                onkeydown={(e) => {
                  if (e.key === 'Enter' || e.key === ',') {
                    e.preventDefault()
                    commitChipDraft(formLanguages, formLanguageDraft, (next, draft) => {
                      formLanguages = next
                      formLanguageDraft = draft
                    })
                  }
                }}
                onblur={() => {
                  // Commit on blur too — a value typed without
                  // pressing Enter shouldn't look lost.  Save has
                  // its own draft fold-in as the safety net (#522).
                  commitChipDraft(formLanguages, formLanguageDraft, (next, draft) => {
                    formLanguages = next
                    formLanguageDraft = draft
                  })
                }}
              />
            </div>
            <label class="uk-lab">
              <span>{m.contact_form_label_timezone()}</span>
              <input
                class="uk-fld"
                bind:value={formTimezone}
                placeholder={m.contact_form_placeholder_timezone()}
              />
            </label>
            <label class="uk-lab">
              <span>{m.contact_form_label_notes()}</span>
              <textarea
                class="uk-fld"
                rows="3"
                bind:value={formNote}
                placeholder={m.contact_form_placeholder_notes()}
              ></textarea>
            </label>
          </div>
        </section>

        {#if selectedId === 'new'}
          <div class="grid grid-cols-2 gap-3">
            <label class="uk-lab">
              <span>{m.contact_form_label_account()}</span>
              <Select
                bind:value={formAccountId}
                options={accounts.map((a) => ({
                  value: a.id,
                  label: a.display_name ?? a.username,
                }))}
                onchange={() => onAccountChange()}
              />
            </label>
            <label class="uk-lab">
              <span>{m.contact_form_label_addressbook()}</span>
              <Select
                value={formAddressbookUrl}
                options={(addressbooksByAccount[formAccountId] ?? []).map((b) => ({
                  value: b.path,
                  label: b.display_name ?? b.name,
                }))}
                onchange={(v) => onAddressbookChange(v)}
              />
            </label>
          </div>
        {/if}

        {#if formError}
          <div class="uk-note err" role="alert"><span class="uk-tx">{formError}</span></div>
        {/if}
      </div>
      </div>
    {/if}
  </section>
</main>

{#if openMenuFor}
  {const list = $derived(mailingLists.find((l) => l.id === openMenuFor))}
  {#if list && list.source !== 'team'}
    <div
      class="uk-menu fixed! z-60!"
      style="top: {menuTop}px; left: {menuLeft}px"
      role="menu"
      tabindex="-1"
      onmousedown={(e) => e.stopPropagation()}
      onkeydown={(e) => {
        if (e.key === 'Escape') openMenuFor = null
      }}
    >
      <!-- Whether it comes up while typing a recipient -->
      <button
        class="uk-mi"
        role="menuitemcheckbox"
        aria-checked={!list.hiddenFromAutocomplete}
        onclick={() => {
          openMenuFor = null
          if (list.source === 'category') void toggleCategoryAsList(list.name, !list.hiddenFromAutocomplete)
          else void toggleMailingListHidden(list.id, list.hiddenFromAutocomplete)
        }}
      >
        <span class="uk-grow">{m.mailing_lists_suggest()}</span>
        {#if !list.hiddenFromAutocomplete}<Icon name="check" size={16} />{/if}
      </button>
      <div class="uk-ms"></div>
      <button
        class="uk-mi"
        role="menuitem"
        onclick={() => {
          openMenuFor = null
          startRenameMailingList(list)
        }}
      >
        {m.mailing_lists_rename()}
      </button>
      <button class="uk-mi" role="menuitem" onclick={() => openEmojiPickerAtMenu(list)}>
        {list.emoji ? m.mailing_lists_emoji_change() : m.mailing_lists_emoji_set()}
      </button>
      {#if list.emoji}
        <button
          class="uk-mi"
          role="menuitem"
          onclick={() => {
            openMenuFor = null
            void pickMailingListEmoji(list, null)
          }}
        >
          {m.mailing_lists_emoji_remove()}
        </button>
      {/if}
      <button
        class="uk-mi d"
        role="menuitem"
        onclick={() => {
          openMenuFor = null
          if (list.source === 'category') void deleteCategory(list.name)
          else void deleteManualMailingList(list.id, list.name)
        }}
      >
        {list.source === 'category' ? m.contact_groups_delete() : m.mailing_lists_delete()}
      </button>
    </div>
  {/if}
{/if}
{#if emojiPickerFor}
  {const pickerList = $derived(mailingLists.find((l) => l.id === emojiPickerFor))}
  {#if pickerList}
    <!-- svelte-ignore a11y_click_events_have_key_events -->
    <div
      class="uk-menu fixed! min-w-0! p-0!"
      style="top: {emojiPickerTop}px; left: {emojiPickerLeft}px;"
      role="menu"
      tabindex="-1"
      onclick={(e) => e.stopPropagation()}
      onmousedown={(e) => e.stopPropagation()}
      {@attach keepOnScreen}
    >
      <EmojiPicker
        value={pickerList.emoji}
        onclose={() => (emojiPickerFor = null)}
        onpick={(emoji) => void pickMailingListEmoji(pickerList, emoji)}
      />
    </div>
  {/if}
{/if}

<!-- New mailing list modal — name + emoji avatar.  Mirrors the
     calendar create modal's shape so the UX feels consistent. -->
{#if newListForm}
  <div
    class="uk-veil dim"
    role="dialog"
    aria-modal="true"
    tabindex="-1"
    onmousedown={(e) => { if (e.target === e.currentTarget) newListForm = null }}
  >
    <div class="uk-dlg max-h-[min(85vh,var(--uk-dlg-h))] overflow-y-auto">
      <h2 class="uk-h2">{m.mailing_lists_new()}</h2>
      <label class="uk-lab" for="new-ml-name">
      <span>{m.mailing_lists_new_name()}</span>
      <!-- svelte-ignore a11y_autofocus -->
      <input
        id="new-ml-name"
        type="text"
        class="uk-fld"
        placeholder={m.mailing_lists_new_name_placeholder()}
        bind:value={newListForm.name}
        disabled={newListBusy}
        autofocus
        onkeydown={(e) => {
          if (e.key === 'Enter' && newListForm?.name.trim()) {
            e.preventDefault()
            void commitNewMailingList()
          } else if (e.key === 'Escape') {
            e.preventDefault()
            newListForm = null
          }
        }}
      />
      </label>
      <div class="uk-lab">
        <span>{m.mailing_lists_new_emoji()}</span>
        <EmojiPicker value={newListForm.emoji} autofocus={false} widthClass="w-full" onpick={(emoji) => (newListForm!.emoji = emoji)} />
      </div>
      {#if newListError}
        <div class="uk-note err" role="alert"><span class="uk-tx">{newListError}</span></div>
      {/if}
      <div class="uk-r justify-end">
        <button class="uk-btn q" disabled={newListBusy} onclick={() => (newListForm = null)}>{m.contacts_view_list_cancel()}</button>
        <button class="uk-btn pri" disabled={newListBusy || !newListForm.name.trim()} onclick={() => void commitNewMailingList()}>
          {newListBusy ? m.contacts_view_list_creating() : m.contacts_view_list_create()}
        </button>
      </div>
    </div>
  </div>
{/if}

{#if importForm}
  {const form = $derived(importForm)}
  <FileImportDialog
    title={m.contact_import_title()}
    intro={m.contact_import_intro()}
    fileName={form.path ? importFileName(form.path) : ''}
    ready={!!form.path && !!form.addressbookUrl}
    busy={importBusy}
    error={importError}
    result={importReport
      ? {
          summary: m.contact_import_summary({
            imported: importReport.imported,
            total: importReport.total,
            skipped: importReport.skipped_duplicates,
          }),
          errors: importReport.errors,
        }
      : undefined}
    onpickfile={() => void pickImportFile()}
    onrun={() => void runImport()}
    onclose={() => (importForm = null)}
  >
    <div class="grid grid-cols-2 gap-3">
      <div class="uk-lab">
        <span>{m.contact_import_label_account()}</span>
        <Select
          class="w-full"
          ariaLabel={m.contact_import_label_account()}
          value={form.accountId}
          options={accounts.map((a) => ({ value: a.id, label: a.display_name ?? a.username }))}
          onchange={(v) => void setImportAccount(v)}
        />
      </div>
      <div class="uk-lab">
        <span>{m.contact_import_label_addressbook()}</span>
        <Select
          class="w-full"
          ariaLabel={m.contact_import_label_addressbook()}
          value={form.addressbookUrl}
          options={(addressbooksByAccount[form.accountId] ?? []).map((b) => ({ value: b.path, label: b.display_name ?? b.name }))}
          onchange={(v) => onImportAddressbookChange(v)}
        />
      </div>
    </div>
  </FileImportDialog>
{/if}

<!-- A group is the category in the cards of its members, so it needs at
     least one. -->
{#if groupForm}
  {const form = $derived(groupForm)}
  <div
    class="uk-veil dim"
    role="dialog"
    aria-modal="true"
    aria-label={m.contact_groups_new()}
    tabindex="-1"
    onmousedown={(e) => {
      if (e.target === e.currentTarget) groupForm = null
    }}
    {@attach closeOnEscape(() => (groupForm = null))}
  >
    <div class="uk-dlg max-h-[min(80vh,var(--uk-dlg-h))]">
      <h3 class="uk-h2">{m.contact_groups_new()}</h3>
      <label class="uk-lab">
        <span>{m.contact_groups_new_prompt()}</span>
        <!-- svelte-ignore a11y_autofocus -->
        <input class="uk-fld" bind:value={form.name} autofocus />
      </label>
      <SearchInput bind:value={form.query} placeholder={m.contacts_view_search_placeholder()} />
      <div class="uk-scr -mx-2 min-h-[160px]!">
        {#each contacts.filter((c) => c.display_name.toLowerCase().includes(form.query.trim().toLowerCase())) as c (c.id)}
          {const picked = $derived(form.picked.includes(c.id))}
          <button
            class="uk-mi min-h-11!"
            role="checkbox"
            aria-checked={picked}
            onclick={() => (form.picked = picked ? form.picked.filter((id) => id !== c.id) : [...form.picked, c.id])}
          >
            <span class={['uk-cb', picked && 'y']}><Icon name="check" size={14} /></span>
            <Avatar photo={contactPhotoSrc(c)} displayName={c.display_name} size={28} />
            <span class="uk-grow uk-el">{c.display_name || m.contact_form_no_name()}</span>
          </button>
        {/each}
      </div>
      <div class="uk-r justify-end">
        <button class="uk-btn q" onclick={() => (groupForm = null)}>{m.contacts_view_list_cancel()}</button>
        <button class="uk-btn pri" disabled={!form.name.trim() || form.picked.length === 0 || saving} onclick={() => void createCategory()}>
          {m.contact_groups_create()}
        </button>
      </div>
    </div>
  </div>
{/if}
