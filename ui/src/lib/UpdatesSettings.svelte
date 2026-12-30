<script lang="ts">
  /**
   * Updates settings (#229) — the control surface for the in-app
   * updater.
   *
   *   1. Current-version card with a manual "Check for updates"
   *      button (works even with auto-check off, and ignores a
   *      skipped version — the skip only mutes the badge).
   *   2. Update-available card: version, release date + notes from
   *      the manifest, then the two-step download (with progress)
   *      → "Restart now" flow.  Installing restarts the app, so it
   *      only ever happens on that explicit click.
   *   3. Preferences: auto-check, auto-download, release channel.
   *
   * All updater state lives in the shared runes store
   * (`updaterStore.svelte.ts`) — the badge in the top bar reads the same
   * object, so this page and the top bar can never disagree.
   * Persistence rides the whole-struct `update_app_settings`
   * round-trip (re-fetch → mutate → save, see AiSettings) via the
   * store's `saveUpdaterPrefs`.
   */

  import {
    updater,
    canSelfUpdate,
    checkForUpdates,
    downloadUpdate,
    installUpdate,
    saveUpdaterPrefs,
    type AppSettingsUpdater,
  } from './updaterStore.svelte'
  import { formatError } from './errors'
  import { notifySettingsChanged } from './settingsBundle'
  import Icon from './Icon.svelte'
  import LogoMark from './LogoMark.svelte'
  import Select from './Select.svelte'
  import SettingRow from './SettingRow.svelte'
  import SettingToggle from './SettingToggle.svelte'
  import { m } from '../paraglide/messages'
  import { getLocale } from '../paraglide/runtime'

  interface Props {
    /** Fired after every successful save with the fresh settings
     *  object so SettingsView/App refresh their cached copies
     *  (same contract as AiSettings' onsettingschanged). */
    onsettingschanged?: (settings: AppSettingsUpdater) => void
  }
  let { onsettingschanged }: Props = $props()

  let saving = $state(false)
  let saveError = $state('')

  /** A .deb / .rpm / pacman / Flatpak install (#601): the backend
   *  reports found versions but refuses download / install, so the
   *  page swaps the Download → Restart flow for a "update through
   *  your package manager" note.  `managed` stays false until the
   *  backend answered, so a Windows install never flashes it. */
  const managed = $derived(!canSelfUpdate())
  /** Which manager the note names — `flatpak update` is specific,
   *  everything else is "your package manager" (we can't tell
   *  pacman from apt from dnf, and shouldn't guess). */
  const managedHint = $derived(
    updater.installKind === 'flatpak'
      ? m.settings_updates_managed_flatpak()
      : m.settings_updates_managed_package(),
  )

  const busy = $derived(updater.downloading || updater.installing)
  const skipped = $derived(
    updater.available?.version != null &&
      updater.available.version === updater.skippedVersion,
  )
  const progressPercent = $derived.by(() => {
    const p = updater.progress
    if (!p || !p.total) return null
    return Math.min(100, Math.round((p.downloaded / p.total) * 100))
  })

  async function save(mutate: (s: AppSettingsUpdater) => void) {
    if (saving) return
    saving = true
    saveError = ''
    try {
      const fresh = await saveUpdaterPrefs(mutate)
      onsettingschanged?.(fresh)
      // The updater prefs travel in the Nextcloud settings bundle
      // (#168) like every other AppSettings field.
      void notifySettingsChanged()
    } catch (e) {
      saveError = formatError(e) || m.settings_updates_error_save()
    } finally {
      saving = false
    }
  }

  function skipThisVersion() {
    const version = updater.available?.version
    if (!version) return
    void save((s) => {
      s.update_skipped_version = version
    })
  }

  function formatDate(unixSeconds: number): string {
    return new Date(unixSeconds * 1000).toLocaleDateString(getLocale())
  }

  function formatMb(bytes: number): string {
    return (bytes / (1024 * 1024)).toLocaleString(getLocale(), { maximumFractionDigits: 1 })
  }

  const checkHint = $derived.by(() => {
    if (updater.checking) return m.settings_updates_checking()
    if (updater.error) return updater.error
    if (updater.lastCheckedAt !== null && !updater.available) return m.settings_updates_up_to_date()
    return m.settings_updates_verified()
  })
  let notesOpen = $state(false)
</script>

