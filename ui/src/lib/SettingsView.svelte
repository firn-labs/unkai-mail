<script lang="ts">
  /**
   * SettingsView — the settings: a list of sections, and the lines of the
   * open one.  The larger sections have a component of their own, the
   * others only write `AppSettings` and are here.
   */

  import { untrack } from 'svelte'
  import * as api from './api'
  import { accountsStore } from './accountsStore.svelte'
  import { isNextcloudSource } from './ncSources'
  import ArchivesSettings from './ArchivesSettings.svelte'
  import NextcloudSettings from './NextcloudSettings.svelte'
  import ProfilesSettings from './ProfilesSettings.svelte'
  import SecuritySettings from './SecuritySettings.svelte'
  import AiSettings from './AiSettings.svelte'
  import UpdatesSettings from './UpdatesSettings.svelte'
  import Icon, { type IconName } from './Icon.svelte'
  import Select from './Select.svelte'
  import LogoMark from './LogoMark.svelte'
  import MailAccountSettings from './MailAccountSettings.svelte'
  import SettingRow from './SettingRow.svelte'
  import SettingToggle from './SettingToggle.svelte'
  import LinkCheckSettings from './LinkCheckSettings.svelte'
  import {
    STOCK_THEMES,
    UNKAI_THEMES,
    applyTheme,
    isUnkaiTheme,
    LOGO_STYLES,
    type ThemeMode,
  } from './theme'
  import { applyUiScale, effectiveScale } from './uiScale'
  import { updateBadgeVisible } from './updaterStore.svelte'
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

  // ── Sections (#131) ─────────────────────────────────────────
  export type SettingsCategory =
    | 'general'
    | 'profiles'
    | 'design'
    | 'accounts'
    | 'mail'
    | 'calendar'
    | 'nextcloud'
    | 'security'
    | 'ai'
    | 'archives'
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
    /** What can be changed from outside while the settings are open: the
        mode in the top bar and the size with the mouse wheel. */
    outside?: Pick<AppSettings, 'theme_mode' | 'ui_scale' | 'ui_scale_auto'> | null
    /** Notify the parent when the set of mail accounts changes
        (currently: an account was removed) so the accounts in the sidebar
        and the active-account selection update immediately, without
        waiting for the Settings panel to close (#421). Mirrors
        `onnextcloudchanged` below. */
    onaccountschanged?: () => void
    /** Notify the parent when the connected Nextcloud accounts (or
        their capabilities) change so the top bar can refresh its
        tabs immediately, without waiting for the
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
    outside = null,
    onnextcloudchanged,
    onreplaytour,
    activeCategory = $bindable('general'),
  }: Props = $props()
  interface CategoryEntry {
    id: SettingsCategory
    label: string
    icon: IconName
  }
  const CATEGORIES: CategoryEntry[] = [
    { id: 'general', label: m.settings_general_category(), icon: 'settings' },
    { id: 'profiles', label: m.settings_profiles_category(), icon: 'group' },
    { id: 'design', label: m.settings_design_category(), icon: 'design-palette' },
    { id: 'accounts', label: m.settings_accounts_category(), icon: 'email-envelope' },
    { id: 'mail', label: m.settings_mail_category(), icon: 'read' },
    { id: 'calendar', label: m.rail_calendar(), icon: 'calendar' },
    { id: 'nextcloud', label: 'Nextcloud', icon: 'cloud' },
    { id: 'security', label: m.settings_security_category(), icon: 'lock' },
    // The local interface for the user's own agents (#439).
    { id: 'ai', label: m.settings_ai_category(), icon: 'ai' },
    // Importing files and the archives made from them (#658).
    { id: 'archives', label: m.settings_archives_title(), icon: 'import-mail' },
    { id: 'backup', label: m.settings_backup_category(), icon: 'save-draft' },
    { id: 'updates', label: m.settings_updates_category(), icon: 'refresh' },
  ]

  // ── State ───────────────────────────────────────────────────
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
    /** Show the day, at the place below. */
    day_horizon_enabled: boolean
    day_horizon_position: 'bottom' | 'right'
    /** The app icon, one of `LOGO_STYLES`. */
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
  type BooleanSetting = { [K in keyof AppSettings]-?: Required<AppSettings>[K] extends boolean ? K : never }[keyof AppSettings]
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
    theme_name: 'unkai',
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
    day_horizon_enabled: true,
    day_horizon_position: 'bottom',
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
  let managingTrusted = $state(false)
  function onRemoveTrustedSender(addr: string) {
    removeTrustedSender(addr)
    trustedSenders = listTrustedSenders()
  }

  async function pickLogo(style: string) {
    try {
      await api.settings.setLogoStyle({ style })
      appSettings.logo_style = style
      onappprefschanged?.({ ...appSettings })
    } catch (e) {
      console.warn('set_logo_style failed', e)
    }
  }

  /** The Skeleton themes, stock and imported (#132). */
  const otherThemes = $derived([
    { value: '', label: m.settings_design_theme_none() },
    ...STOCK_THEMES.map((t) => ({ value: t.id, label: t.label })),
    ...(appSettings.custom_themes ?? []).map((t) => ({ value: t.id, label: t.label })),
  ])

  /** The steps offered, and what Ctrl and the wheel made of it. */
  const scaleOptions = $derived.by(() => {
    const steps = [0.7, 0.8, 0.9, 1, 1.1, 1.25, 1.5]
    const now = appSettings.ui_scale ?? 1
    if (!(appSettings.ui_scale_auto ?? true) && !steps.includes(now)) steps.push(now)
    return [
      { value: 0, label: m.settings_design_scale_automatic() },
      ...steps.sort((a, b) => a - b).map((v) => ({ value: v, label: `${Math.round(v * 100)} %` })),
    ]
  })
  function pickScale(value: number) {
    appSettings.ui_scale_auto = value === 0
    if (value !== 0) appSettings.ui_scale = value
    applyUiScale(effectiveScale(appSettings.ui_scale, appSettings.ui_scale_auto))
    scheduleSave()
  }

  /** `''` follows the operating system. */
  function pickLanguage(code: string) {
    appSettings.ui_locale_auto = code === ''
    appSettings.ui_locale = code
    // Paraglide reads this once at the start.  `setLocale` would reload
    // the page.
    try {
      if (code) window.localStorage.setItem('PARAGLIDE_LOCALE', code)
      else window.localStorage.removeItem('PARAGLIDE_LOCALE')
    } catch {
      // Then it follows the settings on the next start.
    }
    scheduleSave()
    const next = code || (navigator.language || initialLocale).split('-')[0]
    if (next !== initialLocale && (locales as readonly string[]).includes(next)) restartPromptOpen = true
  }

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

  // ── Load on mount ──────────────────────────────────
  // $effect runs when the component is first rendered (like onMount).
  // We call the Rust backend to get all saved accounts.
  $effect(() => {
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
      calendarsForPicker = all.filter((c) => !c.hidden && !c.read_only)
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

  // Without this the panel would show the old mode, and the next change in it
  // would bring that mode back.  What comes from the panel itself is already
  // the same here and still has to be saved.
  $effect(() => {
    if (!outside) return
    const { theme_mode, ui_scale, ui_scale_auto } = outside
    untrack(() => {
      const theirs = changedFields($state.snapshot(appSettings), {
        ...$state.snapshot(appSettings),
        theme_mode,
        ui_scale,
        ui_scale_auto,
      })
      Object.assign(appSettings, theirs)
      Object.assign(savedSettings, theirs)
    })
  })

  /** Another section saved the settings itself. */
  function takeSettings(fresh: AppSettings) {
    showSettings(fresh)
    onappprefschanged?.({ ...appSettings })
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

  async function loadAccounts() {
    await accountsStore.load().catch(() => {})
  }

</script>

{#snippet toggle(key: BooleanSetting, label: string, hint?: string)}
  <SettingToggle {label} {hint} bind:checked={() => !!appSettings[key], (v) => (appSettings[key] = v)} onchange={() => scheduleSave()} />
{/snippet}

<aside class="uk-side" aria-label={m.settings_title()}>
  <button class="uk-nr mb-2" onclick={onclose}>
    <Icon name="arrow-left" size={18} />
    <span class="uk-el">{m.settings_back()}</span>
  </button>
  {#each CATEGORIES as cat (cat.id)}
    <button
      class={['uk-nr', activeCategory === cat.id && 'on']}
      aria-current={activeCategory === cat.id ? 'page' : undefined}
      onclick={() => (activeCategory = cat.id)}
    >
      <Icon name={cat.icon} size={18} />
      <span class="uk-el">{cat.label}</span>
      {#if cat.id === 'updates' && updateBadgeVisible()}<span class="uk-dot ml-auto"></span>{/if}
    </button>
  {/each}
</aside>

<main class="uk-sheet">
  <!-- A section starts at its top. -->
  {#key activeCategory}
    <div class="uk-scr">
      <div class="uk-set">
        <header class="uk-r">
          <h1 class="uk-grow">{CATEGORIES.find((c) => c.id === activeCategory)?.label}</h1>
          {#if prefsSaveStatus}
            <span class={['uk-sm', prefsSaveStatus === 'error' ? 'text-err' : 'uk-m']} aria-live="polite">
              {prefsSaveStatus === 'saving'
                ? m.signature_status_saving()
                : prefsSaveStatus === 'saved'
                  ? m.signature_status_saved()
                  : m.signature_status_error()}
            </span>
          {/if}
        </header>

        {#if activeCategory === 'general'}
          <section>
            <h2>{m.settings_general_start_title()}</h2>
            {@render toggle('minimize_to_tray', m.settings_general_minimize_to_tray())}
            {@render toggle('start_minimized', m.settings_general_start_minimized())}
            <SettingToggle
              label={m.settings_general_autostart()}
              hint={m.settings_general_autostart_hint()}
              checked={appSettings.autostart_enabled}
              onchange={(v) => void onAutostartToggle(v)}
            />
          </section>
          <section>
            <h2>{m.settings_general_behavior_title()}</h2>
            {@render toggle('auto_advance_after_remove', m.settings_general_auto_advance())}
            {@render toggle('notes_mail_open_in_view', m.settings_notes_mail_open_in_view_label(), m.settings_notes_mail_open_in_view_hint())}
            {@render toggle('day_horizon_enabled', m.settings_general_day_horizon(), m.settings_general_day_horizon_hint())}
            {#if appSettings.day_horizon_enabled}
              <SettingRow label={m.settings_general_day_position()} hint={m.settings_general_day_position_hint()}>
                <Select
                  class="w-[200px]"
                  ariaLabel={m.settings_general_day_position()}
                  bind:value={appSettings.day_horizon_position}
                  options={[
                    { value: 'bottom', label: m.settings_general_day_position_bottom() },
                    { value: 'right', label: m.settings_general_day_position_right() },
                  ]}
                  onchange={() => scheduleSave()}
                />
              </SettingRow>
            {/if}
            <SettingRow label={m.settings_shares_open_mode_label()} hint={m.settings_shares_open_mode_hint()}>
              <Select
                class="w-[200px]"
                ariaLabel={m.settings_shares_open_mode_label()}
                bind:value={appSettings.share_open_mode}
                options={[
                  { value: 'popout', label: m.settings_shares_open_mode_popout() },
                  { value: 'desktop', label: m.settings_shares_open_mode_desktop() },
                ]}
                onchange={() => scheduleSave()}
              />
            </SettingRow>
          </section>
          <section>
            <h2>{m.settings_general_system_title()}</h2>
            <SettingRow label={m.settings_general_language_label()} hint={m.settings_general_language_hint()}>
              <Select
                class="w-[200px]"
                ariaLabel={m.settings_general_language_label()}
                value={(appSettings.ui_locale_auto ?? true) ? '' : appSettings.ui_locale || initialLocale}
                options={[
                  { value: '', label: m.settings_general_language_system() },
                  ...locales.map((code) => ({ value: code as string, label: LOCALE_LABELS[code] })),
                ]}
                onchange={pickLanguage}
              />
            </SettingRow>
            <SettingRow label={m.settings_general_file_assoc_label()} hint={m.settings_general_file_assoc_hint()}>
              <button class="uk-btn sml" onclick={openDefaultAppsSettings}>{m.settings_general_file_assoc_button()}</button>
            </SettingRow>
            <!-- Off by default, as every typed place goes to a server that
                 isn't the user's own (#280). -->
            {@render toggle('location_geocoding_enabled', m.settings_location_geocoding_label(), m.settings_location_geocoding_help())}
            {#if appSettings.location_geocoding_enabled}
              <SettingRow label={m.settings_nominatim_base_url_label()} for="nominatim-base-url" hint={m.settings_nominatim_base_url_hint()}>
                <input
                  id="nominatim-base-url"
                  type="url"
                  class="uk-fld w-[280px]!"
                  placeholder={DEFAULT_NOMINATIM_BASE_URL}
                  bind:value={appSettings.nominatim_base_url}
                  onchange={() => scheduleSave()}
                />
              </SettingRow>
            {/if}
            <SettingRow label={m.settings_general_replay_tour_label()} hint={m.settings_general_replay_tour_hint()}>
              <button class="uk-btn sml" onclick={() => onreplaytour?.()}>{m.settings_general_replay_tour_button()}</button>
            </SettingRow>
          </section>
        {:else if activeCategory === 'profiles'}
          <ProfilesSettings />
        {:else if activeCategory === 'design'}
          <section>
            <h2>{m.settings_design_look_title()}</h2>
            <SettingRow label={m.settings_design_mode()}>
              <span class="uk-seg" role="group" aria-label={m.settings_design_mode()}>
                {#each [['system', m.settings_design_mode_system()], ['light', m.settings_design_mode_light()], ['dark', m.settings_design_mode_dark()]] as const as [mode, label] (mode)}
                  <button
                    class={appSettings.theme_mode === mode ? 'on' : ''}
                    aria-pressed={appSettings.theme_mode === mode}
                    onclick={() => onThemeChange(appSettings.theme_name, mode)}
                  >
                    {label}
                  </button>
                {/each}
              </span>
            </SettingRow>
            <SettingRow label={m.settings_design_scale()} hint={m.settings_design_scale_hint()}>
              <Select
                class="w-[160px]"
                ariaLabel={m.settings_design_scale()}
                value={(appSettings.ui_scale_auto ?? true) ? 0 : (appSettings.ui_scale ?? 1)}
                options={scaleOptions}
                onchange={pickScale}
              />
            </SettingRow>
            <SettingRow label={m.settings_design_mail_background()} hint={m.settings_design_mail_background_hint()}>
              <Select
                class="w-[200px]"
                ariaLabel={m.settings_design_mail_background()}
                bind:value={
                  () => (appSettings.mail_html_white_background ? 'white' : 'app'),
                  (v) => (appSettings.mail_html_white_background = v === 'white')
                }
                options={[
                  { value: 'app', label: m.settings_design_mail_background_app() },
                  { value: 'white', label: m.settings_design_mail_background_white() },
                ]}
                onchange={() => scheduleSave()}
              />
            </SettingRow>
          </section>
          <section>
            <h2>{m.settings_design_color_title()}</h2>
            <p class="uk-sm uk-m pb-3">{m.settings_design_color_hint()}</p>
            <div class="grid grid-cols-[repeat(auto-fit,minmax(92px,1fr))] gap-2">
              {#each UNKAI_THEMES as theme (theme.id)}
                {const on = $derived(appSettings.theme_name === theme.id)}
                <button
                  class={[
                    'uk-col items-center gap-2 rounded-xl px-1 py-2.5',
                    on ? 'shadow-[inset_0_0_0_2px_var(--uk-acc)]' : 'shadow-[inset_0_0_0_1px_var(--uk-line)] hover:bg-(--uk-hover)',
                  ]}
                  aria-pressed={on}
                  onclick={() => onThemeChange(theme.id, appSettings.theme_mode)}
                >
                  <span class="h-9 w-full max-w-[76px] rounded-lg" style="background: {theme.color}"></span>
                  <span class="uk-sm">{theme.label()}</span>
                </button>
              {/each}
            </div>
          </section>
          <section>
            <h2>{m.settings_design_icon()}</h2>
            <p class="uk-sm uk-m pb-3">{m.settings_design_icon_hint()}</p>
            <div class="grid auto-rows-fr grid-cols-[repeat(auto-fill,minmax(120px,1fr))] gap-2">
              {#each LOGO_STYLES as logo (logo.id)}
                {const on = $derived(appSettings.logo_style === logo.id)}
                <button
                  class={[
                    'uk-col items-center justify-center gap-1.5 rounded-xl px-1 py-2.5 text-center wrap-anywhere',
                    on ? 'shadow-[inset_0_0_0_2px_var(--uk-acc)]' : 'shadow-[inset_0_0_0_1px_var(--uk-line)] hover:bg-(--uk-hover)',
                  ]}
                  aria-pressed={on}
                  onclick={() => void pickLogo(logo.id)}
                >
                  <LogoMark size={36} style={logo.id} />
                  <span class="uk-sm">{logo.label()}</span>
                </button>
              {/each}
            </div>
          </section>
          <section>
            <h2>{m.settings_design_more_title()}</h2>
            <SettingRow label={m.settings_design_theme()} hint={m.settings_design_theme_hint()}>
              <Select
                class="w-[180px]"
                ariaLabel={m.settings_design_theme()}
                value={isUnkaiTheme(appSettings.theme_name) ? '' : appSettings.theme_name}
                options={otherThemes}
                onchange={(id) => onThemeChange(id || 'unkai', appSettings.theme_mode)}
              />
            </SettingRow>
            <SettingRow
              label={m.settings_design_theme_own()}
              hint={themeImportError || m.settings_design_theme_own_hint()}
              tone={themeImportError ? 'err' : undefined}
            >
              <button class="uk-btn sml" disabled={importingTheme} onclick={() => void importCustomTheme()}>
                {m.settings_design_import_theme_button()}
              </button>
            </SettingRow>
            {#each appSettings.custom_themes ?? [] as theme (theme.id)}
              <SettingRow label={theme.label} hint={theme.description ?? m.theme_imported()}>
                <button
                  class="uk-btn sml dng"
                  title={m.settings_design_theme_remove_label({ name: theme.label })}
                  onclick={() => void removeCustomTheme(theme.id)}
                >
                  {m.settings_remove()}
                </button>
              </SettingRow>
            {/each}
          </section>
        {:else if activeCategory === 'accounts'}
          <MailAccountSettings {onaddaccount} {onaccountschanged} />
        {:else if activeCategory === 'mail'}
          <section>
            <h2>{m.settings_mail_reading_title()}</h2>
            {@render toggle('background_sync_enabled', m.settings_mail_background_sync())}
            <SettingRow label={m.settings_mail_sync_interval()} for="sync-interval" hint={m.settings_mail_sync_interval_min()}>
              <input
                id="sync-interval"
                type="number"
                min="30"
                step="30"
                class="uk-fld w-[84px]!"
                disabled={!appSettings.background_sync_enabled}
                bind:value={appSettings.background_sync_interval_secs}
                onchange={scheduleSave}
              />
              <span class="uk-s2">{m.settings_mail_seconds()}</span>
            </SettingRow>
            {@render toggle('notifications_enabled', m.settings_mail_notifications())}
            {@render toggle('conversation_view_enabled', m.settings_mail_conversation_view_label(), m.settings_mail_conversation_view_hint())}
            <!-- A receipt tells the sender when the mail was read (#416). -->
            <SettingRow label={m.settings_mail_mdn_label()} hint={m.settings_mail_mdn_hint()}>
              <Select
                class="w-[200px]"
                ariaLabel={m.settings_mail_mdn_label()}
                bind:value={appSettings.mdn_response_mode}
                options={[
                  { value: 'ask', label: m.settings_mail_mdn_ask() },
                  { value: 'always', label: m.settings_mail_mdn_always() },
                  { value: 'never', label: m.settings_mail_mdn_never() },
                ]}
                onchange={() => scheduleSave()}
              />
            </SettingRow>
          </section>
          <section>
            <h2>{m.settings_mail_protection_title()}</h2>
            <!-- Off by default: a loaded image tells the sender that the
                 mail was read (#197). -->
            {@render toggle('auto_load_remote_images', m.settings_mail_remote_images(), m.settings_mail_remote_images_hint())}
            <SettingRow
              label={m.settings_mail_trusted_title()}
              hint={trustedSenders.length > 0 && !managingTrusted ? trustedSenders.join(', ') : m.settings_mail_trusted_hint()}
            >
              {#if trustedSenders.length > 0}
                <button class="uk-btn sml" aria-expanded={managingTrusted} onclick={() => (managingTrusted = !managingTrusted)}>
                  {managingTrusted ? m.signature_popout_done() : m.settings_mail_trusted_manage()}
                </button>
              {/if}
            </SettingRow>
            {#if managingTrusted && trustedSenders.length > 0}
              <ul class="uk-col rounded-xl bg-(--uk-raised) px-4 py-1.5">
                {#each trustedSenders as addr (addr)}
                  <li class="uk-r min-h-10">
                    <span class="uk-grow uk-el">{addr}</span>
                    <button
                      class="uk-ib t d"
                      title={m.settings_mail_trusted_remove()}
                      aria-label={m.settings_mail_trusted_remove_label({ address: addr })}
                      onclick={() => onRemoveTrustedSender(addr)}
                    >
                      <Icon name="trash" size={16} />
                    </button>
                  </li>
                {/each}
              </ul>
            {/if}
            {@render toggle('link_check_enabled', m.link_check_toggle(), m.link_check_description())}
            {#if appSettings.link_check_enabled}<LinkCheckSettings />{/if}
          </section>
        {:else if activeCategory === 'calendar'}
          <section>
            <h2>{m.settings_calendar_reminders_title()}</h2>
            {@render toggle('meeting_reminders_enabled', m.settings_calendar_meeting_reminders(), m.settings_calendar_meeting_reminders_hint())}
            {@render toggle('calendar_reminders_enabled', m.settings_calendar_event_reminders(), m.settings_calendar_event_reminders_hint())}
            {@render toggle('auto_open_meetings', m.settings_calendar_auto_open(), m.settings_calendar_auto_open_hint())}
          </section>
          {#if calendarsForPicker.length > 0}
            <section>
              <h2>{m.settings_calendar_new_title()}</h2>
              <SettingRow label={m.settings_calendar_default()} hint={m.settings_calendar_default_hint()}>
                <Select
                  class="w-[220px]"
                  ariaLabel={m.settings_calendar_default()}
                  bind:value={appSettings.default_calendar_id}
                  options={[
                    { value: null, label: m.settings_calendar_default_first() },
                    ...calendarsForPicker.map((c) => ({ value: c.id, label: c.display_name })),
                  ]}
                  onchange={() => scheduleSave()}
                />
              </SettingRow>
            </section>
          {/if}
        {:else if activeCategory === 'nextcloud'}
          <NextcloudSettings {onnextcloudchanged} />
        {:else if activeCategory === 'security'}
          <SecuritySettings />
        {:else if activeCategory === 'ai'}
          <!-- These two save `AppSettings` themselves.  Take their copy
               over, or a later save from here would undo it. -->
          <AiSettings onsettingschanged={(fresh) => takeSettings(fresh as unknown as AppSettings)} />
        {:else if activeCategory === 'updates'}
          <UpdatesSettings onsettingschanged={(fresh) => takeSettings(fresh as unknown as AppSettings)} />
        {:else if activeCategory === 'archives'}
          <ArchivesSettings onadd={onaddarchive} onopen={onopenimported} onchanged={onarchiveschanged} />
        {:else if activeCategory === 'backup'}
          <section>
            <h2>{m.settings_backup_local()}</h2>
            <SettingRow label={m.settings_backup_save_label()} hint={m.settings_backup_save_hint()}>
              <button class="uk-btn sml" disabled={backupStatus.kind === 'busy'} onclick={() => void onDownloadClick()}>
                {m.settings_backup_download_button()}
              </button>
            </SettingRow>
            <SettingRow label={m.settings_backup_import_label()} hint={m.settings_backup_import_hint()}>
              <button class="uk-btn sml" disabled={backupStatus.kind === 'busy'} onclick={() => void onUploadClick()}>
                {m.settings_backup_import_button()}
              </button>
            </SettingRow>
          </section>
          <section>
            <h2>{m.settings_backup_nc()}</h2>
            <SettingToggle
              label={m.settings_backup_nc_toggle()}
              hint={ncOptions.length === 0
                ? m.settings_backup_nc_none()
                : syncState.pending
                  ? m.settings_backup_nc_pending()
                  : m.settings_backup_nc_hint()}
              tone={syncState.pending ? 'warn' : undefined}
              disabled={ncOptions.length === 0}
              checked={!!syncState.targetNcId}
              onchange={(on) => void onSyncTargetChange(on ? ncOptions[0].id : null)}
            />
            {#if syncState.targetNcId}
              <SettingRow label={m.settings_backup_nc_target()}>
                <Select
                  class="w-[240px]"
                  ariaLabel={m.settings_backup_nc_target()}
                  value={syncState.targetNcId}
                  options={ncOptions.map((o) => ({ value: o.id, label: o.label }))}
                  onchange={(v) => void onSyncTargetChange(v)}
                />
              </SettingRow>
              <SettingRow label={m.settings_backup_restore_label()} hint={m.settings_backup_restore_hint()}>
                <button class="uk-btn sml" disabled={backupStatus.kind === 'busy'} onclick={() => void onRestoreFromNcClick()}>
                  {m.settings_backup_restore_nc_button()}
                </button>
              </SettingRow>
            {/if}
          </section>
          {#if backupStatus.kind !== 'idle'}
            <div class={['uk-note', backupStatus.kind === 'error' && 'err']} role="status">
              <span class="uk-tx wrap-break-word">{backupStatus.msg}</span>
            </div>
          {/if}
        {/if}
      </div>
    </div>
  {/key}
</main>

<!-- The language is read once at the start of the app (#190). -->
{#if restartPromptOpen}
  <div class="uk-veil dim" role="dialog" aria-modal="true" aria-labelledby="restart-required-title">
    <div class="uk-dlg">
      <h2 class="uk-h2" id="restart-required-title">{m.settings_general_language_restart_title()}</h2>
      <p class="uk-s2">{m.settings_general_language_restart_body()}</p>
      <div class="uk-r justify-end">
        <button class="uk-btn q" onclick={() => (restartPromptOpen = false)}>{m.settings_general_language_restart_later()}</button>
        <button
          class="uk-btn pri"
          onclick={() => {
            // The delayed save may still be waiting.
            void saveChangedSettings().finally(() => void api.system.restartApp())
          }}
        >
          {m.settings_general_language_restart_now()}
        </button>
      </div>
    </div>
  </div>
{/if}
