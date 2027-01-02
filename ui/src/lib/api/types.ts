/**
 * Placeholder aliases for the backend DTOs referenced by the generated
 * command wrappers (#473).
 *
 * Every alias is `any` for now: the refactor's first goal is compile-
 * checked command names and argument keys, not full payload typing.
 * Tighten these incrementally — replace an alias with a real interface
 * whenever you touch code that consumes it, the same lazy-migration
 * rule the i18n catalogue uses.
 */

/**
 * Backend `unkai_core::models::Account` (typed for real in #534 —
 * the accountsStore extraction touches every consumer). Keys are
 * snake_case: the Rust struct has no serde rename. Fields the Rust
 * side marks `#[serde(default)]` are optional here so setup-wizard
 * call sites can submit partial objects; on the way *out* of the
 * backend they are always present (`Option` fields as `null`).
 */
export interface Account {
  id: string
  display_name: string
  email: string
  imap_host: string
  imap_port: number
  smtp_host: string
  smtp_port: number
  use_jmap?: boolean
  jmap_url?: string | null
  /** Rich-HTML signature (#248); legacy plain text still occurs. */
  signature?: string | null
  /** "Folder name contains X → icon Y" rules for the Sidebar. */
  folder_icons?: FolderIconRule[]
  /** Per-folder icon overrides, full folder path → emoji. */
  folder_icon_overrides?: Record<string, string>
  /** User-trusted TLS leaf certs for this account's servers. */
  trusted_certs?: TrustedCert[]
  /** Optional emoji shown before the account (#115). */
  emoji?: string | null
  /** Display order in the sidebar; lower = top (#115). */
  sort_order?: number
  /** Human's full name for the From: header (#115). */
  person_name?: string | null
  /** Display-only hint that a PGP key is imported (#57). */
  pgp_key_fingerprint?: string | null
  /** Display-only hint that an S/MIME identity is imported (#338). */
  smime_cert_fingerprint?: string | null
}
/** What a mail file holds (#658). */
export interface MailFileContents {
  format: 'pst' | 'ost'
  /** Name stored inside the file, if any. */
  title: string | null
  size: number
  folders: MailFileFolder[]
  /** Folders that are there but can't be read. */
  unreadableFolders: number
}
/** Parents always come before their subfolders. */
export interface MailFileFolder {
  id: number
  parent: number | null
  name: string
  kind: 'mail' | 'contact' | 'event' | 'task' | 'note' | 'other'
  itemCount: number
}
export interface MailImportRequest {
  /** Chosen by the caller, for progress events and cancelling. */
  importId: string
  path: string
  /** Subfolders are only copied if they are listed too. */
  folders: number[]
  /** Keep an archive with this name. */
  archiveName: string | null
  /** Copy the mail into an account. */
  account: {
    accountId: string
    /** Folder for all the mail; `null` sorts it into the account's own. */
    folder: string | null
  } | null
  /** Add the contacts to this address book. */
  contacts: {
    ncId: string
    url: string
    /** `AddressbookSummary.name`, not the name users see. */
    name: string
  } | null
  /** Add the events to this calendar. */
  calendarId: string | null
  /** Add the tasks to this list. */
  taskListId: string | null
  /** Add the notes to this Nextcloud account. */
  notesAccountId: string | null
}
export interface MailImportReport {
  archive: Account | null
  /** The mail that went into an account. */
  upload: ImportUploadReport | null
  contacts: ImportUploadReport | null
  events: ImportUploadReport | null
  tasks: ImportUploadReport | null
  notes: ImportUploadReport | null
  /** Messages read from the file. */
  imported: number
  /** Items that don't belong in their folder, such as deleted contacts
   *  between deleted mail. */
  skipped: number
  failed: number
  missingAttachments: number
}
export interface ImportUploadReport {
  uploaded: number
  /** Skipped, because the target already had them. */
  alreadyThere: number
  refused: number
  /** Why it ended early, or the reason for the last refusal. */
  error: string | null
  /** `false` if it ended early.  What was uploaded stays. */
  complete: boolean
}
/** `done` and `total` start over with each stage. */
export interface MailImportProgress {
  importId: string
  stage: 'read' | 'contacts' | 'events' | 'tasks' | 'notes' | 'upload'
  /** Name of the folder being copied. */
  folder: string
  done: number
  total: number
}
/** An import in the background.  Ended ones stay listed until they are
 *  dismissed; one cancelled before it kept anything disappears. */