<section class="uk-card uk-col gap-3.5 p-5">
  <div class="uk-r gap-4!">
    <LogoMark size={48} lit={!!updater.available?.version} />
    <div class="uk-grow uk-col">
      <h2 class="mb-0! text-base!">
        {updater.available?.version
          ? m.settings_updates_available_title({ version: updater.available.version })
          : m.settings_updates_version({ version: updater.currentVersion || '…' })}
      </h2>
      <span class={['uk-s2', updater.error && !updater.checking && 'text-err!']} aria-live="polite">
        {#if updater.downloaded}{m.settings_updates_downloaded_hint()}
        {:else if updater.available?.date && !updater.checking && !updater.error}
          {m.settings_updates_available_date({ date: formatDate(updater.available.date) })}
        {:else}{checkHint}{/if}
      </span>
    </div>
  </div>

  {#if updater.downloading}
    <div class="uk-col gap-1.5">
      <div class="h-1.5 overflow-hidden rounded-full bg-(--uk-raised)" role="progressbar" aria-valuenow={progressPercent ?? undefined}>
        <!-- Without a size from the server there is no percentage. -->
        <div
          class={['h-full origin-left rounded-full bg-(--uk-acc) transition-transform', progressPercent === null && 'animate-pulse']}
          style="transform: scaleX({(progressPercent ?? 100) / 100})"
        ></div>
      </div>
      <p class="uk-sm uk-m tabular-nums">
        {#if updater.progress}
          {formatMb(updater.progress.downloaded)}{updater.progress.total ? ` / ${formatMb(updater.progress.total)}` : ''} MB
        {:else}
          {m.settings_updates_downloading()}
        {/if}
      </p>
    </div>
  {/if}

  {#if managed}<p class="uk-hint">{managedHint}</p>{/if}

  <div class="uk-r flex-wrap">
    {#if updater.available?.version && !managed}
      {#if updater.downloaded}
        <button class="uk-btn sml pri" disabled={updater.installing} onclick={() => void installUpdate()}>
          {#if updater.installing}<Icon name="loading" size={16} />{/if}
          {m.settings_updates_restart_button()}
        </button>
      {:else}
        <button class="uk-btn sml pri" disabled={busy} onclick={() => void downloadUpdate()}>
          {#if updater.downloading}<Icon name="loading" size={16} />{/if}
          {m.settings_updates_download_button()}
        </button>
      {/if}
    {/if}
    {#if updater.available?.notes}
      <button class="uk-btn sml" aria-expanded={notesOpen} onclick={() => (notesOpen = !notesOpen)}>{m.settings_updates_notes_title()}</button>
    {/if}
    {#if updater.available?.version && !skipped && !updater.downloaded}
      <button class="uk-btn sml q" disabled={saving} onclick={skipThisVersion}>{m.settings_updates_skip_button()}</button>
    {/if}
    {#if !updater.available?.version || skipped}
      <button class="uk-btn sml" disabled={updater.checking || busy} onclick={() => void checkForUpdates({ manual: true })}>
        {#if updater.checking}<Icon name="loading" size={16} />{/if}
        {m.settings_updates_check_button()}
      </button>
    {/if}
  </div>
  {#if skipped && updater.available?.version}
    <p class="uk-hint">{m.settings_updates_skipped_note({ version: updater.available.version })}</p>
  {/if}
  {#if notesOpen && updater.available?.notes}
    <p class="uk-s2 max-h-64 overflow-y-auto rounded-xl bg-(--uk-raised) px-4 py-3 whitespace-pre-wrap wrap-break-word">{updater.available.notes}</p>
  {/if}
</section>

<section>
  <h2>{m.settings_updates_search_title()}</h2>
  <SettingToggle
    label={m.settings_updates_auto_check_label()}
    hint={m.settings_updates_auto_check_hint()}
    checked={updater.autoCheck}
    disabled={saving}
    onchange={(v) => void save((s) => (s.update_auto_check = v))}
  />
  <SettingToggle
    label={m.settings_updates_auto_download_label()}
    hint={m.settings_updates_auto_download_hint()}
    checked={updater.autoDownload}
    disabled={saving || !updater.autoCheck || managed}
    onchange={(v) => void save((s) => (s.update_auto_download = v))}
  />
  <SettingRow
    label={m.settings_updates_channel_label()}
    hint={updater.channel === 'beta' ? m.settings_updates_channel_beta_note() : m.settings_updates_channel_hint()}
  >
    <Select
      class="w-[140px]"
      ariaLabel={m.settings_updates_channel_label()}
      value={updater.channel}
      options={[
        { value: 'stable', label: m.settings_updates_channel_stable() },
        { value: 'beta', label: m.settings_updates_channel_beta() },
      ]}
      disabled={saving}
      onchange={(v) => void save((s) => (s.update_channel = v))}
    />
  </SettingRow>
  {#if saveError}
    <div class="uk-note err mt-3" role="alert"><span class="uk-tx">{saveError}</span></div>
  {/if}
</section>
