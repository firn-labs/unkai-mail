<script lang="ts">
  /**
   * AccountSettings — displays and manages configured email accounts.
   *
   * Shows a list of all accounts with options to remove them or
   * add new ones. This is accessible from the sidebar's settings
   * area and lets users manage their accounts after initial setup.
   */

  import * as api from './api'
  import { looksLikeCertError, mergeTrustedCerts, toTrustedCerts } from './certTrust'
  import { probeCertificates, type MailServers } from './probeCertificates'
  import { serverOrigin } from './serverUrl'
  import JmapServerFields from './JmapServerFields.svelte'
  import type { Account, FolderIconRule, ProbedCert } from './api'
  import { accountsStore, changeAccount } from './accountsStore.svelte'
  import { isNextcloudSource } from './ncSources'
  import ArchivesSettings from './ArchivesSettings.svelte'
  import NextcloudSettings from './NextcloudSettings.svelte'
  import ProfilesSettings from './ProfilesSettings.svelte'
  import SecuritySettings from './SecuritySettings.svelte'
  import AiSettings from './AiSettings.svelte'
  import UpdatesSettings from './UpdatesSettings.svelte'
  import EmojiPicker from './EmojiPicker.svelte'
  import Icon, { type IconName } from './Icon.svelte'
  import Select from './Select.svelte'
  import RichTextEditor from './RichTextEditor.svelte'
  import EncryptionSettings from './EncryptionSettings.svelte'
  import SmimeSettings from './SmimeSettings.svelte'
  import {
    openSignatureEditorInStandaloneWindow,
    SIGNATURE_POPOUT_CLOSED_EVENT,
    SIGNATURE_UPDATED_EVENT,
  } from './standaloneSignatureEditorWindow'
  import Toggle from './Toggle.svelte'
  import PasswordInput from './PasswordInput.svelte'
  import LinkCheckSettings from './LinkCheckSettings.svelte'
  import {
    STOCK_THEMES,
    applyTheme,
    type ThemeMode,
    type ThemeOption,
  } from './theme'
  import {
    applyUiScale,
    effectiveScale,
    MAX_UI_SCALE,
    MIN_UI_SCALE,
    UI_SCALE_STEP,
  } from './uiScale'
  import { changeAppSettings, changedFields } from './appSettings'
  import { formatError } from './errors'
  import { m } from '../paraglide/messages'
  import { getLocale, locales } from '../paraglide/runtime'
  import { LOCALE_LABELS } from './i18n/localeLabels'
  import {
    downloadBundle,
    getSyncState,
    ncProbeBundle,
    ncRestoreBundle,
    notifySettingsChanged,
    setSyncTarget,
    uploadBundle,
    type SettingsSyncStateView,
  } from './settingsBundle'
  import {
    listTrustedSenders,
    removeTrustedSender,
  } from './trustedSenders'

  /** Drives the "Restart required" prompt that appears after
   *  the user picks a new locale (#190).  Paraglide reads its
   *  active locale exactly once at process start (from the
   *  localStorage pin → navigator.language → baseLocale chain),
   *  so a runtime switch can't fully take effect without a
   *  fresh process.  Showing the prompt lets the user decide
   *  whether to relaunch immediately or wait until next time
   *  they open the app. */
  let restartPromptOpen = $state(false)
  /** Snapshot of the locale that's active *right now* in the
   *  running process.  We compare against this when deciding
   *  whether to surface the restart prompt — picking the
   *  language that's already running is a no-op and shouldn't
   *  nag the user. */
  const initialLocale = getLocale()

  // ── Types ───────────────────────────────────────────────────
  // The `Account` / `TrustedCert` / `FolderIconRule` mirrors of the
  // Rust structs moved to `api/types.ts` (#534) — the shared
  // accountsStore means every consumer needs the same shape.

  // ── Category navigation (#131) ──────────────────────────────
  // Settings used to be one long scroll; #131 split it into the
  // categories users actually look for.  The nav lives in a
  // left column and `activeCategory` gates which section block
  // renders so each panel stays focused.
  export type SettingsCategory =
    | 'general'
    | 'profiles'
    | 'design'
    | 'mail'
    | 'archives'
    | 'calendar'
    | 'nextcloud'
    | 'security'
    | 'ai'
    | 'backup'
    | 'updates'

  // ── Props ───────────────────────────────────────────────────
  interface Props {
    onclose: () => void         // Go back to the inbox view
    onaddaccount: () => void    // Switch to the setup wizard to add another account
    /** Open the mail import wizard (#658). */
    onaddarchive: () => void
    /** Show the mail an import brought in. */
    onopenimported: (target: { archiveId?: string; accountId?: string }) => void
    /** An archive was renamed or removed. */
    onarchiveschanged: () => void | Promise<void>
    /** Notify the parent (App.svelte) whenever app-wide preferences
        change so it can keep its cached snapshot — and the theme
        `$effect` it drives — in sync. Optional so callers that don't
        care about live updates aren't forced to handle it. */
    onappprefschanged?: (prefs: AppSettings) => void
    /** Notify the parent when the set of mail accounts changes
        (currently: an account was removed) so the IconRail avatars
        and the active-account selection update immediately, without
        waiting for the Settings panel to close (#421). Mirrors
        `onnextcloudchanged` below. */
    onaccountschanged?: () => void
    /** Notify the parent when the connected Nextcloud accounts (or
        their capabilities) change so the IconRail can refresh its
        integration icons immediately, without waiting for the
        Settings panel to close (#318). */
    onnextcloudchanged?: () => void
    /** Restart the guided welcome tour (#420).  The parent owns the
        tour overlay (it spans the whole shell, not just Settings)
        and switches back to the inbox first so the tour's anchors
        are mounted. */
    onreplaytour?: () => void
    /** Which settings category the panel is currently showing.
        Lifted to the parent (#318) so that a remount of Settings
        — e.g. the user clicks a freshly-revealed Nextcloud
        integration icon, looks at it, then comes back to Settings
        — preserves the category instead of snapping to General. */
    activeCategory?: SettingsCategory
  }
  let {
    onclose,
    onaddaccount,
    onaddarchive,
    onopenimported,
    onarchiveschanged,
    onaccountschanged,
    onappprefschanged,
    onnextcloudchanged,
    onreplaytour,
    activeCategory = $bindable('general'),
  }: Props = $props()
  interface CategoryEntry {
    id: SettingsCategory
    label: string
    icon: IconName
  }
  // `cloud` from set v3 covers Nextcloud cleanly; Design still
  // borrows `share-links` since the family has no
  // theme/palette glyph yet.
  const CATEGORIES: CategoryEntry[] = [
    { id: 'general', label: m.settings_general_category(), icon: 'settings' },
    // #534 — browser-style profiles: separate storage universes in
    // one install.  `group` reads as "several people / identities"
    // without adding a new SVG to the icon family.  Placed right
    // under General: profiles frame everything below them (every
    // other category's settings live *inside* a profile).
    { id: 'profiles', label: m.settings_profiles_category(), icon: 'group' },
    { id: 'design', label: m.settings_design_category(), icon: 'design-palette' },
    { id: 'mail', label: m.settings_mail_category(), icon: 'email-envelope' },
    // #658 — importing mail files and the archives made from them.
    { id: 'archives', label: m.settings_archives_title(), icon: 'import-mail' },
    { id: 'calendar', label: m.rail_calendar(), icon: 'calendar' },
    { id: 'nextcloud', label: 'Nextcloud', icon: 'cloud' },
    { id: 'security', label: m.settings_security_category(), icon: 'lock' },
    // #439 — the local MCP interface for the user's own AI
    // agents (BYO model).  Localized from day one per the lazy
    // paraglide migration rule — it's a brand-new string.
    { id: 'ai', label: m.settings_ai_category(), icon: 'ai' },
    // #168 — the page where the user manages local export +
    // Nextcloud-recovery sync.  The `sync` glyph (two arrows in a
    // loop) communicates "this is the page where state moves
    // back and forth between machines" better than a generic
    // archive icon.
    { id: 'backup', label: m.settings_backup_category(), icon: 'sync' },
    // #229 — the in-app updater.  `download` (arrow into a tray)
    // reads as "something arrives here"; the rail's update badge
    // deep-links straight to this page.  Last in the nav: like
    // Backup it's about the install, not the mail.
    { id: 'updates', label: m.settings_updates_category(), icon: 'download' },
  ]

  // ── State ───────────────────────────────────────────────────
  // The account list lives in the shared `accountsStore` (#534) —
  // this panel and App.svelte read the same reactive array, so an
  // in-place edit here (signature, emoji, sort order) reaches the
  // IconRail without a callback round-trip.  `error` folds the
  // store's load failure together with this panel's own mutation
  // failures so the template's single error slot shows both.
  const accounts = $derived(accountsStore.list)
  const loading = $derived(accountsStore.loading)
  let mutationError = $state('')
  const error = $derived(mutationError || accountsStore.error)

  // ── App-wide preferences (Issue #16) ────────────────────────
  // Mirrors the Rust `AppSettings` struct. A missing/failing load
  // falls back to the Rust-side defaults — we never render with a
  // null form state.
  interface AppSettings {
    minimize_to_tray: boolean
    background_sync_enabled: boolean
    background_sync_interval_secs: number
    notifications_enabled: boolean
    start_minimized: boolean
    theme_name: string
    theme_mode: ThemeMode
    mail_html_white_background: boolean
    auto_load_remote_images: boolean
    auto_advance_after_remove: boolean
    /** #334 — when off, the MailList renders every envelope as
     *  its own row instead of bundling reply chains under one
     *  conversation head with an expand chevron.  Default on. */
    conversation_view_enabled: boolean
    /** #165 master toggle for the URLhaus link checker.
     *  Off → no pills, no click interception, refresh worker
     *  sleeps.  On (default) → links in rendered email show
     *  green / red safety pills and unsafe clicks confirm.
     *  Always present once `loadAppSettings` returns (the Rust
     *  side serialises it with a default), so the type is
     *  required even though older bundle files may lack it. */
    link_check_enabled: boolean
    default_calendar_id: string | null
    /** Reminders for events that carry a meeting URL (Talk /
     *  Zoom / Meet / Teams / Jitsi / …).  #203 renamed from
     *  `talk_reminder_enabled`; backend keeps the old name as
     *  a serde alias so existing user configs still load. */
    meeting_reminders_enabled: boolean
    /** Reminders for events *without* a meeting URL (#203).
     *  Independent toggle so the two streams can be muted
     *  separately. */
    calendar_reminders_enabled: boolean
    /** When true, a meeting reminder firing at "now" (≤1 min
     *  lead) opens the meeting URL straight away instead of
     *  showing the popup.  Off by default (#203 follow-up). */
    auto_open_meetings: boolean
    autostart_enabled: boolean
    /** User-imported Skeleton themes (#132 tier 2). */
    custom_themes?: CustomThemeRow[]
    /** App-icon style slug — drives the tray, window titlebar and
     *  taskbar icon. Picker lives in Settings → Design. */
    logo_style?: string
    /** #191 manual UI-scale (0.7 .. 1.5). */
    ui_scale?: number
    /** #191 when true, scale is auto-derived from screen width. */
    ui_scale_auto?: boolean
    /** #190 BCP-47 locale tag for the display language. */
    ui_locale?: string
    /** #190 when true, the locale follows `navigator.language`. */
    ui_locale_auto?: boolean
    /** #280 master toggle for the EventEditor's location
     *  autocomplete + inline map preview.  Off (default) keeps
     *  Location as a plain text input that never leaves the
     *  device; on opts the user into Nominatim queries and
     *  OpenStreetMap tile loads.  Non-optional because the Rust
     *  side serialises a default value on `get_app_settings`. */
    location_geocoding_enabled: boolean
    /** #259 follow-up — override URL for forward-geocoding.
     *  Empty string = use the public default
     *  (`https://nominatim.openstreetmap.org`).  Self-hosters
     *  can point this at their own Nominatim instance. */
    nominatim_base_url: string
    /** #260 — when true, a `mail://` click in a note routes
     *  through the main view-switch so the inbox lands on that
     *  message.  When false (default) the click opens a
     *  standalone reader window and the Notes view stays put.
     *  Optional because older settings bundles won't carry the
     *  key. */
    notes_mail_open_in_view?: boolean
    /** #416 — response policy for incoming read-receipt requests
     *  (RFC 8098): `'never'` suppresses the banner and sends
     *  nothing, `'ask'` (default) prompts per message, `'always'`
     *  sends automatically on display.  Non-optional because the
     *  Rust side serialises a default. */
    mdn_response_mode: 'never' | 'ask' | 'always'
    /** #574 — where a document clicked in Share Links opens:
     *  `'popout'` (default) is an in-app window on the Nextcloud
     *  viewer, `'desktop'` downloads a copy and opens it with the
     *  OS default app.  Non-optional because the Rust side
     *  serialises a default. */
    share_open_mode: 'popout' | 'desktop'
  }
  interface CustomThemeRow {
    id: string
    label: string
    description?: string
    path: string
  }

  let appSettings = $state<AppSettings>({
    minimize_to_tray: true,
    background_sync_enabled: true,
    background_sync_interval_secs: 300,
    notifications_enabled: true,
    start_minimized: false,
    theme_name: 'cerberus',
    theme_mode: 'system',
    mail_html_white_background: true,
    auto_load_remote_images: false,
    auto_advance_after_remove: true,
    conversation_view_enabled: true,
    link_check_enabled: true,
    default_calendar_id: null,
    meeting_reminders_enabled: true,
    calendar_reminders_enabled: true,
    auto_open_meetings: false,
    autostart_enabled: false,
    custom_themes: [],
    logo_style: 'storm',
    ui_scale: 1.0,
    ui_scale_auto: true,
    ui_locale: '',
    ui_locale_auto: true,
    location_geocoding_enabled: false,
    nominatim_base_url: '',
    notes_mail_open_in_view: false,
    mdn_response_mode: 'ask',
    share_open_mode: 'popout',
  })

  /** The default Nominatim base URL — surfaced in the settings
   *  field's placeholder and as the value the Reset button
   *  restores.  Mirrors `geocode::DEFAULT_NOMINATIM_BASE_URL`
   *  on the Rust side.  We keep the constant local rather than
   *  fetching it via IPC because it's stable, public, and
   *  changing it would be a breaking change in any case. */
  const DEFAULT_NOMINATIM_BASE_URL = 'https://nominatim.openstreetmap.org'

  // ── Trusted senders (#295) ──────────────────────────────────
  // Mirrors the localStorage allow-list maintained by
  // `trustedSenders.ts`.  Loaded once on mount and refreshed
  // after each remove — the list is small (typically a handful
  // of entries) so a full re-read is cheaper than threading a
  // subscription through.
  let trustedSenders = $state<string[]>([])
  $effect(() => {
    trustedSenders = listTrustedSenders()
  })
  function onRemoveTrustedSender(addr: string) {
    removeTrustedSender(addr)
    trustedSenders = listTrustedSenders()
  }

  // ── Logo / app-icon picker (Issue #X) ───────────────────────
  // Each entry is one slug the Rust side knows: the image source
  // is the `unkai-logo://localhost/<id>` URI scheme (registered
  // in main.rs) which streams the embedded PNG bytes back as a
  // plain image response. Click → invoke `set_logo_style`, which
  // hot-swaps the running tray + window icon and persists the
  // pick to `app_settings.json`.
  interface LogoStyle {
    id: string
    label: string
    swatchTone: string  // bg-tailwind class for the underline accent
  }
  const LOGO_STYLES: LogoStyle[] = [
    // v1 — atmospheric set
    { id: 'storm',             label: m.settings_design_icon_storm(),            swatchTone: 'bg-blue-500' },
    { id: 'dawn',              label: m.settings_design_icon_dawn(),             swatchTone: 'bg-orange-400' },
    { id: 'mint',              label: m.settings_design_icon_mint(),             swatchTone: 'bg-emerald-400' },
    { id: 'sky',               label: m.settings_design_icon_sky(),              swatchTone: 'bg-sky-400' },
    { id: 'twilight',          label: m.settings_design_icon_twilight(),         swatchTone: 'bg-violet-500' },
    { id: 'monochrome-black',  label: m.settings_design_icon_monochrome_black(),     swatchTone: 'bg-slate-900' },
    { id: 'monochrome-white',  label: m.settings_design_icon_monochrome_white(),     swatchTone: 'bg-slate-200' },
    // v2 — elemental set
    { id: 'copper',            label: m.settings_design_icon_copper(),           swatchTone: 'bg-orange-700' },
    { id: 'forest',            label: m.settings_design_icon_forest(),           swatchTone: 'bg-green-700' },
    { id: 'midnight',          label: m.settings_design_icon_midnight(),         swatchTone: 'bg-indigo-900' },
    { id: 'ocean',             label: m.settings_design_icon_ocean(),            swatchTone: 'bg-cyan-600' },
    { id: 'rose',              label: m.settings_design_icon_rose(),             swatchTone: 'bg-rose-500' },
    { id: 'slate',             label: m.settings_design_icon_slate(),            swatchTone: 'bg-slate-500' },
    { id: 'sunset',            label: m.settings_design_icon_sunset(),           swatchTone: 'bg-orange-500' },
  ]
  let logoSaving = $state(false)

  async function pickLogoStyle(id: string) {
    if (logoSaving || appSettings.logo_style === id) return
    logoSaving = true
    try {
      await api.settings.setLogoStyle({ style: id })
      appSettings.logo_style = id
      onappprefschanged?.({ ...appSettings })
    } catch (e) {
      console.warn('set_logo_style failed', e)
    } finally {
      logoSaving = false
    }
  }

  /** Picker rows — stock themes plus the user's imports.  Driven
   *  by `appSettings.custom_themes` so a fresh import / remove
   *  triggers Svelte's reactivity automatically (the previous
   *  Proxy-based `THEMES` export couldn't, because it was a
   *  plain module-level mutable). */
  const pickerThemes = $derived<ThemeOption[]>([
    ...STOCK_THEMES,
    ...((appSettings.custom_themes ?? []).map((t) => ({
      id: t.id,
      label: t.label,
      description: t.description ?? m.theme_imported(),
      custom: true,
    }))),
  ])

  // Calendar list for the "default calendar" picker.  Loaded
  // lazily once on mount alongside the other app settings.
  // Empty list = no Nextcloud connected yet → setting is hidden.
  interface CalendarRow {
    id: string
    nextcloud_account_id: string
    display_name: string
    color: string | null
    last_synced_at: string | null
    hidden?: boolean
    /** CalDAV-derived read-only flag (#236).  The default-
     *  calendar picker still lists these so the user can pick
     *  a shared calendar as their default, but EventEditor's
     *  create-mode picker filters them out and falls back to
     *  the first writable calendar. */
    read_only?: boolean
  }
  let calendarsForPicker = $state<CalendarRow[]>([])
  let prefsSaveStatus = $state<'' | 'saving' | 'saved' | 'error'>('')
  let checkNowBusy = $state(false)

  // ── Backup & Sync (#168) ─────────────────────────────────────
  // State for the Backup & Sync category panel.  The dropdown
  // shows every connected NC account so the user can pick which
  // one becomes the recovery destination, mirrored by a per-row
  // toggle on the Nextcloud category.
  interface NcOption {
    id: string
    label: string
  }
  let ncOptions = $state<NcOption[]>([])
  let syncState = $state<SettingsSyncStateView>({ targetNcId: null, pending: false })
  /** Status string surfaced under the Download / Upload buttons.
   *  Mirrors the `prefsSaveStatus` pattern but with longer-lived
   *  messages (we want the user to see "Saved to /tmp/foo.json"
   *  for a few seconds, not flash through "saved" → ""). */
  let backupStatus = $state<{ kind: 'idle' | 'busy' | 'done' | 'error'; msg: string }>(
    { kind: 'idle', msg: '' },
  )
  function showBackupStatus(kind: 'busy' | 'done' | 'error', msg: string) {
    backupStatus = { kind, msg }
    if (kind !== 'busy') {
      setTimeout(() => {
        if (backupStatus.kind === kind && backupStatus.msg === msg) {
          backupStatus = { kind: 'idle', msg: '' }
        }
      }, 4000)
    }
  }

  async function loadSyncState() {
    try {
      syncState = await getSyncState()
    } catch (e) {
      console.warn('get_settings_sync_state failed', e)
    }
  }
  async function loadNcOptions() {
    try {
      const accs = await api.nextcloud.getNextcloudAccounts()
      // The settings bundle lives on Nextcloud WebDAV — generic-DAV
      // and local sources (#413) can't be backup targets.
      ncOptions = accs
        .filter(isNextcloudSource)
        .map((a) => ({
          id: a.id,
          label: a.display_name || `${a.username} @ ${new URL(a.server_url).hostname}`,
        }))
    } catch (e) {
      console.warn('loadNcOptions failed', e)
      ncOptions = []
    }
  }
  async function onSyncTargetChange(next: string | null) {
    try {
      await setSyncTarget(next)
      await loadSyncState()
    } catch (e) {
      console.warn('setSyncTarget failed', e)
    }
  }
  async function onDownloadClick() {
    showBackupStatus('busy', m.signature_status_saving())
    try {
      const path = await downloadBundle()
      if (path) showBackupStatus('done', m.settings_backup_saved_to({ path }))
      else backupStatus = { kind: 'idle', msg: '' }
    } catch (e: any) {
      showBackupStatus('error', formatError(e))
    }
  }
  async function onUploadClick() {
    if (
      !confirm(
        m.settings_backup_import_confirm(),
      )
    )
      return
    showBackupStatus('busy', m.settings_backup_importing())
    try {
      const path = await uploadBundle()
      if (path) {
        showBackupStatus('done', m.settings_backup_imported())
        await loadAppSettings()
        await loadAccounts()
      } else {
        backupStatus = { kind: 'idle', msg: '' }
      }
    } catch (e: any) {
      showBackupStatus('error', formatError(e))
    }
  }
  async function onRestoreFromNcClick() {
    if (!syncState.targetNcId) return
    if (
      !confirm(
        m.settings_backup_restore_confirm(),
      )
    )
      return
    showBackupStatus('busy', m.settings_backup_restoring())
    try {
      await ncRestoreBundle(syncState.targetNcId)
      showBackupStatus('done', m.settings_backup_restored())
      await loadAppSettings()
      await loadAccounts()
    } catch (e: any) {
      showBackupStatus('error', formatError(e))
    }
  }

  // ── Load accounts on mount ──────────────────────────────────
  // $effect runs when the component is first rendered (like onMount).
  // We call the Rust backend to get all saved accounts.
  $effect(() => {
    loadAccounts()
    loadAppSettings()
    loadCalendarsForPicker()
    loadSyncState()
    loadNcOptions()
  })

  async function loadCalendarsForPicker() {
    try {
      const accounts = await api.nextcloud.getNextcloudAccounts()
      const all: CalendarRow[] = []
      for (const acc of accounts) {
        try {
          const cs = await api.calendar.getCachedCalendars({
            ncId: acc.id,
          })
          all.push(...cs)
        } catch (e) {
          console.warn('default-calendar picker: get_cached_calendars failed', e)
        }
      }
      calendarsForPicker = all.filter((c) => !c.hidden)
    } catch (e) {
      console.warn('default-calendar picker: get_nextcloud_accounts failed', e)
      calendarsForPicker = []
    }
  }

  /** The settings as last loaded or saved.  Only what the user changed
   *  since is saved, other places write settings too. */
  // svelte-ignore state_referenced_locally
  let savedSettings: AppSettings = $state.snapshot(appSettings)
  function showSettings(fresh: AppSettings) {
    appSettings = fresh
    savedSettings = $state.snapshot(appSettings)
  }

  async function saveChangedSettings() {
    const wanted = $state.snapshot(appSettings)
    const changed = changedFields(savedSettings, wanted)
    await changeAppSettings((s) => Object.assign(s, changed))
    savedSettings = wanted
  }

  async function loadAppSettings() {
    try {
      showSettings(await api.settings.getAppSettings())
    } catch (e: any) {
      console.warn('failed to load app settings', e)
    }
  }

  // Debounced save so dragging the interval field doesn't hammer the
  // disk on every keystroke. 400 ms is imperceptible to the user but
  // easily coalesces a burst of edits.
  let saveTimer: ReturnType<typeof setTimeout> | null = null
  function scheduleSave() {
    prefsSaveStatus = 'saving'
    // Tell the parent immediately so its derived state (notification
    // toggle, theme `$effect`) reacts without waiting for the debounce.
    onappprefschanged?.({ ...appSettings })
    if (saveTimer) clearTimeout(saveTimer)
    saveTimer = setTimeout(async () => {
      try {
        await saveChangedSettings()
        prefsSaveStatus = 'saved'
        // Settings changed → kick the auto-sync worker so a
        // recovery push to the configured Nextcloud (#168)
        // happens in the background.  Fire-and-forget; the
        // helper logs and swallows its own errors.
        void notifySettingsChanged()
        setTimeout(() => {
          if (prefsSaveStatus === 'saved') prefsSaveStatus = ''
        }, 1500)
      } catch (e: any) {
        console.warn('failed to save app settings', e)
        prefsSaveStatus = 'error'
      }
    }, 400)
  }

  /** Toggle "launch on login" and persist the user's choice.
   *  We talk to the OS first because the backend call is the
   *  cross-platform side-effect (XDG entry / LaunchAgent /
   *  registry key); only on its success do we commit the new
   *  bit to AppSettings.  That way a misconfigured environment
   *  (e.g. read-only ~/.config) can't leave us with a checked
   *  box that doesn't actually autostart.  Debug builds skip
   *  the OS write entirely (#577). */
  async function onAutostartToggle(next: boolean) {
    try {
      await api.system.setAutostart(next)
      appSettings.autostart_enabled = next
      scheduleSave()
    } catch (e) {
      console.warn('autostart toggle failed', e)
      // Roll the checkbox state back so the UI matches reality.
      appSettings.autostart_enabled = !next
      prefsSaveStatus = 'error'
    }
  }

  /** Open the OS's default-apps settings page so the user can
   *  pick Unkai as the default handler for .ics / .eml (#254).
   *  Unkai is *eligible* once installed thanks to the
   *  `bundle.fileAssociations` declarations, but on Windows
   *  marking it as the *default* requires user consent in the
   *  Settings panel — programmatic association without the
   *  user clicking through is locked down by Windows for
   *  anti-hijacking reasons.  The Rust command shell-execs the
   *  appropriate OS surface (`ms-settings:defaultapps` /
   *  `~/Library/Preferences` / xdg-mime hint). */
  async function openDefaultAppsSettings() {
    try {
      await api.system.openDefaultAppsSettings()
    } catch (e) {
      alert(m.settings_general_file_assoc_failed({ reason: formatError(e) }))
    }
  }

  /** Reconcile the stored bit against the OS on mount — picks
   *  up the case where the user removed the autostart entry
   *  manually (e.g. via system settings) since the last
   *  launch. */
  $effect(() => {
    void api.system.isAutostartEnabled()
      .then((enabled) => {
        if (enabled !== appSettings.autostart_enabled) {
          appSettings.autostart_enabled = enabled
        }
      })
      .catch((e) => console.warn('autostart isEnabled failed', e))
  })

  // ── Custom theme import (#132 tier 2) ──────────────────────
  // The picker shows an "Import theme…" button next to the
  // Theme heading.  The backend opens the file dialog, copies the
  // file and saves a `CustomTheme` row.  App.svelte's
  // `custom-themes-changed` listener then updates the theme module,
  // so the new entry appears in the picker without a reload.
  let importingTheme = $state(false)
  let themeImportError = $state('')
  async function importCustomTheme() {
    if (importingTheme) return
    importingTheme = true
    themeImportError = ''
    try {
      if (!(await api.settings.importCustomTheme())) return
      // Re-pull the live settings snapshot — the import added
      // a row to `custom_themes`, and the picker reads it via
      // `pickerThemes` $derived.  Without this refresh the new
      // theme would only appear after a full reload.
      await reloadSettingsSnapshot()
    } catch (e) {
      themeImportError = formatError(e)
    } finally {
      importingTheme = false
    }
  }
  async function removeCustomTheme(id: string) {
    if (!confirm(m.settings_design_theme_remove_confirm())) {
      return
    }
    try {
      await api.settings.removeCustomTheme({ id })
      await reloadSettingsSnapshot()
    } catch (e) {
      console.warn('remove_custom_theme failed', e)
    }
  }
  /** Pull the just-saved AppSettings back into `appSettings`
   *  so derived state (the picker list, the From: header, …)
   *  recomputes against the new server-side truth without a
   *  full page reload. */
  async function reloadSettingsSnapshot() {
    try {
      const fresh = await api.settings.getAppSettings()
      showSettings(fresh)
      onappprefschanged?.({ ...fresh })
    } catch (e) {
      console.warn('get_app_settings refresh failed', e)
    }
  }

  /** Theme picker handler — apply the change to the DOM immediately
      so the user sees it before the debounced save fires. We still go
      through `scheduleSave` so the persistence + parent-notify path
      is unchanged. */
  function onThemeChange(name: string, mode: ThemeMode) {
    appSettings.theme_name = name
    appSettings.theme_mode = mode
    applyTheme(name, mode)
    scheduleSave()
  }

  async function runCheckMailNow() {
    checkNowBusy = true
    try {
      await api.mail.checkMailNow()
    } catch (e: any) {
      console.warn('check_mail_now failed', e)
    } finally {
      checkNowBusy = false
    }
  }

  async function loadAccounts() {
    mutationError = ''
    // A load failure surfaces through `accountsStore.error`.
    await accountsStore.load().catch(() => {})
  }

  async function removeAccount(id: string, email: string) {
    // Simple confirmation — in a real app you might use a modal
    if (!confirm(m.account_settings_remove_confirm({ email }))) return

    try {
      await api.accounts.removeAccount({ id })
      // Refresh the list after removal
      await loadAccounts()
      // Tell the shell too (#421) — the IconRail is mounted outside
      // this panel and keeps its own copy of the account list, so
      // without this the deleted account's avatar lingers until the
      // user leaves Settings.
      onaccountschanged?.()
    } catch (e: any) {
      mutationError = formatError(e) || m.account_settings_remove_failed()
    }
  }

  // ── TLS re-trust flow ───────────────────────────────────────
  //
  // The AccountSetup wizard already trusts a self-signed leaf at
  // the moment the account is added, but the trust list is frozen
  // after that. When the user's mail server rotates its cert
  // (Let's-Encrypt-style renewals on a self-signed CA, manual
  // re-issuance, etc.) every IMAP/SMTP connect bombs with
  // "invalid peer certificate: UnknownIssuer" and there's no in-
  // app way to recover — the user's stuck reading nothing.
  //
  // This pair of helpers re-runs the same probe-and-trust dance
  // the wizard uses, against an account that already exists. The
  // probe captures the *full chain* (leaf + intermediates) the
  // server is currently presenting, the user reviews each
  // fingerprint, and on confirm every cert in the chain is
  // added to `account.trusted_certs`. The issuers are included, so a
  // renewal by the user's own CA doesn't need this prompt again.


  /** Probed certificates awaiting confirmation. `null` = no flow open. */
  let trustPrompt = $state<{
    account: Account
    servers: ProbedCert[]
  } | null>(null)
  let trustBusy = $state(false)
  let trustError = $state('')

  /** Asks the servers in the open dialog, which may not be saved yet. */
  async function startRetrust(account: Account, draft: MailServers) {
    trustError = ''
    trustBusy = true
    try {
      const servers = await probeCertificates(draft)
      trustPrompt = { account, servers }
    } catch (e: any) {
      trustError = formatError(e) || m.account_settings_cert_probe_failed()
    } finally {
      trustBusy = false
    }
  }

  async function commitRetrust() {
    if (!trustPrompt || trustBusy) return
    trustBusy = true
    trustError = ''
    try {
      const { id, trusted_certs } = trustPrompt.account
      await changeAccount(id, {
        trusted_certs: mergeTrustedCerts(trusted_certs, toTrustedCerts(trustPrompt.servers)),
      })
      trustPrompt = null
      await loadAccounts()
    } catch (e: any) {
      trustError = formatError(e) || m.account_settings_update_failed()
    } finally {
      trustBusy = false
    }
  }

  function cancelRetrust() {
    trustPrompt = null
    trustError = ''
  }

  // ── Signature editing ───────────────────────────────────────
  // The signature lives directly on the `Account` row. Edits are
  // debounced like the app preferences so dragging through a long
  // textarea doesn't write to disk on every keystroke.
  const sigSaveTimers = new Map<string, ReturnType<typeof setTimeout>>()
  const sigSaveStatus = $state<Record<string, '' | 'saving' | 'saved' | 'error'>>({})

  function onSignatureChange(account: Account, next: string) {
    account.signature = next
    sigSaveStatus[account.id] = 'saving'
    const existing = sigSaveTimers.get(account.id)
    if (existing) clearTimeout(existing)
    sigSaveTimers.set(
      account.id,
      setTimeout(async () => {
        try {
          // The Rust `update_account` takes the full Account record;
          // sending the in-place edited copy is fine because we never
          // mutate fields the user can't edit here (host/port/etc).
          await changeAccount(account.id, { signature: next.trim() || null })
          sigSaveStatus[account.id] = 'saved'
          setTimeout(() => {
            if (sigSaveStatus[account.id] === 'saved') sigSaveStatus[account.id] = ''
          }, 1500)
        } catch (e) {
          console.warn('failed to save signature', e)
          sigSaveStatus[account.id] = 'error'
        }
      }, 400),
    )
  }

  // #314 — popped-out signature editor.  Tracks which accounts
  // currently have a popout window open so we can lock the inline
  // editor (the user otherwise sees two live editors fighting over
  // the same `account.signature`).  Keyed by account id; the popout
  // emits `signature-popout-closed` on close, which clears the flag
  // and re-enables the inline editor.
  const sigPopoutOpen = $state<Record<string, boolean>>({})

  function openSignaturePopout(account: Account) {
    if (sigPopoutOpen[account.id]) return
    sigPopoutOpen[account.id] = true
    void openSignatureEditorInStandaloneWindow({
      accountId: account.id,
      accountLabel:
        account.display_name?.trim() || account.email || account.id,
      initialHtml: account.signature ?? '',
    }).catch((e) => {
      console.warn('openSignatureEditorInStandaloneWindow failed', e)
      // Roll back the lock so the user can retry — keeping it set
      // would leave the inline editor permanently disabled for a
      // window that never actually opened.
      sigPopoutOpen[account.id] = false
    })
  }

  // Listen for save / close events emitted by the popped-out window.
  // Save events keep the inline `account.signature` in sync (so when
  // the user closes the popout the locked editor flashes the final
  // content rather than the stale launch-time snapshot); close events
  // re-enable the inline editor.
  $effect(() => {
    const unlisten: Array<Promise<() => void>> = []

    unlisten.push(
      api.onAppEvent(
        SIGNATURE_UPDATED_EVENT,
        (event) => {
          const acc = accounts.find((a) => a.id === event.payload.accountId)
          if (!acc) return
          acc.signature = event.payload.html.trim() || null
        },
      ),
    )
    unlisten.push(
      api.onAppEvent(SIGNATURE_POPOUT_CLOSED_EVENT, (event) => {
        sigPopoutOpen[event.payload.accountId] = false
      }),
    )

    return () => {
      for (const p of unlisten) {
        void p.then((fn) => fn()).catch(() => {})
      }
    }
  })

  // ── Custom folder icons (Issue #63) ─────────────────────────
  // Each account carries a list of `{keyword, icon}` rules. The
  // sidebar applies them before its built-in icon heuristics. Edits
  // save immediately (no debounce) — the dataset is tiny and each
  // change is the result of an explicit click, not keystroke spam.
  const iconSaveStatus = $state<Record<string, '' | 'saving' | 'saved' | 'error'>>({})
  // svelte-ignore state_referenced_locally
  const iconDrafts = $state<Record<string, { keyword: string; icon: string }>>({})

  /** Make sure every account has a stable draft slot before the
      template tries to `bind:` to it — `bind:` requires a plain
      MemberExpression, so the slot has to exist up-front. Runs as
      an `$effect` so it covers both initial load and any later
      account additions. */
  $effect(() => {
    for (const a of accounts) {
      if (!iconDrafts[a.id]) iconDrafts[a.id] = { keyword: '', icon: '' }
    }
  })

  /** Persist the emoji avatar (#115).  `null` clears it back to
   *  the initials fallback in the IconRail. */
  async function onEmojiChange(account: Account, next: string | null) {
    account.emoji = next
    try {
      await changeAccount(account.id, { emoji: next })
    } catch (e) {
      console.warn('failed to save account emoji', e)
    }
  }
  /** Which account currently has its emoji picker popover open. */
  let emojiPickerForAccount = $state<string | null>(null)
  /** Which account currently has its folder-icon-rule draft
   *  picker open (separate from the avatar picker — both can
   *  coexist on the same account row). */
  let iconDraftPickerFor = $state<string | null>(null)
  $effect(() => {
    if (!iconDraftPickerFor) return
    const onDoc = () => (iconDraftPickerFor = null)
    const handle = setTimeout(() => document.addEventListener('mousedown', onDoc), 0)
    return () => {
      clearTimeout(handle)
      document.removeEventListener('mousedown', onDoc)
    }
  })
  $effect(() => {
    if (!emojiPickerForAccount) return
    const onDoc = () => (emojiPickerForAccount = null)
    const handle = setTimeout(() => document.addEventListener('mousedown', onDoc), 0)
    return () => {
      clearTimeout(handle)
      document.removeEventListener('mousedown', onDoc)
    }
  })

  // ── Editable server settings ────────────────────────────────
  // Inline edit form for IMAP/SMTP host + port + password.
  // Expanded per-account; closed by default so the settings list
  // stays compact.  Drafts are kept in a local map so the user can
  // tweak fields without writing to the Account struct (which
  // would mutate the row above the form).
  // The modal renders against this account; null = closed.
  let serverEditAccount = $state<Account | null>(null)
  let serverDrafts = $state<Record<string, MailServers>>({})
  let serverSaveStatus = $state<Record<string, '' | 'saving' | 'saved' | 'error'>>({})
  let passwordDrafts = $state<Record<string, string>>({})
  let serverSaveError = $state('')

  function openServerEdit(account: Account) {
    serverDrafts[account.id] = {
      imap_host: account.imap_host,
      imap_port: account.imap_port,
      smtp_host: account.smtp_host,
      smtp_port: account.smtp_port,
      // Without an address the account uses IMAP.
      use_jmap: !!account.use_jmap && !!account.jmap_url,
      jmap_url: account.jmap_url ?? '',
    }
    serverSaveError = ''
    passwordDrafts[account.id] = ''
    serverSaveStatus[account.id] = ''
    serverEditAccount = account
  }

  function closeServerEdit() {
    serverEditAccount = null
  }

  // One-shot save: persists hosts/ports through `update_account`
  // and, if the password field is non-empty, rotates the keychain
  // entry through `set_account_password`.  An empty password leaves
  // the existing keychain entry untouched, so the modal doubles as
  // "edit servers only" without forcing the user to retype.
  async function saveConnectionSettings(account: Account) {
    const draft = serverDrafts[account.id]
    if (!draft) return
    serverSaveError = ''
    const jmapServer = serverOrigin(draft.jmap_url)
    if (draft.use_jmap ? !jmapServer : !draft.imap_host.trim() || !draft.smtp_host.trim()) {
      if (draft.use_jmap) serverSaveError = m.account_settings_jmap_server_missing()
      serverSaveStatus[account.id] = 'error'
      return
    }
    serverSaveStatus[account.id] = 'saving'
    if (draft.use_jmap && !(await jmapLoginWorks(account, draft, jmapServer ?? ''))) {
      serverSaveStatus[account.id] = 'error'
      return
    }
    try {
      await changeAccount(account.id, {
        imap_host: draft.imap_host.trim(),
        imap_port: draft.imap_port,
        smtp_host: draft.smtp_host.trim(),
        smtp_port: draft.smtp_port,
        use_jmap: draft.use_jmap,
        jmap_url: jmapServer,
      })

      const newPassword = passwordDrafts[account.id] ?? ''
      if (newPassword) {
        await api.accounts.setAccountPassword({ id: account.id, password: newPassword })
        passwordDrafts[account.id] = ''
      }

      serverSaveStatus[account.id] = 'saved'
      setTimeout(() => {
        if (serverSaveStatus[account.id] === 'saved') serverSaveStatus[account.id] = ''
      }, 1500)
    } catch (e) {
      console.warn('failed to save connection settings', e)
      serverSaveStatus[account.id] = 'error'
    }
  }

  /** Try a JMAP login before saving it. Asks about the certificate if that
   *  is the problem. */
  async function jmapLoginWorks(account: Account, draft: MailServers, jmapUrl: string) {
    // The dialog keeps the account as it was when it opened.
    const { trusted_certs } = accounts.find((a) => a.id === account.id) ?? account
    try {
      await api.accounts.testJmapConnection({
        jmapUrl,
        username: account.email,
        password: passwordDrafts[account.id] || null,
        accountId: account.id,
        trustedCerts: trusted_certs ?? null,
      })
      return true
    } catch (e) {
      serverSaveError = formatError(e)
      if (looksLikeCertError(serverSaveError)) void startRetrust(account, draft)
      return false
    }
  }

  /** Persist the sender (person) name (#115). */
  async function onPersonNameChange(account: Account, raw: string) {
    const next = raw.trim() || null
    account.person_name = next
    try {
      await changeAccount(account.id, { person_name: next })
    } catch (e) {
      console.warn('failed to save sender name', e)
    }
  }

  /** Swap places with the next/previous account in the
   *  display-order ranking.  Re-numbers the affected pair so
   *  ties don't accumulate over time, and updates the local
   *  state immediately so the UI reorders without waiting on
   *  the round-trip. */
  async function moveAccount(account: Account, delta: -1 | 1) {
    const sorted = [...accounts].sort((a, b) => {
      const ao = a.sort_order ?? 0
      const bo = b.sort_order ?? 0
      if (ao !== bo) return ao - bo
      return a.id.localeCompare(b.id)
    })
    const idx = sorted.findIndex((a) => a.id === account.id)
    const target = idx + delta
    if (target < 0 || target >= sorted.length) return
    const other = sorted[target]
    // Re-rank from 0 so ties accumulated from older saves get
    // cleaned up.  Cheap — typical user has 1-3 accounts.
    sorted[idx] = other
    sorted[target] = account
    for (let i = 0; i < sorted.length; i++) {
      const a = sorted[i]
      if ((a.sort_order ?? 0) !== i) {
        a.sort_order = i
        try {
          await changeAccount(a.id, { sort_order: i })
        } catch (e) {
          console.warn('failed to save account sort order', e)
        }
      }
    }
    accountsStore.list = [...sorted]
  }

  async function persistIcons(account: Account, rules: FolderIconRule[]) {
    iconSaveStatus[account.id] = 'saving'
    account.folder_icons = rules
    try {
      await changeAccount(account.id, { folder_icons: rules })
      iconSaveStatus[account.id] = 'saved'
      setTimeout(() => {
        if (iconSaveStatus[account.id] === 'saved') iconSaveStatus[account.id] = ''
      }, 1500)
    } catch (e) {
      console.warn('failed to save folder icons', e)
      iconSaveStatus[account.id] = 'error'
    }
  }

  function addIconRule(account: Account) {
    const draft = iconDrafts[account.id]
    if (!draft) return
    const keyword = draft.keyword.trim()
    const icon = draft.icon.trim()
    if (!keyword || !icon) return
    const rules = [...(account.folder_icons ?? []), { keyword, icon }]
    iconDrafts[account.id] = { keyword: '', icon: '' }
    void persistIcons(account, rules)
  }

  function removeIconRule(account: Account, idx: number) {
    const rules = (account.folder_icons ?? []).filter((_, i) => i !== idx)
    void persistIcons(account, rules)
  }