export type MailImportJob = {
  importId: string
  fileName: string
  /** The account that gets the mail, if any. */
  accountId: string | null
  cancelled: boolean
} & (
  | { state: 'waiting' }
  | { state: 'running'; progress: MailImportProgress }
  | { state: 'done'; report: MailImportReport }
  | { state: 'failed'; error: string }
)
/** One entry of `Account.folder_icons`. */
export interface FolderIconRule {
  keyword: string
  icon: string
}
export type AddressbookSummary = any
export type AppSettings = any
export type AttachmentPreviewView = any
export type AttendeeAvailability = any
export type CalendarEvent = any
export type CalendarEventInput = any
/** Which part of a repeating event a change applies to. */
export type SeriesScope = 'this' | 'following' | 'all'
export type CalendarSummary = any
export type Contact = any
export type ContactCategoryView = any
export type ContactGroupView = any
export type ContactInput = any
export type ContactPhoto = any
export type CustomTheme = any
export type DatabaseStatusView = any
export type DiscoveredAccount = any
export type DraftReplaceSource = any
export type Email = any
export type EmailEnvelope = any
export type FidoStatusView = any
export type FileEntry = any
export type Folder = any
export type GeocodeResult = any
/**
 * Backend `ImportCalendarReport` (#518) — summary of an `.ics` file
 * import. Typed for real because the import dialog renders every
 * field. Keys are snake_case: the Rust struct has no serde rename.
 */
export interface ImportCalendarReport {
  /** VEVENTs found in the file before dedup / write attempts. */
  total: number
  imported: number
  skipped_duplicates: number
  /** Per-entry failure reasons (recurrence exceptions, write errors). */
  errors: string[]
}
/**
 * Backend `ImportContactsReport` (#484) — summary of a contact file
 * import. Typed for real because the import dialog renders every
 * field. Keys are snake_case: the Rust struct has no serde rename.
 */
export interface ImportContactsReport {
  /** Entries found in the file before dedup / write attempts. */
  total: number
  imported: number
  skipped_duplicates: number
  /** Per-entry failure reasons (unusable rows, write errors). */
  errors: string[]
}
/**
 * Backend `InlineImageView` (#471) — one `cid:`-referenceable image
 * part with its bytes. Typed for real rather than aliased to `any`
 * because the renderer matches on every field.
 */
export interface InlineImagePart {
  partId: number
  /** RFC 2392 Content-ID without angle brackets, when the part had one. */
  contentId: string | null
  filename: string
  mime: string
  base64: string
}
export type InviteSummary = any
/** Mirrors `unkai_commands::mail::LinkVerdict`. */
export interface LinkVerdict {
  url: string
  /** `'unknown'`: not listed, but the local list is missing or too
   *  old to call the link safe.  `'off'`: the master toggle is off. */
  verdict: 'safe' | 'unsafe' | 'unknown' | 'off'
  threat: string | null
  tags: string | null
  exact: boolean
}
/** A mail the user wants to be reminded of. */
export interface MessageReminder {
  account_id: string
  folder: string
  uid: number
  subject: string
  /** Unix seconds. */
  remind_at: number
}
export type LoginFlowInit = any
export type MailingListView = any
export type McpServerStatus = any
export type McpToolView = any
export type NextcloudAccount = any
/** One Nextcloud form as the Forms view / Compose see it — mirrors
 *  the Rust `NextcloudFormRow` (#572). */