</script>

{#snippet saveStatus(status: '' | 'saving' | 'saved' | 'error' | undefined)}
  {#if status === 'saving'}
    <span class="text-xs text-surface-400">{m.signature_status_saving()}</span>
  {:else if status === 'saved'}
    <span class="text-xs text-success-500">{m.signature_status_saved()}</span>
  {:else if status === 'error'}
    <span class="text-xs text-error-500">{m.signature_status_error()}</span>
  {/if}
{/snippet}

<div class="h-full flex flex-col bg-surface-50 dark:bg-surface-900">
  <!-- Header bar — shares the integration-view shell vocabulary
       (glass header, h2 semibold, icon-only actions); Settings keeps
       a back affordance as the documented shell exception. -->
  <div class="flex items-center gap-3 px-6 py-3 border-b glass-panel">
    <h2 class="text-xl font-semibold truncate flex-1 min-w-0">{m.settings_title()}</h2>
    <button
      class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center"
      onclick={onclose}
      title={m.settings_back_to_inbox()}
      aria-label={m.settings_back_to_inbox()}
    >
      <Icon name="arrow-left" size={14} />
    </button>
  </div>

  <!-- Content — split into a category nav (left) + active panel
       (right) per #131.  The nav is sticky to the top of the
       scroll container so it stays visible as the right pane
       scrolls inside its own column. -->
  <div class="flex-1 overflow-hidden flex">
    <!-- Category nav.  Single source-of-truth list, keeps order
         identical between mobile-collapse + desktop layouts when
         that comes. -->
    <nav class="w-48 shrink-0 border-r glass-panel overflow-y-auto p-3">
      <ul class="space-y-1">
        {#each CATEGORIES as cat (cat.id)}
          {const active = $derived(activeCategory === cat.id)}
          <li>
            <button
              type="button"
              class="w-full text-left px-3 py-2 rounded-lg text-sm flex items-center gap-2 transition-colors duration-150 ease-out {active
                ? 'bg-primary-500/12 text-primary-500 font-medium ring-1 ring-inset ring-primary-500/30'
                : 'hover:bg-primary-500/10'}"
              onclick={() => (activeCategory = cat.id)}
              aria-current={active ? 'page' : undefined}
            >
              <Icon name={cat.icon} size={16} />
              <span>{cat.label}</span>
            </button>
          </li>
        {/each}
      </ul>
    </nav>

    <!-- Active category's panel — scrolls independently of the
         nav so long sections (the account list) don't push the
         nav off-screen. -->
    <div class="flex-1 overflow-y-auto p-6 max-w-3xl w-full">
    {#if activeCategory === 'general'}
    <!-- App Preferences (Issue #16) — always visible, independent
         of per-account loading state so the user can tweak tray /
         sync / notification behaviour even before adding an account. -->
    <div class="card p-4 bg-surface-100 dark:bg-surface-800 rounded-2xl mb-6">
      <div class="flex items-center justify-between mb-3">
        <h2 class="text-base font-semibold">{m.settings_general_category()}</h2>
        <div class="flex items-center gap-2">
          {@render saveStatus(prefsSaveStatus)}
        </div>
      </div>

      <div class="space-y-3 text-sm">
        <div class="flex items-start gap-3">
          <Toggle
            bind:checked={appSettings.minimize_to_tray}
            label={m.settings_general_minimize_to_tray()}
            onchange={() => scheduleSave()}
          />
          <span>{m.settings_general_minimize_to_tray()}</span>
        </div>

        <div class="flex items-start gap-3">
          <Toggle
            bind:checked={appSettings.start_minimized}
            label={m.settings_general_start_minimized()}
            onchange={() => scheduleSave()}
          />
          <span>{m.settings_general_start_minimized()}</span>
        </div>

        <div class="flex items-start gap-3">
          <Toggle
            checked={appSettings.autostart_enabled}
            label={m.settings_general_autostart()}
            onchange={(v) => void onAutostartToggle(v)}
          />
          <span>
            {m.settings_general_autostart()}
            <span class="block text-xs text-surface-500">
              {m.settings_general_autostart_hint()}
            </span>
          </span>
        </div>

        <div class="flex items-start gap-3">
          <Toggle
            bind:checked={appSettings.auto_advance_after_remove}
            label={m.settings_general_auto_advance()}
            onchange={() => scheduleSave()}
          />
          <span>{m.settings_general_auto_advance()}</span>
        </div>

        <!-- #260 — toggle: when a `mail://` reference inside a
             note is clicked, ON routes through the main view-
             switch so the inbox lands on that message; OFF
             (default) opens a standalone reader window and the
             Notes view stays put. -->
        <div class="flex items-start gap-3">
          <Toggle
            bind:checked={appSettings.notes_mail_open_in_view as boolean}
            label={m.settings_notes_mail_open_in_view_label()}
            onchange={() => scheduleSave()}
          />
          <span>
            {m.settings_notes_mail_open_in_view_label()}
            <span class="block text-xs text-surface-500">
              {m.settings_notes_mail_open_in_view_hint()}
            </span>
          </span>
        </div>

        <!-- #574 — share-open mode.  Same select shape as the
             read-receipts control in the Mail section: the
             in-app viewer (default) mirrors the attachment flow,
             the desktop option is for users whose Nextcloud has
             no Office / viewer apps or who simply prefer their
             local editor. -->
        <label class="flex items-center gap-2">
          <span class="shrink-0">{m.settings_shares_open_mode_label()}</span>
          <Select
            size="sm"
            class="w-65 max-w-full"
            bind:value={appSettings.share_open_mode}
            options={[
              { value: 'popout', label: m.settings_shares_open_mode_popout() },
              { value: 'desktop', label: m.settings_shares_open_mode_desktop() },
            ]}
            onchange={() => scheduleSave()}
          />
        </label>
        <p class="text-xs text-surface-400 -mt-1">
          {m.settings_shares_open_mode_hint()}
        </p>

        <!-- #280 — location autocomplete + inline map preview.
             Off by default because each typed query goes to
             nominatim.openstreetmap.org and the embedded map
             loads tiles from openstreetmap.org — both outside
             the user's Nextcloud trust boundary.  Spelling out
             the dependency in the description lets the user
             make an informed call. -->
        <div class="flex items-start gap-3">
          <Toggle
            bind:checked={appSettings.location_geocoding_enabled}
            label={m.settings_location_geocoding_label()}
            onchange={() => scheduleSave()}
          />
          <div class="flex-1">
            <span>{m.settings_location_geocoding_label()}</span>
            <p class="text-xs text-surface-400 mt-0.5">
              {m.settings_location_geocoding_help()}
            </p>
            <!-- #259 follow-up — Nominatim self-host override.
                 Empty = use the public default; the placeholder
                 surfaces it so the user always knows what
                 they're departing from.  Reset button clears
                 the field, which the backend treats as "fall
                 back to default". -->
            {#if appSettings.location_geocoding_enabled}
              <div class="flex items-center gap-2 mt-2">
                <label class="text-xs text-surface-500 shrink-0" for="nominatim-base-url">
                  {m.settings_nominatim_base_url_label()}
                </label>
                <input
                  id="nominatim-base-url"
                  type="url"
                  class="input flex-1 text-sm py-1 px-2 rounded-lg"
                  placeholder={DEFAULT_NOMINATIM_BASE_URL}
                  bind:value={appSettings.nominatim_base_url}
                  onchange={() => scheduleSave()}
                />
                <button
                  type="button"
                  class="btn btn-sm preset-outlined-surface-500 shrink-0"
                  disabled={appSettings.nominatim_base_url.trim() === ''}
                  onclick={() => {
                    appSettings.nominatim_base_url = ''
                    scheduleSave()
                  }}
                >
                  {m.settings_nominatim_base_url_reset()}
                </button>
              </div>
              <p class="text-xs text-surface-500 mt-1">
                {m.settings_nominatim_base_url_hint()}
              </p>
            {/if}
          </div>
        </div>

        <!-- Display language (#190).  Auto by default — paraglide
             picks from `navigator.language` (the OS-reported
             language) on launch.  The dropdown forces a specific
             locale; flipping it back to "Auto" clears the pin and
             returns to OS-following.  Changes apply live via
             `setLocale` so the user sees the effect immediately. -->
        <div class="flex items-start gap-3">
          <Toggle
            bind:checked={appSettings.ui_locale_auto as boolean}
            label={m.settings_general_language_auto_label()}
            onchange={() => {
              if (appSettings.ui_locale_auto) {
                // Returning to auto — clear the pinned value so
                // paraglide's `preferredLanguage` strategy
                // (`navigator.language`) wins on the next
                // restart.
                appSettings.ui_locale = ''
                try {
                  window.localStorage.removeItem('PARAGLIDE_LOCALE')
                } catch {}
                // Show the restart prompt only when the
                // resolved auto-locale would actually differ
                // from what's running now.
                const wouldBe = (
                  navigator.language || initialLocale
                ).split('-')[0]
                if (wouldBe && wouldBe !== initialLocale) {
                  restartPromptOpen = true
                }
              } else {
                // Switching FROM auto TO manual — pre-fill
                // `ui_locale` (and the localStorage pin) with
                // the locale that's actually running, so the
                // dropdown that's about to appear reflects
                // reality.  Without this the dropdown
                // defaulted to `locales[0]` (English), which
                // matched what was selected only by accident
                // — a German user clicking "English" to
                // confirm wouldn't trigger an `onchange`
                // (browser elides "selected the already-
                // selected option") and the restart prompt
                // never fired.  Pre-filling means picking the
                // same locale is a no-op (correct) and
                // picking a different one always fires the
                // change handler.
                if (!appSettings.ui_locale) {
                  appSettings.ui_locale = initialLocale
                  try {
                    window.localStorage.setItem(
                      'PARAGLIDE_LOCALE',
                      initialLocale,
                    )
                  } catch {}
                }
              }
              scheduleSave()
            }}
          />
          <span>
            {m.settings_general_language_auto_label()}
            <span class="block text-xs text-surface-500">
              {m.settings_general_language_auto_hint()}
            </span>
          </span>
        </div>
        {#if !(appSettings.ui_locale_auto ?? true)}
          <label class="flex items-center gap-2 pt-1 pl-9 text-sm">
            <span class="shrink-0">{m.settings_general_language_label()}</span>
            <Select
              size="sm"
              class="flex-1 max-w-65"
              value={appSettings.ui_locale || (locales as readonly string[])[0]}
              options={locales.map((code) => ({ value: code as string, label: LOCALE_LABELS[code] }))}
              onchange={(v) => {
                appSettings.ui_locale = v
                if ((locales as readonly string[]).includes(v)) {
                  // Pin the localStorage value paraglide reads
                  // at boot.  `setLocale` is the canonical way
                  // but it triggers a reload by default and a
                  // `{#key}` remount otherwise — both had
                  // visible side-effects in earlier attempts;
                  // writing the key directly avoids them.
                  try {
                    window.localStorage.setItem('PARAGLIDE_LOCALE', v)
                  } catch {}
                }
                scheduleSave()
                if (v !== initialLocale) restartPromptOpen = true
              }}
            />
          </label>
          <p class="pl-9 text-xs text-surface-500">
            {m.settings_general_language_hint()}
          </p>
        {/if}

        <!-- File associations (#254).  Unkai is registered as an
             eligible handler for .ics / .eml during install via
             the bundle.fileAssociations entries in
             tauri.conf.json — but on Windows, "eligible" doesn't
             mean "default".  The user has to flip the toggle in
             the OS settings panel themselves; we provide a
             shortcut button instead of asking them to dig
             through Settings → Apps → Default apps by hand. -->
        <div class="pt-2 border-t border-surface-300/40 dark:border-surface-700/40">
          <div class="flex items-start justify-between gap-3">
            <div class="text-sm">
              <div>{m.settings_general_file_assoc_label()}</div>
              <div class="text-xs text-surface-500 mt-0.5">
                {m.settings_general_file_assoc_hint()}
              </div>
            </div>
            <button
              type="button"
              class="btn btn-sm preset-outlined-surface-500 shrink-0 inline-flex items-center gap-1.5"
              onclick={openDefaultAppsSettings}
            >
              <Icon name="open-link" size={14} />
              {m.settings_general_file_assoc_button()}
            </button>
          </div>
        </div>

        <!-- Welcome tour replay (#420).  The tour auto-plays once
             after first-run setup; this is the on-demand path the
             issue asks for ("replay it later from settings"). -->
        <div class="pt-2 border-t border-surface-300/40 dark:border-surface-700/40">
          <div class="flex items-start justify-between gap-3">
            <div class="text-sm">
              <div>{m.settings_general_replay_tour_label()}</div>
              <div class="text-xs text-surface-500 mt-0.5">
                {m.settings_general_replay_tour_hint()}
              </div>
            </div>
            <button
              type="button"
              class="btn btn-sm preset-outlined-surface-500 shrink-0 inline-flex items-center gap-1.5"
              onclick={() => onreplaytour?.()}
            >
              <Icon name="help" size={14} />
              {m.settings_general_replay_tour_button()}
            </button>
          </div>
        </div>
      </div>
    </div>
    {/if}

    {#if activeCategory === 'mail'}
    <!-- Mail-specific preferences: sync cadence + new-mail
         toast.  Account list is rendered by the gated section
         further down. -->
    <div class="card p-4 bg-surface-100 dark:bg-surface-800 rounded-2xl mb-6">
      <div class="flex items-center justify-between mb-3">
        <h2 class="text-base font-semibold">{m.settings_mail_title()}</h2>
        <div class="flex items-center gap-2">
          {@render saveStatus(prefsSaveStatus)}
          <button
            class="btn btn-sm preset-tonal-surface inline-flex items-center justify-center"
            disabled={checkNowBusy}
            onclick={runCheckMailNow}
            title={m.account_settings_check_mail_now_button()}
            aria-label={m.account_settings_check_mail_now_button()}
          >
            <Icon name={checkNowBusy ? 'loading' : 'sync'} size={14} />
          </button>
        </div>
      </div>
      <div class="space-y-3 text-sm">
        <!-- #165 — URLhaus link checker.  When on, unsafe links in
             a rendered email get a red pill and a click on one goes
             through a confirm modal in MailView.  When off, links
             open without interception. -->
        <div class="flex items-start gap-3">
          <Toggle
            bind:checked={appSettings.link_check_enabled}
            label={m.link_check_toggle()}
            onchange={() => scheduleSave()}
          />
          <div class="flex-1">
            <span>{m.link_check_toggle()}</span>
            <p class="text-xs text-surface-400 mt-0.5">
              {m.link_check_description()}
              <a
                href="https://urlhaus.abuse.ch/"
                target="_blank"
                rel="noopener noreferrer"
                class="text-primary-500 underline"
              >{m.link_check_about_link()}</a>
            </p>
            {#if appSettings.link_check_enabled}
              <LinkCheckSettings />
            {/if}
          </div>
        </div>

        <div class="flex items-start gap-3">
          <Toggle
            bind:checked={appSettings.background_sync_enabled}
            label={m.settings_mail_background_sync()}
            onchange={() => scheduleSave()}
          />
          <span>{m.settings_mail_background_sync()}</span>
        </div>

        <label class="flex items-center gap-2 pl-12">
          <span class="text-surface-500">{m.settings_mail_sync_interval()}</span>
          <input
            type="number"
            min="30"
            step="30"
            class="input w-24 text-sm py-1 px-2"
            disabled={!appSettings.background_sync_enabled}
            bind:value={appSettings.background_sync_interval_secs}
            onchange={scheduleSave}
          />
          <span class="text-xs text-surface-400">{m.settings_mail_sync_interval_min()}</span>
        </label>

        <div class="flex items-start gap-3">
          <Toggle
            bind:checked={appSettings.notifications_enabled}
            label={m.settings_mail_notifications()}
            onchange={() => scheduleSave()}
          />
          <span>{m.settings_mail_notifications()}</span>
        </div>

        <!-- #334 — group replies into a single conversation row in
             the MailList.  When off, every envelope renders as its
             own row (the pre-#277 flat-list behaviour).  The cache
             still tracks thread_id either way so flipping back on
             is an immediate re-render with no IMAP traffic. -->
        <div class="flex items-start gap-3">
          <Toggle
            bind:checked={appSettings.conversation_view_enabled}
            label={m.settings_mail_conversation_view_label()}
            onchange={() => scheduleSave()}
          />
          <div>
            <span>{m.settings_mail_conversation_view_label()}</span>
            <p class="text-xs text-surface-400 mt-0.5">
              {m.settings_mail_conversation_view_hint()}
            </p>
          </div>
        </div>

        <!-- #416 — read-receipt response policy (RFC 8098).  A
             receipt tells the sender when you displayed their
             mail, so it sits with the other privacy controls
             (remote images below).  `ask` keeps the per-message
             banner; `always` answers silently; `never` suppresses
             the whole flow. -->
        <label class="flex items-center gap-2">
          <span class="shrink-0">{m.settings_mail_mdn_label()}</span>
          <Select
            size="sm"
            class="w-65 max-w-full"
            bind:value={appSettings.mdn_response_mode}
            options={[
              { value: 'ask', label: m.settings_mail_mdn_ask() },
              { value: 'always', label: m.settings_mail_mdn_always() },
              { value: 'never', label: m.settings_mail_mdn_never() },
            ]}
            onchange={() => scheduleSave()}
          />
        </label>
        <p class="text-xs text-surface-400 -mt-1">
          {m.settings_mail_mdn_hint()}
        </p>

        <!-- Auto-load remote images (#197).  Off by default —
             every loaded remote image is a tracking signal back
             to the sender ("yes, this address is alive and the
             user read it at $time").  When on, the per-message
             "Remote images are blocked" banner is hidden and
             every HTML mail renders with its remote images
             loaded. Per-message "Show images" and per-sender
             trust still work the same way regardless.  Sits
             directly above the trusted-senders list so the two
             remote-image controls read as a pair. -->
        <div class="flex items-start gap-3">
          <Toggle
            bind:checked={appSettings.auto_load_remote_images}
            label={m.settings_mail_remote_images()}
            onchange={() => scheduleSave()}
          />
          <div>
            <span>{m.settings_mail_remote_images()}</span>
            <p class="text-xs text-surface-400 mt-0.5">
              {m.settings_mail_remote_images_hint()}
            </p>
          </div>
        </div>

        <!-- Trusted senders (#295).  Per-sender allow-list driven
             by the "Always show from X" button on the in-message
             blocked-images banner.  Listing the entries here lets
             users review what they've trusted and revoke individual
             addresses without having to reset the whole list. -->
        <div class="pt-2">
          <h3 class="text-sm font-medium mb-1">{m.settings_mail_trusted_title()}</h3>
          <p class="text-xs text-surface-400 mb-2">
            {m.settings_mail_trusted_hint()}
          </p>
          {#if trustedSenders.length === 0}
            <p class="text-xs text-surface-500 italic">
              {m.settings_mail_trusted_empty()}
            </p>
          {:else}
            <ul class="divide-y divide-surface-200 dark:divide-surface-700 rounded-lg border border-surface-200 dark:border-surface-700 max-w-xl">
              {#each trustedSenders as addr (addr)}
                <li class="flex items-center gap-3 px-3 py-2">
                  <span class="flex-1 min-w-0 truncate text-sm font-mono">{addr}</span>
                  <button
                    class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center hover:bg-error-500/15 hover:text-error-500 hover:border-error-500/40"
                    title={m.settings_mail_trusted_remove()}
                    aria-label={m.settings_mail_trusted_remove_label({ address: addr })}
                    onclick={() => onRemoveTrustedSender(addr)}
                  ><Icon name="trash" size={14} /></button>
                </li>
              {/each}
            </ul>
          {/if}
        </div>
      </div>
    </div>
    {/if}

    {#if activeCategory === 'calendar'}
    <!-- Calendar preferences: default calendar + the two
         reminder toggles.  Both belong here because they're
         CalDAV / event-level concerns, not mail-app behaviour. -->
    <div class="card p-4 bg-surface-100 dark:bg-surface-800 rounded-2xl mb-6">
      <div class="flex items-center justify-between mb-3">
        <h2 class="text-base font-semibold">{m.settings_calendar_title()}</h2>
        {@render saveStatus(prefsSaveStatus)}
      </div>
      <div class="space-y-3 text-sm">
        <!-- Meeting reminders — events that carry a join URL
             (Talk / Zoom / Meet / Teams / Jitsi / …).  Same
             flag the Talk-only nudges used pre-#203, just
             generalised to any HTTPS meeting URL. -->
        <div class="flex items-start gap-3">
          <Toggle
            bind:checked={appSettings.meeting_reminders_enabled}
            label={m.settings_calendar_meeting_reminders()}
            onchange={() => scheduleSave()}
          />
          <span>
            {m.settings_calendar_meeting_reminders()}
            <span class="block text-xs text-surface-500">
              {m.settings_calendar_meeting_reminders_hint()}
            </span>
          </span>
        </div>

        <!-- Calendar event reminders — everything *without* a
             meeting URL.  Independent toggle so users who only
             want meeting nudges can mute this without losing
             the meeting stream, and vice-versa. -->
        <div class="flex items-start gap-3">
          <Toggle
            bind:checked={appSettings.calendar_reminders_enabled}
            label={m.settings_calendar_event_reminders()}
            onchange={() => scheduleSave()}
          />
          <span>
            {m.settings_calendar_event_reminders()}
            <span class="block text-xs text-surface-500">
              {m.settings_calendar_event_reminders_hint()}
            </span>
          </span>
        </div>

        <!-- Auto-open meetings (#203 follow-up): when ON, a
             meeting reminder firing at "now" (≤1 min lead, e.g.
             the snooze "At event start" preset) opens the
             meeting URL in the user's default browser straight
             away instead of surfacing the reminder popup.  Off
             by default — the popup is the consistent default
             surface; this is the express-lane shortcut for
             users who'd rather skip the click. -->
        <div class="flex items-start gap-3">
          <Toggle
            bind:checked={appSettings.auto_open_meetings}
            label={m.settings_calendar_auto_open()}
            onchange={() => scheduleSave()}
          />
          <span>
            {m.settings_calendar_auto_open()}
            <span class="block text-xs text-surface-500">
              {m.settings_calendar_auto_open_hint()}
            </span>
          </span>
        </div>

        <!-- Default calendar.  Used by the EventEditor as the
             pre-selected calendar in create-mode, and by the
             RSVP card as the default destination for accepted
             invites.  Hidden when no Nextcloud calendars are
             cached yet. -->
        {#if calendarsForPicker.length > 0}
          <label class="flex items-center gap-2 pt-2">
            <span class="shrink-0">{m.settings_calendar_default()}</span>
            <Select
              size="sm"
              class="flex-1 max-w-[320px]"
              bind:value={appSettings.default_calendar_id}
              options={[
                { value: null, label: m.settings_calendar_default_first() },
                ...calendarsForPicker.map((c) => ({ value: c.id, label: c.display_name })),
              ]}
              onchange={() => scheduleSave()}
            />
          </label>
        {/if}
      </div>
    </div>
    {/if}

    {#if activeCategory === 'design'}
    <!-- Appearance (Issue #17) — theme + light/dark mode picker.
         Changes apply live via `onThemeChange` so the user sees the
         result before navigating away from settings. -->
    <div class="card p-4 bg-surface-100 dark:bg-surface-800 rounded-2xl mb-6">
      <div class="flex items-center justify-between mb-3">
        <h2 class="text-base font-semibold">{m.settings_design_title()}</h2>
      </div>

      <div class="space-y-4 text-sm">
        <div>
          <p class="font-medium mb-2">{m.settings_design_mode()}</p>
          <div class="flex gap-2">
            {#each ['system', 'light', 'dark'] as const as mode}
              <button
                type="button"
                class="btn btn-sm {appSettings.theme_mode === mode
                  ? 'preset-filled-primary-500'
                  : 'preset-outlined-surface-500'}"
                onclick={() => onThemeChange(appSettings.theme_name, mode)}
              >
                {mode === 'system' ? m.settings_design_mode_system() : mode === 'light' ? m.settings_design_mode_light() : m.settings_design_mode_dark()}
              </button>
            {/each}
          </div>
          <p class="text-xs text-surface-400 mt-1">
            {m.settings_design_mode_hint()}
          </p>
        </div>

        <!-- UI scale (#191).  Auto by default — picks a sensible
             multiplier from the screen width on every launch.
             User can override with the slider below; the slider's
             onchange flips `ui_scale_auto` off so subsequent
             launches keep the manual choice instead of snapping
             back to the auto-derived value.  Ctrl+wheel is also
             wired in App.svelte and updates the same setting. -->
        <div>
          <p class="font-medium mb-1">{m.settings_design_scale()}</p>
          <p class="text-xs text-surface-400 mb-2">
            {m.settings_design_scale_hint()}
          </p>
          <label class="flex items-center gap-3 mb-3">
            <Toggle
              bind:checked={appSettings.ui_scale_auto as boolean}
              label={m.settings_design_scale_auto_label()}
              onchange={() => {
                applyUiScale(
                  effectiveScale(
                    appSettings.ui_scale,
                    appSettings.ui_scale_auto,
                  ),
                )
                scheduleSave()
              }}
            />
            <span class="text-sm">
              {m.settings_design_scale_auto()}
              <span class="block text-xs text-surface-500">
                {m.settings_design_scale_auto_hint()}
              </span>
            </span>
          </label>
          <label class="flex items-center gap-3 text-sm">
            <span class="shrink-0 w-16">{m.settings_design_scale_manual()}</span>
            <input
              type="range"
              class="flex-1"
              min={MIN_UI_SCALE}
              max={MAX_UI_SCALE}
              step={UI_SCALE_STEP}
              disabled={appSettings.ui_scale_auto ?? true}
              bind:value={appSettings.ui_scale as number}
              onchange={() => {
                appSettings.ui_scale_auto = false
                applyUiScale(
                  effectiveScale(
                    appSettings.ui_scale,
                    appSettings.ui_scale_auto,
                  ),
                )
                scheduleSave()
              }}
            />
            <span class="font-mono text-xs w-12 text-right">
              {Math.round((appSettings.ui_scale ?? 1) * 100)}%
            </span>
          </label>
        </div>

        <div>
          <div class="flex items-center justify-between mb-2">
            <p class="font-medium">{m.settings_design_theme()}</p>
            <button
              type="button"
              class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center"
              disabled={importingTheme}
              onclick={() => void importCustomTheme()}
              title={m.settings_design_import_theme_button()}
              aria-label={m.settings_design_import_theme_button()}
            ><Icon name={importingTheme ? 'loading' : 'upload'} size={14} /></button>
          </div>
          {#if themeImportError}
            <p class="text-sm text-error-500 mb-2" role="alert">{themeImportError}</p>
          {/if}
          <div class="grid grid-cols-1 sm:grid-cols-2 gap-2">
            {#each pickerThemes as theme (theme.id)}
              {const active = $derived(appSettings.theme_name === theme.id)}
              <div class="relative">
                <button
                  type="button"
                  class="w-full text-left p-3 rounded-lg border transition-colors {active
                    ? 'border-primary-500 bg-primary-500/10'
                    : 'border-surface-300 dark:border-surface-700 hover:bg-primary-500/10'}"
                  onclick={() => onThemeChange(theme.id, appSettings.theme_mode)}
                >
                  <div class="font-medium flex items-center gap-2">
                    <span>{theme.label}</span>
                    {#if theme.custom}
                      <span class="text-[10px] uppercase tracking-wider font-semibold px-1 py-px rounded-sm bg-primary-500/20 text-primary-600 dark:text-primary-300">
                        {m.settings_design_theme_custom()}
                      </span>
                    {/if}
                  </div>
                  <div class="text-xs text-surface-500 mt-0.5">{theme.description}</div>
                </button>
                {#if theme.custom}
                  <button
                    type="button"
                    class="absolute top-1 right-1 w-6 h-6 rounded-sm text-xs text-surface-500 hover:bg-error-500/20 hover:text-error-500"
                    title={m.settings_design_theme_remove()}
                    aria-label={m.settings_design_theme_remove_label({ name: theme.label })}
                    onclick={(e) => {
                      e.stopPropagation()
                      void removeCustomTheme(theme.id)
                    }}
                  >×</button>
                {/if}
              </div>
            {/each}
          </div>
          <p class="text-xs text-surface-400 mt-2">
            {@html m.settings_design_theme_note_html()}
          </p>
        </div>

        <div>
          <p class="font-medium mb-2">{m.settings_design_mail_background()}</p>
          <div class="flex flex-wrap gap-2">
            <button
              type="button"
              class="btn btn-sm {appSettings.mail_html_white_background
                ? 'preset-filled-primary-500'
                : 'preset-outlined-surface-500'}"
              onclick={() => {
                appSettings.mail_html_white_background = true
                scheduleSave()
              }}
            >{m.settings_design_mail_background_white()}</button>
            <button
              type="button"
              class="btn btn-sm {!appSettings.mail_html_white_background
                ? 'preset-filled-primary-500'
                : 'preset-outlined-surface-500'}"
              onclick={() => {
                appSettings.mail_html_white_background = false
                scheduleSave()
              }}
            >{m.settings_design_mail_background_app()}</button>
          </div>
          <p class="text-xs text-surface-400 mt-1">
            {m.settings_design_mail_background_hint()}
          </p>
        </div>


        <!-- App icon picker — swaps the running tray + window
             icon (and Windows taskbar entry, which mirrors the
             window icon) to one of the bundled styles.  The
             `unkai-logo://localhost/<id>` URI scheme serves the
             embedded PNG bytes so each tile previews the actual
             icon, not just a colour swatch. -->
        <div>
          <p class="font-medium mb-1">{m.settings_design_icon()}</p>
          <p class="text-xs text-surface-400 mb-2">
            {m.settings_design_icon_hint()}
          </p>
          <div class="grid grid-cols-3 sm:grid-cols-4 gap-2">
            {#each LOGO_STYLES as style (style.id)}
              {const active = $derived((appSettings.logo_style ?? 'storm') === style.id)}
              <button
                type="button"
                class="flex flex-col items-center gap-1 p-2 rounded-lg border transition-colors {active
                  ? 'border-primary-500 bg-primary-500/10'
                  : 'border-surface-300 dark:border-surface-700 hover:bg-primary-500/10'}"
                disabled={logoSaving}
                aria-pressed={active}
                onclick={() => void pickLogoStyle(style.id)}
                title={m.settings_design_icon_use({ name: style.label })}
              >
                <img
                  src={api.platform.assetUrl(style.id, 'unkai-logo')}
                  alt={m.settings_design_icon_preview({ name: style.label })}
                  class="w-12 h-12 object-contain"
                  loading="lazy"
                />
                <span class="text-xs">{style.label}</span>
                <span class="block w-8 h-1 rounded-full {style.swatchTone}"></span>
              </button>
            {/each}
          </div>
        </div>
      </div>
    </div>
    {/if}

    {#if activeCategory === 'mail'}
    {#if loading}
      <p class="text-surface-500 text-center py-8">{m.account_settings_loading()}</p>

    {:else if error}
      <div class="text-sm text-error-500 p-4 bg-error-500/10 rounded-lg mb-4">
        {error}
      </div>

    {:else if accounts.length === 0}
      <div class="text-center py-12">
        <p class="text-surface-500 mb-4">{m.account_settings_accounts_empty()}</p>
        <button class="btn btn-sm preset-filled-primary-500 inline-flex items-center justify-center gap-1.5" onclick={onaddaccount}>
          <Icon name="add-account" size={14} />
          {m.account_settings_add_account_button()}
        </button>
      </div>

    {:else}
      <!-- Account list — sorted by `sort_order` (#115) so the
           order in this panel matches the IconRail. -->
      {const sortedRows = $derived([...accounts].sort((a, b) => {
        const ao = a.sort_order ?? 0
        const bo = b.sort_order ?? 0
        if (ao !== bo) return ao - bo
        return a.id.localeCompare(b.id)
      }))}
      <div class="space-y-4">
        {#each sortedRows as account, accountIdx (account.id)}
          <!-- #314 — popout trigger rendered inside the inline
               RichTextEditor's `actionsTrailing` slot.  Lives in
               the loop body so it closes over the per-iteration
               `account` and the right account gets popped out
               when the user clicks. -->
          {#snippet signaturePopoutAction()}
            <button
              type="button"
              class="tb"
              title={m.signature_popout_button_title()}
              aria-label={m.signature_popout_button_aria()}
              disabled={sigPopoutOpen[account.id]}
              onclick={() => openSignaturePopout(account)}
            ><Icon name="full-screen" size={18} /></button>
          {/snippet}
          <div class="card p-4 bg-surface-100 dark:bg-surface-800 rounded-2xl">
            <div class="flex items-start justify-between">
              <div class="flex items-start gap-3">
                <!-- Reorder handle: ▲ / ▼ swap places with the
                     neighbouring row.  The sort_order field is
                     persisted via update_account so the IconRail
                     picks up the new order on its next render. -->
                <div class="flex flex-col gap-1 mt-1">
                  <button
                    type="button"
                    class="w-5 h-5 flex items-center justify-center rounded-sm text-surface-500 hover:bg-primary-500/10 disabled:opacity-30"
                    disabled={accountIdx === 0}
                    title={m.account_settings_move_up()}
                    aria-label={m.account_settings_move_up_label()}
                    onclick={() => void moveAccount(account, -1)}
                  >▲</button>
                  <button
                    type="button"
                    class="w-5 h-5 flex items-center justify-center rounded-sm text-surface-500 hover:bg-primary-500/10 disabled:opacity-30"
                    disabled={accountIdx === sortedRows.length - 1}
                    title={m.account_settings_move_down()}
                    aria-label={m.account_settings_move_down_label()}
                    onclick={() => void moveAccount(account, 1)}
                  >▼</button>
                </div>
                <div>
                  <p class="font-semibold">{account.display_name}</p>
                  <p class="text-sm text-surface-500">{account.email}</p>
                  <div class="text-xs text-surface-400 mt-2 space-y-0.5">
                    {#if account.use_jmap && account.jmap_url}
                      <p>JMAP: {account.jmap_url}</p> <!-- i18n-ignore: names of protocols, also the next lines -->
                    {:else}
                      <p>IMAP: {account.imap_host}:{account.imap_port}</p> <!-- i18n-ignore: as above -->
                      <p>SMTP: {account.smtp_host}:{account.smtp_port}</p> <!-- i18n-ignore: as above -->
                    {/if}
                  </div>
                </div>
              </div>
              <div class="flex items-center gap-1">
                <button
                  class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center"
                  title={m.account_settings_connection_title()}
                  aria-label={m.account_settings_connection()}
                  onclick={() => openServerEdit(account)}
                ><Icon name="settings" size={16} /></button>
                <button
                  class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center hover:bg-error-500/15 hover:text-error-500 hover:border-error-500/40"
                  title={m.account_settings_remove()}
                  aria-label={m.account_settings_remove_label({ email: account.email })}
                  onclick={() => removeAccount(account.id, account.email)}
                ><Icon name="trash" size={16} /></button>
              </div>
            </div>

            <!-- Identity fields: emoji avatar + person name (#115). -->
            <div class="mt-4 pt-4 border-t border-surface-200 dark:border-surface-700 grid grid-cols-[auto_1fr] gap-3 items-center">
              <label class="text-sm font-medium" for="emoji-{account.id}">{m.account_settings_emoji()}</label>
              <div class="relative">
                <button
                  id="emoji-{account.id}"
                  type="button"
                  class="input text-lg text-center w-16 px-2 py-1 rounded-lg hover:bg-primary-500/10"
                  aria-label={m.account_settings_emoji_label()}
                  onclick={(e) => {
                    e.stopPropagation()
                    emojiPickerForAccount = emojiPickerForAccount === account.id ? null : account.id
                  }}
                >{account.emoji || '📨'}</button>
                {#if emojiPickerForAccount === account.id}
                  <div
                    class="absolute left-0 top-full mt-1 z-50"
                    role="menu"
                    tabindex="-1"
                    onclick={(e) => e.stopPropagation()}
                    onmousedown={(e) => e.stopPropagation()}
                    onkeydown={(e) => { if (e.key === 'Escape') emojiPickerForAccount = null }}
                  >
                    <EmojiPicker
                      value={account.emoji ?? null}
                      onpick={(emoji) => {
                        emojiPickerForAccount = null
                        void onEmojiChange(account, emoji)
                      }}
                    />
                  </div>
                {/if}
              </div>
              <label class="text-sm font-medium" for="person-{account.id}">{m.account_settings_sender_name()}</label>
              <input
                id="person-{account.id}"
                type="text"
                placeholder={account.display_name}
                value={account.person_name ?? ''}
                onchange={(e) => void onPersonNameChange(account, (e.currentTarget as HTMLInputElement).value)}
                class="input flex-1 text-sm px-3 py-1 rounded-lg"
                aria-label={m.account_settings_sender_name()}
              />
            </div>
            <p class="text-xs text-surface-400 mt-1 ml-1">
              {@html m.account_settings_sender_name_hint_html()}
            </p>

            <div class="mt-4 pt-4 border-t border-surface-200 dark:border-surface-700">
              <div class="flex items-center justify-between mb-1">
                <label class="text-sm font-medium" for="sig-{account.id}">{m.account_settings_signature()}</label>
                {@render saveStatus(sigSaveStatus[account.id])}
              </div>
              <!-- #248 — rich-text signature.  Same Tiptap editor
                   the Compose flow uses, just instantiated in a
                   fixed-height container so it sits cleanly inside
                   the settings panel.  The user can author with
                   bold / italic / lists / images / colours; the
                   HTML output rides through `update_account` →
                   `Account.signature` and Compose's `signatureBlock`
                   passes it through verbatim with the RFC 3676
                   `-- ` separator above.
                   #314 — when the popout window is open for this
                   account we lock the inline editor instead of
                   keeping two live editors over the same field. -->
              {#if sigPopoutOpen[account.id]}
                <div
                  class="signature-editor-shell flex items-center justify-center text-center px-6"
                >
                  <span class="text-sm text-surface-500">
                    {m.signature_popout_locked_banner()}
                  </span>
                </div>
              {:else}
                <div class="signature-editor-shell">
                  <RichTextEditor
                    content={account.signature ?? ''}
                    placeholder={m.signature_popout_placeholder()}
                    onchange={(html) => onSignatureChange(account, html)}
                    actionsTrailing={signaturePopoutAction}
                    actionsTrailingCompact={true}
                  />
                </div>
              {/if}
            </div>

            <!-- Folder icon rules (Issue #63). Match a folder name
                 against a keyword and show the chosen icon next to
                 it in the sidebar. Useful for personal categories
                 ("Bank", "Amazon", a project name) where the IMAP
                 special-use attributes don't help. -->
            <div class="mt-4 pt-4 border-t border-surface-200 dark:border-surface-700">
              <div class="flex items-center justify-between mb-2">
                <span class="text-sm font-medium">{m.account_settings_folder_icons()}</span>
                {@render saveStatus(iconSaveStatus[account.id])}
              </div>

              {#if (account.folder_icons ?? []).length > 0}
                <ul class="space-y-1 mb-2">
                  {#each account.folder_icons ?? [] as rule, i (`${rule.keyword}:${i}`)}
                    <li class="flex items-center gap-2 text-sm">
                      <span class="text-lg w-6 text-center">{rule.icon}</span>
                      <span class="text-surface-500">{m.account_settings_folder_icons_contains()}</span>
                      <span class="font-mono">{rule.keyword}</span>
                      <button
                        type="button"
                        class="ml-auto text-xs text-error-500 hover:underline"
                        onclick={() => removeIconRule(account, i)}
                      >{m.account_settings_folder_icons_remove()}</button>
                    </li>
                  {/each}
                </ul>
              {/if}

              {#if iconDrafts[account.id]}
                <div class="flex gap-2 items-center">
                  <div class="relative">
                    <button
                      type="button"
                      class="input text-lg text-center w-14 px-2 py-1 rounded-lg hover:bg-primary-500/10"
                      aria-label={m.account_settings_folder_icons_icon()}
                      onclick={(e) => {
                        e.stopPropagation()
                        iconDraftPickerFor = iconDraftPickerFor === account.id ? null : account.id
                      }}
                    >{iconDrafts[account.id].icon || '🏦'}</button>
                    {#if iconDraftPickerFor === account.id}
                      <div
                        class="absolute left-0 top-full mt-1 z-50"
                        role="menu"
                        tabindex="-1"
                        onclick={(e) => e.stopPropagation()}
                        onmousedown={(e) => e.stopPropagation()}
                        onkeydown={(e) => { if (e.key === 'Escape') iconDraftPickerFor = null }}
                      >
                        <EmojiPicker
                          value={iconDrafts[account.id].icon || null}
                          allowClear={false}
                          onpick={(emoji) => {
                            iconDrafts[account.id].icon = emoji ?? ''
                            iconDraftPickerFor = null
                          }}
                        />
                      </div>
                    {/if}
                  </div>
                  <input
                    type="text"
                    placeholder={m.account_settings_folder_icons_placeholder()}
                    bind:value={iconDrafts[account.id].keyword}
                    onkeydown={(e) => e.key === 'Enter' && addIconRule(account)}
                    class="input flex-1 text-sm px-3 py-1 rounded-lg"
                    aria-label={m.account_settings_folder_icons_keyword()}
                  />
                  <button
                    type="button"
                    class="btn btn-sm preset-filled-primary-500 inline-flex items-center justify-center"
                    disabled={!iconDrafts[account.id].icon.trim() || !iconDrafts[account.id].keyword.trim()}
                    title={m.account_settings_folder_icon_rule_add_button()}
                    aria-label={m.account_settings_folder_icon_rule_add_button()}
                    onclick={() => addIconRule(account)}
                  ><Icon name="plus" size={14} /></button>
                </div>
              {/if}
              <p class="text-xs text-surface-400 mt-1">
                {m.account_settings_folder_icons_hint()}
              </p>
            </div>

            <!-- End-to-end mail encryption (#57). -->
            <EncryptionSettings
              account={{ id: account.id }}
              oncrypto_changed={() => { void loadAccounts() }}
            />

            <!-- S/MIME (X.509) mail encryption (#338). -->
            <SmimeSettings
              account={{ id: account.id }}
              oncrypto_changed={() => { void loadAccounts() }}
            />
          </div>
        {/each}
      </div>

      <!-- Add another account -->
      <div class="mt-6">
        <button
          class="btn btn-sm preset-filled-primary-500 inline-flex items-center justify-center"
          onclick={onaddaccount}
          title={m.account_settings_add_another_account_button()}
          aria-label={m.account_settings_add_another_account_button()}
        >
          <Icon name="add-account" size={14} />
        </button>
      </div>
    {/if}
    {/if}

    {#if activeCategory === 'archives'}
    <ArchivesSettings
      onadd={onaddarchive}
      onopen={onopenimported}
      onchanged={onarchiveschanged}
    />
    {/if}

    {#if activeCategory === 'nextcloud'}
    <NextcloudSettings {onnextcloudchanged} />
    {/if}

    {#if activeCategory === 'profiles'}
    <ProfilesSettings />
    {/if}

    {#if activeCategory === 'security'}
    <SecuritySettings />
    {/if}

    {#if activeCategory === 'ai'}
    <!-- #439 — AiSettings saves the whole AppSettings struct
         itself; the callback refreshes our copy (and App's) so a
         later debounced save from this panel can't roll the MCP
         fields back to what they were at mount. -->
    <AiSettings
      onsettingschanged={(fresh) => {
        showSettings(fresh as unknown as AppSettings)
        onappprefschanged?.({ ...appSettings })
      }}
    />
    {/if}

    {#if activeCategory === 'updates'}
    <!-- #229 — like AiSettings, the page saves the whole
         AppSettings struct itself; the callback keeps our copy
         (and App's) fresh so this panel's own debounced save
         can't roll the updater fields back. -->
    <UpdatesSettings
      onsettingschanged={(fresh) => {
        showSettings(fresh as unknown as AppSettings)
        onappprefschanged?.({ ...appSettings })
      }}
    />
    {/if}

    {#if activeCategory === 'backup'}
      <!-- Issue #168: Backup & Sync.
           Two surfaces in one panel:
             1. Local — Download / Upload settings.json via the OS
                file dialog.  Cross-machine portable; users can
                stash a copy in their own backup pipeline.
             2. Nextcloud — pick a connected NC, the worker keeps
                /Unkai Mail/settings/settings.json fresh.  Used
                for first-launch recovery on a new install. -->
      <section class="space-y-6">
        <header>
          <h2 class="text-xl font-semibold">{m.settings_backup_category()}</h2>
          <p class="text-sm text-surface-500 mt-1 max-w-2xl">
            {@html m.settings_backup_intro_html()}
          </p>
        </header>

        <!-- Local backup -->
        <div class="rounded-lg border border-surface-200 dark:border-surface-700 p-4 space-y-3">
          <div>
            <h3 class="font-medium leading-tight">{m.settings_backup_local()}</h3>
            <p class="text-xs text-surface-500 leading-snug mt-1">
              {m.settings_backup_local_hint()}
            </p>
          </div>
          <div class="flex flex-wrap gap-2">
            <button
              class="btn btn-sm preset-filled-primary-500 inline-flex items-center justify-center gap-1.5"
              disabled={backupStatus.kind === 'busy'}
              onclick={() => void onDownloadClick()}
            >
              <Icon name="download" size={14} />
              {m.settings_backup_download_button()}
            </button>
            <button
              class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center gap-1.5"
              disabled={backupStatus.kind === 'busy'}
              onclick={() => void onUploadClick()}
            >
              <Icon name="upload" size={14} />
              {m.settings_backup_import_button()}
            </button>
          </div>
        </div>

        <!-- Nextcloud recovery sync -->
        <div class="rounded-lg border border-surface-200 dark:border-surface-700 p-4 space-y-3">
          <div>
            <h3 class="font-medium leading-tight">{m.settings_backup_nc()}</h3>
            <p class="text-xs text-surface-500 leading-snug mt-1">
              {@html m.settings_backup_nc_hint_html()}
              {#if syncState.pending}
                <br>
                <span class="text-warning-600 dark:text-warning-400">
                  {m.settings_backup_nc_pending()}
                </span>
              {/if}
            </p>
          </div>
          {#if ncOptions.length === 0}
            <p class="text-xs text-surface-500 italic">
              {@html m.settings_backup_nc_none_html()}
            </p>
          {:else}
            <div class="flex flex-wrap items-center gap-3">
              <label class="text-sm text-surface-700 dark:text-surface-300" for="sync-target">
                {m.settings_backup_nc_target()}
              </label>
              <Select
                id="sync-target"
                size="sm"
                class="w-72 max-w-full"
                value={syncState.targetNcId ?? ''}
                options={[
                  { value: '', label: m.settings_backup_nc_off() },
                  ...ncOptions.map((o) => ({ value: o.id, label: o.label })),
                ]}
                onchange={(v) => void onSyncTargetChange(v || null)}
              />
              {#if syncState.targetNcId}
                <button
                  class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center gap-1.5"
                  disabled={backupStatus.kind === 'busy'}
                  onclick={() => void onRestoreFromNcClick()}
                >
                  <Icon name="cloud" size={14} />
                  {m.settings_backup_restore_nc_button()}
                </button>
              {/if}
            </div>
          {/if}
        </div>

        {#if backupStatus.kind !== 'idle'}
          <p
            class="text-sm wrap-break-word {backupStatus.kind === 'error'
              ? 'text-error-500'
              : backupStatus.kind === 'done'
              ? 'text-success-600 dark:text-success-400'
              : 'text-surface-500'}"
          >{backupStatus.msg}</p>
        {/if}
      </section>
    {/if}
    </div>
  </div>
</div>

<!-- TLS re-trust confirm. Shown after `startRetrust` probes the
     IMAP host and captures a leaf cert. The user sees the SHA-256
     so they can compare against what they expected (matches the
     fingerprint Nextcloud / Let's Encrypt / their CA prints) before
     trusting it. -->
{#if serverEditAccount}
  {const acc = $derived(serverEditAccount)}
  {const draft = $derived(serverDrafts[acc.id])}
  {const sStatus = $derived(serverSaveStatus[acc.id])}
  <div
    class="fixed inset-0 z-50 flex items-center justify-center bg-black/50"
    role="dialog"
    aria-modal="true"
    tabindex="-1"
    onmousedown={(e) => { if (e.target === e.currentTarget) closeServerEdit() }}
    onkeydown={(e) => { if (e.key === 'Escape') closeServerEdit() }}
  >
    <div class="glass-float rounded-2xl w-lg max-w-full mx-4 p-6 space-y-5">
      <div class="flex items-start justify-between gap-3">
        <div>
          <h3 class="text-base font-semibold">{m.account_settings_connection()}</h3>
          <p class="text-xs text-surface-500 mt-0.5">{acc.email}</p>
        </div>
        <div class="flex items-center gap-3">
          {@render saveStatus(sStatus)}
          <button
            type="button"
            class="btn btn-sm preset-outlined-surface-500 inline-flex items-center gap-1.5"
            disabled={trustBusy}
            title={m.account_settings_cert_fetch_title()}
            onclick={() => void startRetrust(acc, draft)}
          ><Icon name="lock" size={16} /> {trustBusy ? '…' : m.account_settings_cert_fetch()}</button>
        </div>
      </div>

      <div>
        <JmapServerFields
          bind:useJmap={draft.use_jmap}
          bind:url={draft.jmap_url}
          email={acc.email}
          mailHost={draft.imap_host}
          compact
        />
      </div>

      <div class="grid grid-cols-[1fr_6rem] gap-3">
        {#if !draft.use_jmap}
          <label class="block">
            <span class="text-xs text-surface-500">{m.account_setup_imap_server_label()}</span>
            <input
              type="text"
              bind:value={draft.imap_host}
              class="input w-full text-sm px-3 py-2 rounded-lg mt-1"
            />
          </label>
          <label class="block">
            <span class="text-xs text-surface-500">{m.account_setup_port_label()}</span>
            <input
              type="number"
              bind:value={draft.imap_port}
              class="input w-full text-sm px-3 py-2 rounded-lg mt-1"
            />
          </label>
          <label class="block">
            <span class="text-xs text-surface-500">{m.account_setup_smtp_server_label()}</span>
            <input
              type="text"
              bind:value={draft.smtp_host}
              class="input w-full text-sm px-3 py-2 rounded-lg mt-1"
            />
          </label>
          <label class="block">
            <span class="text-xs text-surface-500">{m.account_setup_port_label()}</span>
            <input
              type="number"
              bind:value={draft.smtp_port}
              class="input w-full text-sm px-3 py-2 rounded-lg mt-1"
            />
          </label>
        {/if}
        <label class="block col-span-2">
          <span class="text-xs text-surface-500">{m.account_setup_password_label()}</span>
          <PasswordInput
            autocomplete="new-password"
            placeholder={m.account_settings_password_placeholder()}
            bind:value={passwordDrafts[acc.id]}
            class="mt-1"
            inputClass="text-sm px-3 py-2 rounded-lg"
          />
          <span class="block text-xs text-surface-400 mt-1">
            {m.account_settings_password_hint()}
          </span>
          {#if draft.use_jmap}
            <span class="block text-xs text-surface-400 mt-1">{m.account_setup_jmap_token_hint()}</span>
          {/if}
        </label>
      </div>

      {#if serverSaveError}
        <p class="text-xs text-error-500 wrap-break-word" role="alert">{serverSaveError}</p>
      {/if}

      <div class="flex justify-end gap-2 pt-2 border-t border-surface-200 dark:border-surface-700">
        <button
          type="button"
          class="btn preset-outlined-surface-500"
          onclick={closeServerEdit}
        >{m.account_settings_close()}</button>
        <button
          type="button"
          class="btn preset-filled-primary-500"
          disabled={sStatus === 'saving'}
          onclick={() => void saveConnectionSettings(acc)}
        >{m.account_settings_save()}</button>
      </div>
    </div>
  </div>
{/if}

{#if trustPrompt}
  <div
    class="fixed inset-0 z-50 flex items-center justify-center bg-black/50"
    role="dialog"
    aria-modal="true"
    tabindex="-1"
    onmousedown={(e) => { if (e.target === e.currentTarget && !trustBusy) cancelRetrust() }}
  >
    <div class="glass-float rounded-2xl w-md max-w-full p-5">
      <h3 class="text-base font-semibold mb-1">{m.account_settings_cert_title()}</h3>
      <p class="text-xs font-medium text-surface-700 dark:text-surface-300 mb-1">{trustPrompt.account.email}</p>
      <p class="text-xs text-surface-500 mb-3">
        {m.account_settings_cert_explainer()}
      </p>

      {#each trustPrompt.servers as server}
        <div class="text-xs text-surface-500 mb-1">
          <span class="font-mono">{server.host}</span> ·
          {m.account_setup_cert_fingerprint({ count: server.chain.length - 1 })}
        </div>
        <ul class="font-mono text-xs wrap-break-word p-2 rounded-lg bg-surface-100 dark:bg-surface-800 mb-3 space-y-1">
          {#each server.chain as entry, i (entry.sha256)}
            <li>
              <span class="text-surface-500">{i === 0 ? m.account_settings_cert_leaf() : m.account_settings_cert_intermediate({ n: i })}</span>
              {entry.sha256}
            </li>
          {/each}
        </ul>
      {/each}

      {#if trustError}
        <p class="text-xs text-error-500 mb-3 wrap-break-word">{trustError}</p>
      {/if}

      <div class="flex justify-end gap-2">
        <button
          class="btn preset-outlined-surface-500"
          disabled={trustBusy}
          onclick={cancelRetrust}
        >{m.account_setup_cert_button_cancel()}</button>
        <button
          class="btn preset-filled-primary-500"
          disabled={trustBusy}
          onclick={() => void commitRetrust()}
        >{trustBusy ? m.account_settings_cert_trusting() : m.account_settings_cert_trust()}</button>
      </div>
    </div>
  </div>
{/if}

<!-- Standalone error surface for the probe path — fires when
     `startRetrust` itself errored (no modal opens) so the user
     still sees what went wrong. -->
{#if trustError && !trustPrompt}
  <div class="fixed bottom-4 right-4 z-50 max-w-sm bg-error-500/95 text-white text-sm rounded-lg shadow-lg px-3 py-2">
    {trustError}
    <button
      class="ml-2 underline"
      onclick={() => (trustError = '')}
    >{m.account_settings_dismiss()}</button>
  </div>
{/if}

<!-- Restart-required prompt for language changes (#190).
     Fires from the locale dropdown / auto-toggle when the
     pick differs from what's currently running.  "Restart
     later" just dismisses the modal — the new pin is already
     persisted, so the next manual launch picks it up.
     "Restart now" calls the Tauri `restart_app` IPC which
     re-execs the binary; settings have been saved by then via
     `scheduleSave`. -->
{#if restartPromptOpen}
  <div
    class="fixed inset-0 z-60 flex items-center justify-center bg-black/50"
    role="dialog"
    aria-modal="true"
    aria-labelledby="restart-required-title"
  >
    <div class="card p-5 max-w-sm w-[90%] glass-float rounded-2xl">
      <h2 id="restart-required-title" class="text-base font-semibold mb-2">
        {m.settings_general_language_restart_title()}
      </h2>
      <p class="text-sm text-surface-600 dark:text-surface-300 mb-4">
        {m.settings_general_language_restart_body()}
      </p>
      <div class="flex justify-end gap-2">
        <button
          type="button"
          class="btn btn-sm preset-outlined-surface-500"
          onclick={() => (restartPromptOpen = false)}
        >
          {m.settings_general_language_restart_later()}
        </button>
        <button
          type="button"
          class="btn btn-sm preset-filled-primary-500"
          onclick={() => {
            // Fire-and-forget — `restart_app` re-execs the
            // binary; once it completes the current webview is
            // already gone, so awaiting is moot.  The
            // `scheduleSave` debounce (~600 ms) might still be
            // pending, so persist explicitly here so the new
            // process boots with the right locale even on a
            // slow disk.
            void saveChangedSettings().finally(() => {
              void api.system.restartApp()
            })
          }}
        >
          {m.settings_general_language_restart_now()}
        </button>
      </div>
    </div>
  </div>
{/if}

<style>
  /* #248 — fixed-height shell for the signature `RichTextEditor`.
     Tiptap's editor expects a parent with bounded height (its
     scroller is `flex-1 min-h-0`); without one the toolbar would
     stack on top of an unbounded body. */
  :global(.signature-editor-shell) {
    height: 18rem;
    min-height: 18rem;
    border: 1px solid var(--color-surface-300);
    border-radius: 0.5rem;
    overflow: hidden;
    display: flex;
    flex-direction: column;
  }
  :global([data-mode='dark'] .signature-editor-shell) {
    border-color: var(--color-surface-700);
  }
</style>