export interface NextcloudFormRow {
  nc_id: string
  id: number
  hash: string
  title: string
  description: string
  /** `0` active, `1` closed, `2` archived. */
  state: number
  /** Unix seconds; `0` = never expires. */
  expires: number
  /** Unix seconds; `0` when unknown. */
  created: number
  last_updated: number
  submission_count: number | null
  /** Recipient-facing link; `null` until a link share exists. */
  public_url: string | null
  edit_url: string
  results_url: string
}
export type NextcloudGroupView = any
export type NextcloudMapsCapability = any
export type NextcloudShareResult = any
export type NextcloudShareRow = any
export type NextcloudUserLookup = any
export type Note = any
export type OutboxRowDto = any
export type OutboxSourceRef = any
export type OutgoingEmail = any
export type ParticipantSource = any
export type PgpKeyStatus = any
export type PgpPublicKeyDto = any
/** Where an address has its mail over JMAP. */
export interface JmapServer {
  url: string
  /** Ask the user first: DNS named a server outside of the mail domain. */
  confirm: boolean
}
export interface ProbedCert {
  host: string
  /** What the server presented, its own certificate first. */
  chain: { der: number[]; sha256: string }[]
}
/**
 * Backend `unkai_store::profiles::ProfileMeta` (#534). A profile is
 * a fully separate storage universe (own `cache.db`, own SQLCipher
 * key, own settings); this is only what the picker and management
 * UI need before a profile's DB is open.
 */
export interface Profile extends ProfileIdentity {
  /** UUID; doubles as directory name + keychain suffix. */
  id: string
  /** RFC 3339 timestamps (chrono `DateTime<Utc>`). */
  created_at: string
  last_used_at: string
}
/** What the user enters about a profile. */
export interface ProfileIdentity {
  name: string
  icon: ProfileIcon
  /** Behind the icon in the taskbar, as `#rrggbb`; `null` follows the
   *  accent of the theme. */
  color: string | null
}
/**
 * A profile's picker icon: a user-chosen emoji, or the name of one
 * of the registered `IconName`s in `Icon.svelte`. Serde tags the
 * Rust enum as `{ kind, value }` with snake_case variant names.
 */
export type ProfileIcon =
  | { kind: 'emoji'; value: string }
  | { kind: 'named'; value: string }
export type ProviderPreset = any
/** The answered mail, or only the account that had the draft of the
 *  answer. */
export type RepliedTo =
  | { accountId: string; folder: string; uid: number; kind: string }
  | { accountId: string }
export type SavedDraft = any
export type SearchFilters = any
export type SearchHit = any
export type SearchScope = any
export type SentReceiptStatus = any
export type SettingsSyncStateView = any
export type SmimeCertDto = any
export type SmimeCertStatus = any
/**
 * Backend `unkai_store::profiles::StartupMode` (#534) — which
 * profile(s) the app opens at launch. Serde tags the Rust enum as
 * `{ mode, id? }` with snake_case variant names; only `fixed`
 * carries content: the pinned profile-id list (#552; the backend
 * still parses pre-#552 files where `id` was a single string, but
 * always serves the list shape).
 */
export type StartupMode =
  | { mode: 'fixed'; id: string[] }
  | { mode: 'last_used' }
  | { mode: 'all' }
export type SyncCalendarsReport = any
export type SyncContactsReport = any
export type SyncStatus = any
export type TalkRoom = any
export type Task = any
export type TaskList = any
/**
 * Backend `unkai_core::models::TrustedCert` — one TLS leaf cert the
 * user explicitly trusted for an account. Typed alongside `Account`
 * (#534) since the account row embeds the list.
 */
export interface TrustedCert {
  /** Raw DER bytes as a JSON byte array (Rust `Vec<u8>`). */
  der: number[]
  /** SHA-256 fingerprint, lowercase hex with `:` separators. */
  sha256: string
  host: string
  /** Unix epoch seconds when the cert was trusted. */
  added_at: number
}
/** Mirrors `unkai_commands::mail::UrlhausError` — what the link-check
 *  key / refresh commands reject with. */
export type UrlhausErrorCode =
  | 'no_key'
  | 'invalid_key'
  | 'key_rejected'
  | 'offline'
  | 'server_error'
  | 'bad_data'
  | 'keychain'
  | 'storage'
/** Mirrors `unkai_commands::mail::LinkCheckStatusView`. */
export interface UrlhausStatus {
  totalUrls: number
  /** ISO timestamp, `null` when the list was never downloaded. */
  lastRefreshedAt: string | null
  lastError: UrlhausErrorCode | null
  hasKey: boolean
  /** `false` while unlisted links get the `'unknown'` verdict. */
  usable: boolean
}
export type WipePolicyView = any

/** An attachment uploaded for the viewer. */
export interface ViewerFile {
  url: string
  tempPath: string
}
