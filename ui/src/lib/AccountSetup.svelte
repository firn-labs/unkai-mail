<script lang="ts">
  /**
   * AccountSetup — a step-by-step wizard for adding a new email account.
   *
   * This is the first thing users see when they launch Unkai for the
   * first time (no accounts configured yet). It collects:
   *   1. Display name + email address
   *   2. IMAP server settings (incoming mail)
   *   3. SMTP server settings (outgoing mail)
   *
   * On submit it calls the `add_account` Tauri command, which persists
   * the account to disk via unkai-store.
   *
   * The component fires an `oncomplete` callback when setup succeeds
   * so the parent (App.svelte) can switch to the inbox view.  When
   * the wizard is invoked from somewhere the user can back out of
   * (e.g. the "Add account" button in Settings, or the IconRail's
   * add-account affordance — both cases where they already have at
   * least one account configured) the parent passes `canCancel=true`
   * and an `oncancel` callback so the wizard can render a close (×)
   * button in the top-right.  On true first launch (zero accounts),
   * `canCancel` defaults to `false` and the button is hidden.
   */

  import * as api from './api'
  import type { ProbedCert, TrustedCert } from './api'
  import { mergeTrustedCerts, toTrustedCerts } from './certTrust'
  import { formatError } from './errors'
  import NextcloudConnect from './NextcloudConnect.svelte'
  import Toggle from './Toggle.svelte'
  import PasswordInput from './PasswordInput.svelte'
  import Icon from './Icon.svelte'
  import WizardShell, { type WizardStep } from './WizardShell.svelte'
  import Select from './Select.svelte'
  import RichTextEditor from './RichTextEditor.svelte'
  import { m } from '../paraglide/messages'

  // ── Props ───────────────────────────────────────────────────
  interface Props {
    /** Called when account setup completes successfully. */
    oncomplete: () => void
    /** When true, the wizard renders an "X" close button.  Set by
     *  the parent only when the user has at least one account
     *  configured already — first-launch must finish the wizard. */
    canCancel?: boolean
    /** Called when the user clicks the close button.  Required when
     *  `canCancel` is true. */
    oncancel?: () => void
  }
  let { oncomplete, canCancel = false, oncancel }: Props = $props()

  // ── Wizard state ────────────────────────────────────────────
  // Which step of the wizard we're on (0-indexed)
  let step = $state(0)
  let error = $state('')
  let saving = $state(false)

  // ── Form fields ─────────────────────────────────────────────
  let displayName = $state('')
  // Sender name (#115) — what appears as the human name in the
  // From: header on outgoing mail.  `displayName` is the local
  // label for the account in the UI; `personName` is the
  // outward-facing identity.  Defaults to `displayName` on the
  // backend when left blank.
  let personName = $state('')
  let email = $state('')
  let password = $state('')     // stored in the OS keychain, never on disk
  let imapHost = $state('')
  let imapPort = $state(993)    // 993 = standard IMAP-over-TLS port
  let smtpHost = $state('')
  /** What was filled in for the user, and for which domain.  With another
   *  address it has to go: the password would be sent to the old server. */
  let filled = { domain: '', imapHost: '', smtpHost: '' }
  let smtpPort = $state(587)    // 587 = standard SMTP submission port
  let useJmap = $state(false)
  // JMAP session base URL. Filled by a provider preset that ships
  // one; left empty otherwise (the backend stores Option<String>).
  let jmapUrl = $state('')
  // Optional plain-text signature appended below new messages from
  // this account. Empty string = no signature; the backend stores it
  // as Option<String>.
  let signature = $state('')

  // ── Provider presets (#413) ─────────────────────────────────
  // A hardcoded pick-list of well-known providers so discovery
  // isn't the only path to working server settings. Mirrors the
  // Rust `ProviderPreset` shape.
  interface ProviderPreset {
    id: string
    display_name: string
    domains: string[]
    imap_host: string
    imap_port: number
    imap_tls: boolean
    smtp_host: string
    smtp_port: number
    smtp_tls: boolean
    jmap_url: string | null
    hint: 'app-password' | 'enable-remote-access' | null
  }
  let presets = $state<ProviderPreset[]>([])
  // 'auto' = no preset picked; run network discovery on email blur.
  let selectedPresetId = $state('auto')
  /** True when the preset was matched from the typed email domain
   *  rather than picked by hand — an auto-match may be revised when
   *  the email changes; an explicit pick is sticky. */
  let presetAutoApplied = $state(false)
  const activePreset = $derived(
    presets.find((p) => p.id === selectedPresetId) ?? null,
  )

  $effect(() => {
    api.accounts.listProviderPresets()
      .then((list) => (presets = list))
      .catch((e) => console.warn('list_provider_presets failed:', e))
  })

  /** Copy a preset's connection settings into the form. Overwrites
   *  the host/port fields on purpose — picking a provider by name is
   *  an explicit "use these settings" request, unlike background
   *  discovery which only fills blanks. */
  function applyPreset(id: string, auto = false) {
    selectedPresetId = id
    presetAutoApplied = auto
    if (id === 'auto') {
      discoveryHint = null
      void autoFillServers()
      return
    }
    const p = presets.find((x) => x.id === id)
    if (!p) return
    unconfirmed = null
    imapHost = p.imap_host
    imapPort = p.imap_port
    smtpHost = p.smtp_host
    smtpPort = p.smtp_port
    filled = { domain: '', imapHost, smtpHost }
    jmapUrl = p.jmap_url ?? ''
    useJmap = !!p.jmap_url
    discoveryHint = m.account_setup_provider_hint_applied({
      provider: p.display_name,
    })
  }

  // ── Step navigation ─────────────────────────────────────────
  // Step metadata drives the numbered progress indicator + the
  // section headers.  Keep `icon` keys in sync with the Icon
  // component's name union.
  // Step metadata: titles are *getters* so they re-resolve when
  // the user switches locale at runtime — paraglide message
  // calls re-run on every access, no cache to invalidate.
  const steps: ReadonlyArray<WizardStep> = [
    { title: () => m.account_setup_step_your_information(), icon: 'address-book' },
    { title: () => m.account_setup_step_imap(), icon: 'email-envelope' },
    { title: () => m.account_setup_step_smtp(), icon: 'sent' },
    { title: () => m.account_setup_step_nextcloud(), icon: 'cloud' },
    { title: () => m.account_setup_step_dav(), icon: 'calendar' },
  ]
  const totalSteps = steps.length
  /** Index of the step where `submit()` persists the mail account.
   *  Everything after it runs against an already-saved account. */
  const submitStep = 2

  function nextStep() {
    error = ''
    if (step === 0 && (!displayName.trim() || !email.trim())) {
      error = m.account_setup_validation_step0()
      return
    }
    if (step === 1 && (!imapHost.trim() || !password)) {
      error = m.account_setup_validation_step1()
      return
    }
    if (step === 2 && !smtpHost.trim()) {
      error = m.account_setup_validation_step2()
      return
    }
    step++
  }

  function prevStep() {
    error = ''
    step--
  }

  function handleCancel() {
    if (!canCancel) return
    // Once the mail account is saved (i.e. the user is on the
    // optional Nextcloud step), closing the wizard must land in the
    // normal "account exists" flow, not the pre-setup cancel path —
    // the parent needs to reload the account list either way.
    if (accountCreated) {
      oncomplete()
      return
    }
    oncancel?.()
  }

  // ── Optional Nextcloud step (#413) ──────────────────────────
  // The mail account is persisted at the end of the SMTP step; the
  // last step offers the Nextcloud Login Flow v2 connect that used
  // to live only in Settings. Skipping is always possible.
  interface NcCapabilitiesLite {
    caldav: boolean
    carddav: boolean
    tasks?: boolean
  }
  interface NcAccountLite {
    id: string
    server_url: string
    username: string
    display_name?: string | null
    capabilities?: NcCapabilitiesLite | null
  }
  /** True once `add_account` succeeded — the wizard's remaining
   *  steps are optional extras on top of a saved account. */
  let accountCreated = $state(false)
  let ncAccount = $state<NcAccountLite | null>(null)

  function onNcConnected(acct: NcAccountLite) {
    ncAccount = acct
    // First-time sync (#318): a freshly-connected NC has no local
    // contacts/calendars yet — kick the initial pulls off in the
    // background so the integration views aren't empty when the
    // user lands in the app. Fire-and-forget: failures show up in
    // the Settings sync rows, not here.
    void seedInitialSync(acct)
  }

  // ── Contacts & Calendar source step (#413) ──────────────────
  // Lets contacts/calendars come from somewhere other than the
  // Nextcloud account: a separate CardDAV/CalDAV server, or a
  // purely local store. "skip" is the default — with a Nextcloud
  // connected there's usually nothing extra to configure.
  type DavChoice = 'skip' | 'dav' | 'local'
  let davChoice = $state<DavChoice>('skip')
  let davDisplayName = $state('')
  let davServerUrl = $state('')
  let davUsername = $state('')
  let davPassword = $state('')
  let davUseContacts = $state(true)
  let davUseCalendars = $state(true)
  let davSaving = $state(false)
  let davError = $state('')
  /** Set once a source was added successfully — locks the step
   *  into its confirmation state. */
  let davConfigured = $state<{ kind: 'dav' | 'local'; name: string } | null>(null)

  // Self-signed cert support for the DAV form — same probe →
  // fingerprint prompt → retry flow the IMAP submit and the
  // Nextcloud connect card use (#253). Scoped state so trusting a
  // DAV cert can't cross-fire the IMAP flow's `submit()` retry.
  let davTrustedCerts = $state<TrustedCert[]>([])
  let davPendingCert = $state<ProbedCert | null>(null)

  /** Host + port of the typed DAV server URL, https/443 defaults —
   *  the target `probe_server_certificate` needs. */
  function davHostPort(): { host: string; port: number } | null {
    const url = davServerUrl.trim()
    const normalised = /^https?:\/\//.test(url) ? url : `https://${url}`
    try {
      const u = new URL(normalised)
      return {
        host: u.hostname,
        port: u.port ? Number.parseInt(u.port, 10) : 443,
      }
    } catch {
      return null
    }
  }

  async function handleDavCertError() {
    davPendingCert = null
    const target = davHostPort()
    if (!target) {
      davError = m.nextcloud_connect_error_parse_url()
      return
    }
    try {
      davPendingCert = await api.accounts.probeServerCertificate({
        host: target.host,
        port: target.port,
      })
    } catch (e: any) {
      davError = m.account_setup_cert_probe_failed({
        reason: formatError(e) || m.nextcloud_connect_unknown_error(),
      })
    }
  }

  function trustDavPendingCert() {
    if (!davPendingCert) return
    davTrustedCerts = mergeTrustedCerts(davTrustedCerts, toTrustedCerts([davPendingCert]))
    davPendingCert = null
    void addDavSource()
  }

  async function addDavSource() {
    davError = ''
    if (!davUseContacts && !davUseCalendars) {
      davError = m.account_setup_dav_validation_kinds()
      return
    }
    if (
      davChoice === 'dav' &&
      (!davServerUrl.trim() || !davUsername.trim() || !davPassword)
    ) {
      davError = m.account_setup_dav_validation_server()
      return
    }
    davSaving = true
    try {
      if (davChoice === 'dav') {
        const name = davDisplayName.trim() || davServerUrl.trim()
        const acct = await api.nextcloud.addDavAccount({
          displayName: name,
          serverUrl: davServerUrl.trim(),
          username: davUsername.trim(),
          password: davPassword,
          useContacts: davUseContacts,
          useCalendars: davUseCalendars,
          // Grows when the user accepts a self-signed cert via the
          // prompt below; the backend persists it on the account so
          // every later sync pins the same chain.
          trustedCerts: davTrustedCerts.length > 0 ? davTrustedCerts : null,
        })
        // First pull in the background so the views aren't empty —
        // same posture as the Nextcloud step (#318).
        if (davUseContacts) {
          void api.contacts.syncNextcloudContacts({ ncId: acct.id }).catch((e) =>
            console.warn('initial CardDAV sync failed:', e),
          )
        }
        if (davUseCalendars) {
          void api.calendar.syncNextcloudCalendars({ ncId: acct.id }).catch((e) =>
            console.warn('initial CalDAV sync failed:', e),
          )
        }
        davConfigured = { kind: 'dav', name }
      } else {
        const name = davDisplayName.trim() || m.account_setup_dav_local_default_name()
        await api.nextcloud.addLocalDavAccount({
          displayName: name,
          useContacts: davUseContacts,
          useCalendars: davUseCalendars,
        })
        davConfigured = { kind: 'local', name }
      }
    } catch (e: any) {
      const msg = formatError(e) || m.account_setup_dav_add_failed()
      // TLS trust failure on the DAV server → probe + fingerprint
      // prompt instead of a raw error (local stores never hit this
      // branch — they make no network calls).
      if (davChoice === 'dav' && looksLikeCertError(msg)) {
        davError = ''
        void handleDavCertError()
      } else {
        davError = msg
      }
    } finally {
      davSaving = false
    }
  }

  async function seedInitialSync(acct: NcAccountLite) {
    const caps = acct.capabilities
    if (!caps) return
    const jobs: Promise<unknown>[] = []
    if (caps.carddav) {
      jobs.push(api.contacts.syncNextcloudContacts({ ncId: acct.id }))
    }
    if (caps.caldav) {
      jobs.push(api.calendar.syncNextcloudCalendars({ ncId: acct.id }))
    }
    await Promise.allSettled(jobs)
    // Task lists piggy-back on CalDAV but need their own discovery
    // + per-list sync round-trip (#92).
    if (caps.tasks && caps.caldav) {
      try {
        const lists = await api.tasks.syncNextcloudTaskLists({ ncId: acct.id })
        await Promise.allSettled(
          lists.map((l) =>
            api.tasks.syncNextcloudTasks({ ncId: acct.id, listId: l.id }),
          ),
        )
      } catch (e) {
        console.warn('initial task-list sync failed:', e)
      }
    }
  }

  // ── Auto-fill server settings from email domain ─────────────
  // When the user blurs the email field we ask the backend to
  // probe Mozilla autoconfig and DNS SRV for that domain. If
  // anything comes back we prefill the IMAP/SMTP fields with the
  // discovered hosts/ports — the user can still edit them on the
  // next step. If nothing comes back we fall back to the naive
  // `imap.<domain>` / `smtp.<domain>` heuristic so the form
  // doesn't look completely empty.
  let discovering = $state(false)
  let discoveryHint = $state<string | null>(null)

  interface DiscoveredAccount {
    imap_host: string
    imap_port: number
    imap_tls: boolean
    smtp_host: string
    smtp_port: number
    smtp_tls: boolean
    source: 'autoconfig-domain' | 'autoconfig-ispdb' | 'srv' | 'preset'
    confirm: boolean
  }

  /** Servers outside of the mail domain, named by DNS records that anyone
   *  on the way could have forged.  They only get into the form, and with
   *  it the password, once the user agrees. */
  let unconfirmed = $state<{ servers: DiscoveredAccount; domain: string } | null>(null)

  function answerUnconfirmed(use: boolean) {
    if (!unconfirmed) return
    const { servers, domain } = unconfirmed
    unconfirmed = null
    if (use) fillFound(servers)
    else fillGuess(domain)
  }

  type Server = { host: string; port?: number }

  /** Fill in what the user hasn't typed. */
  function fill(imap: Server, smtp: Server) {
    if (!imapHost) {
      filled.imapHost = imapHost = imap.host
      if (imap.port) imapPort = imap.port
    }
    if (!smtpHost) {
      filled.smtpHost = smtpHost = smtp.host
      if (smtp.port) smtpPort = smtp.port
    }
  }

  function fillFound(found: DiscoveredAccount) {
    fill(
      { host: found.imap_host, port: found.imap_port },
      { host: found.smtp_host, port: found.smtp_port },
    )
    const label =
      found.source === 'autoconfig-domain'
        ? m.account_setup_discovery_label_provider()
        : found.source === 'autoconfig-ispdb'
          ? m.account_setup_discovery_label_ispdb()
          : found.source === 'preset'
            ? m.account_setup_discovery_label_preset()
            : m.account_setup_discovery_label_srv()
    discoveryHint = m.account_setup_discovery_hint_found({ source: label })
  }

  /** When discovery returns nothing. */
  function fillGuess(domain: string) {
    fill({ host: `imap.${domain}` }, { host: `smtp.${domain}` })
    discoveryHint = m.account_setup_discovery_hint_fallback({ domain })
  }

  let lastDiscovery = 0
  async function autoFillServers() {
    if (!email.includes('@')) return
    const domain = email.split('@')[1].trim().toLowerCase()
    if (!domain) return
    // A hand-picked preset wins over anything the email domain says —
    // the user explicitly chose it. Auto-matched presets get
    // re-evaluated so changing the address to another provider's
    // domain doesn't leave stale settings behind.
    if (selectedPresetId !== 'auto' && !presetAutoApplied) return
    const matched = presets.find((p) =>
      p.domains.includes(domain),
    )
    if (matched) {
      if (matched.id !== selectedPresetId) applyPreset(matched.id, true)
      return
    }
    if (domain === filled.domain && (unconfirmed || (imapHost && smtpHost))) return
    unconfirmed = null
    selectedPresetId = 'auto'
    presetAutoApplied = false
    // Only what the user typed stays.
    if (imapHost === filled.imapHost) imapHost = ''
    if (smtpHost === filled.smtpHost) smtpHost = ''
    jmapUrl = ''
    useJmap = false
    filled = { domain, imapHost: '', smtpHost: '' }
    discoveryHint = null
    discovering = true
    const mine = ++lastDiscovery
    try {
      const found = await api.accounts.discoverAccountSettings({
        email: email.trim(),
      })
      // Meanwhile the address or the provider was changed.
      if (filled.domain !== domain) return
      if (found) {
        if (found.confirm) unconfirmed = { servers: found, domain }
        else fillFound(found)
        return
      }
    } catch (e) {
      console.warn('discover_account_settings failed:', e)
    } finally {
      if (mine === lastDiscovery) discovering = false
    }
    if (filled.domain !== domain) return

    fillGuess(domain)
  }

  // ── TLS-trust prompt state ─────────────────────────────────
  // When test_connection fails because the IMAP server's cert
  // can't be validated, we show a prompt that lets the user trust
  // the chain and retry. The flow:
  //   1. submit() catches the cert error from test_connection
  //   2. invoke probe_server_certificate to capture the full chain
  //   3. show fingerprints + "Trust this server" button
  //   4. user confirms → every cert in the chain gets added to
  //      trustedCerts → retry submit
  // The list rides through to add_account so the saved account
  // remembers the trust decision and uses it on future connects.
  // The issuers are trusted too, so a renewal by the user's own CA
  // doesn't drop the user back into this
  // prompt.
  /** One entry per server whose certificate the user has to confirm. */
  let pendingCerts = $state<ProbedCert[]>([])
  let trustedCerts = $state<TrustedCert[]>([])

  /** Heuristic: does this error message look like it came from a
      TLS cert validation failure? rustls's wording is fairly stable
      ("invalid peer certificate", "UnknownIssuer", etc.) but we
      cast a wide net to be tolerant of OS-level wrappers. */
  function looksLikeCertError(message: string): boolean {
    const m = message.toLowerCase()
    return (
      m.includes('certificate') ||
      m.includes('cert ') ||
      m.includes('unknownissuer') ||
      m.includes('untrustedissuer') ||
      m.includes('badcertificate') ||
      m.includes('tls handshake')
    )
  }

  async function handleCertError() {
    pendingCerts = []
    try {
      pendingCerts = await api.accounts.probeMailCertificates({
        imapHost: imapHost.trim(),
        imapPort,
        smtpHost: smtpHost.trim(),
        smtpPort,
      })
    } catch (e: any) {
      error = m.account_setup_cert_probe_failed({
        reason: formatError(e) || m.nextcloud_connect_unknown_error(),
      })
    }
  }

  function trustPendingCert() {
    trustedCerts = mergeTrustedCerts(trustedCerts, toTrustedCerts(pendingCerts))
    pendingCerts = []
    void submit()
  }

  function dismissCertPrompt() {
    pendingCerts = []
  }

  // ── Submit ──────────────────────────────────────────────────
  async function submit() {
    error = ''
    saving = true

    try {
      // Probe the IMAP server with the entered credentials *before*
      // persisting anything. This turns "saved a bad account and
      // everything breaks silently on first fetch" into a clear,
      // immediate error the user can act on (wrong host, wrong port,
      // TLS failure, bad password — all surface here). `trustedCerts`
      // grows when the user accepts a self-signed cert via the
      // prompt below, so the same probe will pass on the retry.
      await api.accounts.testConnection({
        host: imapHost.trim(),
        port: imapPort,
        username: email.trim(),
        password,
        trustedCerts: trustedCerts.length > 0 ? trustedCerts : null,
      })

      // Generate a simple unique ID for this account.
      // crypto.randomUUID() is available in all modern browsers
      // (and Tauri's webview).
      const id = crypto.randomUUID()

      // Call the Rust backend to save this account. The password is
      // handed over as a separate argument so the Rust side can stash
      // it in the OS keychain — it never gets written to accounts.json.
      await api.accounts.addAccount({
        account: {
          id,
          display_name: displayName.trim(),
          person_name: personName.trim() || null,
          email: email.trim(),
          imap_host: imapHost.trim(),
          imap_port: imapPort,
          smtp_host: smtpHost.trim(),
          smtp_port: smtpPort,
          use_jmap: useJmap,
          jmap_url: jmapUrl.trim() || null,
          signature: signature.trim() || null,
          folder_icons: [],
          // `trustedCerts` already carries `added_at` from when the
          // user accepted each cert, so it ships through unchanged.
          trusted_certs: trustedCerts,
        },
        password,
      })

      // Success! The mail account exists now — move on to the
      // optional Nextcloud step instead of closing the wizard.
      // `oncomplete` fires when the user finishes or skips it.
      accountCreated = true
      error = ''
      step = submitStep + 1
    } catch (e: any) {
      const msg = formatError(e) || m.account_setup_save_failed()
      if (looksLikeCertError(msg)) {
        // Don't surface the raw error — the prompt explains the
        // situation more clearly. Kick off the cert probe in the
        // background; UI shows a spinner until it returns.
        error = ''
        void handleCertError()
      } else {
        error = msg
      }
    } finally {
      saving = false
    }
  }
</script>

<WizardShell
  title={m.account_setup_welcome_title()}
  subtitle={m.account_setup_welcome_subtitle()}
  {steps}
  {step}
  oncancel={canCancel ? handleCancel : undefined}
>
      <!-- On every step up to the login test, as DNS may answer after the
           user went on. -->
      {#if unconfirmed && step <= submitStep}
        <div
          class="mb-4 p-3 rounded-lg border border-warning-500/40 bg-warning-500/10 text-sm"
          role="alert"
        >
          <p class="flex items-start gap-2">
            <Icon name="warning" size={16} />
            <span class="min-w-0">
              {m.account_setup_discovery_confirm_body({ domain: unconfirmed.domain })}
            </span>
          </p>
          <ul class="my-2 font-mono text-xs wrap-break-word">
            <li>{m.account_setup_step_imap()}: {unconfirmed.servers.imap_host}</li>
            <li>{m.account_setup_step_smtp()}: {unconfirmed.servers.smtp_host}</li>
          </ul>
          <div class="flex gap-2">
            <button
              type="button"
              class="btn btn-sm preset-outlined-surface-500"
              onclick={() => answerUnconfirmed(true)}
            >
              {m.account_setup_discovery_confirm_use()}
            </button>
            <button
              type="button"
              class="btn btn-sm preset-outlined-surface-500"
              onclick={() => answerUnconfirmed(false)}
            >
              {m.account_setup_discovery_confirm_skip()}
            </button>
          </div>
        </div>
      {/if}

      <!-- Step 0: Basic info -->
      {#if step === 0}
        <div>
          <label class="block mb-4">
            <span class="text-sm font-medium text-surface-700 dark:text-surface-300">{m.account_setup_account_name_label()}</span>
            <div class="relative mt-1">
              <span class="absolute left-2.5 top-1/2 -translate-y-1/2 text-surface-400 pointer-events-none flex items-center" aria-hidden="true">
                <Icon name="design-palette" size={14} />
              </span>
              <input
                type="text"
                bind:value={displayName}
                placeholder={m.account_setup_account_name_placeholder()}
                class="input w-full pl-8 pr-3 py-2 rounded-lg"
              />
            </div>
            <span class="block text-xs text-surface-500 mt-1">
              {m.account_setup_account_name_hint()}
            </span>
          </label>
          <label class="block mb-4">
            <span class="text-sm font-medium text-surface-700 dark:text-surface-300">{m.account_setup_your_name_label()}</span>
            <div class="relative mt-1">
              <span class="absolute left-2.5 top-1/2 -translate-y-1/2 text-surface-400 pointer-events-none flex items-center" aria-hidden="true">
                <Icon name="contacts" size={14} />
              </span>
              <input
                type="text"
                bind:value={personName}
                placeholder={m.account_setup_your_name_placeholder()}
                class="input w-full pl-8 pr-3 py-2 rounded-lg"
              />
            </div>
            <span class="block text-xs text-surface-500 mt-1">
              {m.account_setup_your_name_hint()}
            </span>
          </label>
          <label class="block mb-4">
            <span class="text-sm font-medium text-surface-700 dark:text-surface-300">{m.account_setup_email_label()}</span>
            <div class="relative mt-1">
              <span class="absolute left-2.5 top-1/2 -translate-y-1/2 text-surface-400 pointer-events-none flex items-center" aria-hidden="true">
                <Icon name="email-envelope" size={14} />
              </span>
              <input
                type="email"
                bind:value={email}
                placeholder={m.account_setup_email_placeholder()}
                class="input w-full pl-8 pr-3 py-2 rounded-lg"
                onblur={autoFillServers}
                disabled={discovering}
              />
            </div>
            {#if discovering}
              <span class="text-xs text-surface-500 mt-1 flex items-center gap-1">
                <Icon name="loading" size={12} />
                {m.account_setup_email_discovering()}
              </span>
            {:else if discoveryHint}
              <span class="text-xs text-surface-500 mt-1 flex items-center gap-1">
                <Icon name="info" size={12} />
                {discoveryHint}
              </span>
            {/if}
          </label>

          <!-- Provider pick-list (#413).  Picking a known provider
               copies its published server settings into the IMAP/SMTP
               steps — discovery is no longer the only path.  The
               fields on the next steps stay editable, so manual
               override always works. -->
          <label class="block mb-4">
            <span class="text-sm font-medium text-surface-700 dark:text-surface-300">{m.account_setup_provider_label()}</span>
            <Select
              class="w-full mt-1"
              bind:value={selectedPresetId}
              options={[
                { value: 'auto', label: m.account_setup_provider_auto() },
                ...presets.map((p) => ({ value: p.id, label: p.display_name })),
              ]}
              onchange={(v) => applyPreset(v)}
            />
            <span class="block text-xs text-surface-500 mt-1">
              {m.account_setup_provider_hint()}
            </span>
          </label>
        </div>

      <!-- Step 1: IMAP settings -->
      {:else if step === 1}
        <div>
          <p class="text-sm text-surface-500 mb-4">
            {m.account_setup_imap_explainer()}
          </p>
          <!-- Preset-specific requirement (#413): some providers ship
               with remote access off, or reject the normal account
               password over IMAP.  Surface that *before* the user
               types credentials that can't work. -->
          {#if activePreset?.hint === 'enable-remote-access'}
            <div class="text-xs text-surface-600 dark:text-surface-400 mb-4 p-3 rounded-lg border border-warning-500/40 bg-warning-500/5 flex items-start gap-2">
              <span class="mt-0.5"><Icon name="warning" size={14} /></span>
              <span>{m.account_setup_provider_hint_enable_remote_access({ provider: activePreset.display_name })}</span>
            </div>
          {/if}
          <label class="block mb-4">
            <span class="text-sm font-medium text-surface-700 dark:text-surface-300">{m.account_setup_imap_server_label()}</span>
            <div class="relative mt-1">
              <span class="absolute left-2.5 top-1/2 -translate-y-1/2 text-surface-400 pointer-events-none flex items-center" aria-hidden="true">
                <Icon name="cloud" size={14} />
              </span>
              <input
                type="text"
                bind:value={imapHost}
                placeholder={m.account_setup_imap_server_placeholder()}
                class="input w-full pl-8 pr-3 py-2 rounded-lg"
              />
            </div>
          </label>
          <label class="block mb-4">
            <span class="text-sm font-medium text-surface-700 dark:text-surface-300">{m.account_setup_port_label()}</span>
            <input
              type="number"
              bind:value={imapPort}
              class="input w-full mt-1 px-3 py-2 rounded-lg"
            />
          </label>
          <label class="block mb-4">
            <span class="text-sm font-medium text-surface-700 dark:text-surface-300">{m.account_setup_password_label()}</span>
            <PasswordInput
              bind:value={password}
              placeholder={m.account_setup_password_placeholder()}
              class="mt-1"
              inputClass="pl-8 py-2 rounded-lg"
              autocomplete="current-password"
            >
              <span class="absolute left-2.5 top-1/2 -translate-y-1/2 text-surface-400 pointer-events-none flex items-center" aria-hidden="true">
                <Icon name="lock" size={14} />
              </span>
            </PasswordInput>
            <span class="block text-xs text-surface-500 mt-1">
              {m.account_setup_password_hint()}
            </span>
            {#if activePreset?.hint === 'app-password'}
              <span class="block text-xs text-warning-600 dark:text-warning-400 mt-1">
                {m.account_setup_provider_hint_app_password({ provider: activePreset.display_name })}
              </span>
            {/if}
          </label>
        </div>

      <!-- Step 2: SMTP settings -->
      {:else if step === 2}
        <div>
          <p class="text-sm text-surface-500 mb-4">
            {m.account_setup_smtp_explainer()}
          </p>
          <label class="block mb-4">
            <span class="text-sm font-medium text-surface-700 dark:text-surface-300">{m.account_setup_smtp_server_label()}</span>
            <div class="relative mt-1">
              <span class="absolute left-2.5 top-1/2 -translate-y-1/2 text-surface-400 pointer-events-none flex items-center" aria-hidden="true">
                <Icon name="cloud" size={14} />
              </span>
              <input
                type="text"
                bind:value={smtpHost}
                placeholder={m.account_setup_smtp_server_placeholder()}
                class="input w-full pl-8 pr-3 py-2 rounded-lg"
              />
            </div>
          </label>
          <label class="block mb-4">
            <span class="text-sm font-medium text-surface-700 dark:text-surface-300">{m.account_setup_port_label()}</span>
            <input
              type="number"
              bind:value={smtpPort}
              class="input w-full mt-1 px-3 py-2 rounded-lg"
            />
          </label>

          <!-- JMAP toggle.  A modern protocol some servers offer
               in addition to (or instead of) IMAP/SMTP. -->
          <div class="flex items-center justify-between gap-3 mb-4 p-3 rounded-lg bg-surface-200/50 dark:bg-surface-700/40">
            <div class="flex items-start gap-2 min-w-0">
              <span class="text-primary-500 mt-0.5"><Icon name="sync" size={16} /></span>
              <div class="min-w-0">
                <span class="block text-sm font-medium text-surface-700 dark:text-surface-200">{m.account_setup_jmap_label()}</span>
                <span class="block text-xs text-surface-500">
                  {m.account_setup_jmap_hint()}
                </span>
              </div>
            </div>
            <Toggle bind:checked={useJmap} label={m.account_setup_jmap_label()} />
          </div>

          <!-- #317 — must be a plain <div>, not a <label>.  A <label>
               wrapping the RichTextEditor redirects click focus to the
               first labelable form control inside (one of the toolbar
               <button>s), so clicking into the contenteditable would
               immediately un-focus the editor and leave the user
               unable to type.  The text below uses a <span> rather
               than a <label for=…> because Tiptap's contenteditable
               isn't a labelable form control. -->
          <div class="block mb-4">
            <span class="text-sm font-medium text-surface-700 dark:text-surface-300">{m.account_setup_signature_label()}</span>
            <!-- #248 — rich-text signature editor.  HTML output rides
                 through unchanged via `Account.signature`; Compose's
                 `signatureBlock` detects the HTML shape and passes it
                 through verbatim (legacy plain-text signatures still
                 work via the same code path). -->
            <div class="signature-editor-shell mt-1">
              <RichTextEditor
                content={signature}
                placeholder={m.account_setup_signature_placeholder()}
                onchange={(html) => (signature = html)}
              />
            </div>
            <span class="block text-xs text-surface-500 mt-1">
              {m.account_setup_signature_hint()}
            </span>
          </div>
        </div>

      <!-- Step 3: optional Nextcloud connect (#413).  Reached only
           after `add_account` succeeded — the shared NextcloudConnect
           card drives the Login Flow v2; the backend persists the
           account itself. -->
      {:else if step === 3}
        <div>
          <p class="text-sm text-surface-500 mb-4">
            {m.account_setup_nextcloud_explainer()}
          </p>
          {#if ncAccount}
            <div class="mb-4 p-3 rounded-lg border border-success-500/30 bg-success-500/5 text-sm text-surface-700 dark:text-surface-300 flex items-start gap-2">
              <span class="text-success-500 mt-0.5"><Icon name="success" size={16} /></span>
              <span>
                {m.account_setup_nextcloud_connected({
                  user: ncAccount.display_name ?? ncAccount.username,
                  server: ncAccount.server_url,
                })}
              </span>
            </div>
          {:else}
            <NextcloudConnect onconnected={onNcConnected} />
          {/if}
        </div>

      <!-- Step 4: contacts & calendar source (#413).  Optional like
           the Nextcloud step; "no extra source" is the default. -->
      {:else if step === 4}
        <div>
          <p class="text-sm text-surface-500 mb-4">
            {m.account_setup_dav_explainer()}
          </p>

          {#if davConfigured}
            <div class="mb-4 p-3 rounded-lg border border-success-500/30 bg-success-500/5 text-sm text-surface-700 dark:text-surface-300 flex items-start gap-2">
              <span class="text-success-500 mt-0.5"><Icon name="success" size={16} /></span>
              <span>
                {#if davConfigured.kind === 'dav'}
                  {m.account_setup_dav_added_dav({ name: davConfigured.name })}
                {:else}
                  {m.account_setup_dav_added_local({ name: davConfigured.name })}
                {/if}
              </span>
            </div>
          {:else}
            <!-- Source choice -->
            <div class="space-y-2 mb-4">
              {#each [
                { value: 'skip', label: m.account_setup_dav_option_skip(), hint: m.account_setup_dav_option_skip_hint() },
                { value: 'dav', label: m.account_setup_dav_option_dav(), hint: m.account_setup_dav_option_dav_hint() },
                { value: 'local', label: m.account_setup_dav_option_local(), hint: m.account_setup_dav_option_local_hint() },
              ] as opt (opt.value)}
                <label class="flex items-start gap-2 p-3 rounded-lg cursor-pointer border transition-colors {davChoice === opt.value
                  ? 'border-primary-500/60 bg-primary-500/5'
                  : 'border-surface-300 dark:border-surface-600 hover:bg-surface-200/40 dark:hover:bg-surface-700/30'}">
                  <input
                    type="radio"
                    class="radio mt-0.5"
                    name="dav-source-choice"
                    value={opt.value}
                    bind:group={davChoice}
                  />
                  <span class="min-w-0">
                    <span class="block text-sm font-medium text-surface-700 dark:text-surface-200">{opt.label}</span>
                    <span class="block text-xs text-surface-500">{opt.hint}</span>
                  </span>
                </label>
              {/each}
            </div>

            {#if davChoice !== 'skip'}
              <label class="block mb-3">
                <span class="text-sm font-medium text-surface-700 dark:text-surface-300">{m.account_setup_dav_display_name_label()}</span>
                <input
                  type="text"
                  bind:value={davDisplayName}
                  placeholder={m.account_setup_dav_display_name_placeholder()}
                  class="input w-full mt-1 px-3 py-2 rounded-lg"
                />
              </label>
            {/if}

            {#if davChoice === 'dav'}
              <label class="block mb-3">
                <span class="text-sm font-medium text-surface-700 dark:text-surface-300">{m.account_setup_dav_server_url_label()}</span>
                <input
                  type="text"
                  bind:value={davServerUrl}
                  placeholder="https://dav.example.com"
                  class="input w-full mt-1 px-3 py-2 rounded-lg"
                />
              </label>
              <label class="block mb-3">
                <span class="text-sm font-medium text-surface-700 dark:text-surface-300">{m.account_setup_dav_username_label()}</span>
                <input
                  type="text"
                  bind:value={davUsername}
                  class="input w-full mt-1 px-3 py-2 rounded-lg"
                />
              </label>
              <label class="block mb-3">
                <span class="text-sm font-medium text-surface-700 dark:text-surface-300">{m.account_setup_dav_password_label()}</span>
                <PasswordInput
                  bind:value={davPassword}
                  class="mt-1"
                  inputClass="pl-3 py-2 rounded-lg"
                  autocomplete="current-password"
                />
              </label>
            {/if}

            {#if davChoice !== 'skip'}
              <div class="flex items-center gap-6 mb-4">
                <div class="flex items-center gap-2">
                  <Toggle bind:checked={davUseContacts} label={m.account_setup_dav_use_contacts()} />
                  <span class="text-sm text-surface-700 dark:text-surface-300">{m.account_setup_dav_use_contacts()}</span>
                </div>
                <div class="flex items-center gap-2">
                  <Toggle bind:checked={davUseCalendars} label={m.account_setup_dav_use_calendars()} />
                  <span class="text-sm text-surface-700 dark:text-surface-300">{m.account_setup_dav_use_calendars()}</span>
                </div>
              </div>

              {#if davError}
                <div class="text-sm text-error-500 mb-4 p-3 bg-error-500/10 rounded-lg flex items-start gap-2">
                  <span class="mt-0.5"><Icon name="error" size={16} /></span>
                  <span>{davError}</span>
                </div>
              {/if}

              <!-- Self-signed cert trust prompt (#253) — same shape
                   as the IMAP step's, but backed by DAV-scoped state
                   so trusting retries addDavSource, not submit(). -->
              {#if davPendingCert}
                <div class="mb-4 p-4 rounded-lg border border-warning-500/40 bg-warning-500/5">
                  <p class="text-sm font-medium mb-1 flex items-center gap-2">
                    <Icon name="lock" size={16} />
                    {m.account_setup_cert_title()}
                  </p>
                  <p class="text-xs text-surface-500 mb-3">
                    {m.account_setup_dav_cert_explainer()}
                  </p>
                  <p class="text-xs mb-1"><span class="text-surface-500">{m.account_setup_cert_host_label()}</span> <span class="font-mono">{davPendingCert.host}</span></p>
                  <div class="text-xs mb-3">
                    <p class="text-surface-500 mb-1">
                      {m.account_setup_cert_fingerprint({ count: davPendingCert.chain.length - 1 })}
                    </p>
                    <ul class="space-y-1">
                      {#each davPendingCert.chain as entry, i (entry.sha256)}
                        <li class="font-mono break-all">
                          <span class="text-surface-500">{i === 0 ? m.account_settings_cert_leaf() : m.account_settings_cert_intermediate({ n: i })}</span>
                          {entry.sha256}
                        </li>
                      {/each}
                    </ul>
                  </div>
                  <div class="flex gap-2">
                    <button
                      type="button"
                      class="btn btn-sm preset-filled-primary-500"
                      onclick={trustDavPendingCert}
                    >{m.account_setup_cert_button_trust()}</button>
                    <button
                      type="button"
                      class="btn btn-sm preset-outlined-surface-500"
                      onclick={() => (davPendingCert = null)}
                    >{m.account_setup_cert_button_cancel()}</button>
                  </div>
                </div>
              {/if}

              {#if davTrustedCerts.length > 0 && !davPendingCert}
                <div class="mb-4 p-3 rounded-lg border border-success-500/30 bg-success-500/5 text-xs text-surface-600 dark:text-surface-400 flex items-center gap-2">
                  <Icon name="verified" size={14} />
                  {m.account_setup_cert_trusting({ count: davTrustedCerts.length })}
                </div>
              {/if}

              <button
                class="btn preset-filled-primary-500 flex items-center gap-1"
                onclick={addDavSource}
                disabled={davSaving}
              >
                {#if davSaving}
                  <Icon name="loading" size={14} />
                  {m.account_setup_dav_button_adding()}
                {:else}
                  <Icon name="plus" size={14} />
                  {m.account_setup_dav_button_add()}
                {/if}
              </button>
            {/if}
          {/if}
        </div>
      {/if}

      <!-- Error message -->
      {#if error}
        <div class="text-sm text-error-500 mb-4 p-3 bg-error-500/10 rounded-lg flex items-start gap-2">
          <span class="mt-0.5"><Icon name="error" size={16} /></span>
          <span>{error}</span>
        </div>
      {/if}

      <!-- TLS-trust prompt. Shown when test_connection failed with a
           cert error and probe_server_certificate succeeded in
           capturing the leaf cert. The user gets the SHA-256 to
           compare against their server, then chooses whether to
           trust it for this account. -->
      {#if pendingCerts.length > 0}
        <div class="mb-4 p-4 rounded-lg border border-warning-500/40 bg-warning-500/5">
          <p class="text-sm font-medium mb-1 flex items-center gap-2">
            <Icon name="lock" size={16} />
            {m.account_setup_cert_title()}
          </p>
          <p class="text-xs text-surface-500 mb-3">
            {m.account_setup_cert_explainer()}
          </p>
          {#each pendingCerts as probed}
            <p class="text-xs mb-1"><span class="text-surface-500">{m.account_setup_cert_host_label()}</span> <span class="font-mono">{probed.host}</span></p>
            <div class="text-xs mb-3">
              <p class="text-surface-500 mb-1">
                {m.account_setup_cert_fingerprint({ count: probed.chain.length - 1 })}
              </p>
              <ul class="space-y-1">
                {#each probed.chain as entry, i (entry.sha256)}
                  <li class="font-mono break-all">
                    <span class="text-surface-500">{i === 0 ? m.account_settings_cert_leaf() : m.account_settings_cert_intermediate({ n: i })}</span>
                    {entry.sha256}
                  </li>
                {/each}
              </ul>
            </div>
          {/each}
          <div class="flex gap-2">
            <button
              type="button"
              class="btn btn-sm preset-filled-primary-500"
              onclick={trustPendingCert}
            >{m.account_setup_cert_button_trust()}</button>
            <button
              type="button"
              class="btn btn-sm preset-outlined-surface-500"
              onclick={dismissCertPrompt}
            >{m.account_setup_cert_button_cancel()}</button>
          </div>
        </div>
      {/if}

      {#if trustedCerts.length > 0 && pendingCerts.length === 0}
        <div class="mb-4 p-3 rounded-lg border border-success-500/30 bg-success-500/5 text-xs text-surface-600 dark:text-surface-400 flex items-center gap-2">
          <Icon name="verified" size={14} />
          {m.account_setup_cert_trusting({ count: trustedCerts.length })}
        </div>
      {/if}

      <!-- Navigation buttons.  Back is hidden on the Nextcloud step:
           the mail account is already saved at that point, so going
           "back" into the credential steps would suggest edits that
           won't be re-submitted. -->
      <div class="flex justify-between mt-6">
        {#if step > 0 && step <= submitStep}
          <button class="btn preset-outlined-surface-500 flex items-center gap-1" onclick={prevStep}>
            <Icon name="arrow-left" size={14} />
            {m.account_setup_button_back()}
          </button>
        {:else}
          <div></div>
        {/if}

        {#if step < submitStep}
          <button class="btn preset-filled-primary-500 flex items-center gap-1" onclick={nextStep}>
            {m.account_setup_button_next()}
            <Icon name="arrow-right" size={14} />
          </button>
        {:else if step === submitStep}
          <button
            class="btn preset-filled-primary-500 flex items-center gap-1"
            onclick={submit}
            disabled={saving}
          >
            {#if saving}
              <Icon name="loading" size={14} />
              {m.account_setup_button_saving()}
            {:else}
              <Icon name="add-account" size={14} />
              {m.account_setup_button_add_account()}
            {/if}
          </button>
        {:else if step < totalSteps - 1}
          <button
            class="btn preset-filled-primary-500 flex items-center gap-1"
            onclick={() => {
              error = ''
              step++
            }}
          >
            {#if ncAccount}
              {m.account_setup_button_next()}
            {:else}
              {m.account_setup_button_skip()}
            {/if}
            <Icon name="arrow-right" size={14} />
          </button>
        {:else}
          <button
            class="btn preset-filled-primary-500 flex items-center gap-1"
            onclick={() => oncomplete()}
          >
            <Icon name="success" size={14} />
            {m.account_setup_button_finish()}
          </button>
        {/if}
      </div>
</WizardShell>

<style>
  /* #248 — fixed-height shell so the embedded `RichTextEditor`
     has bounded vertical room (its scroller is `flex-1 min-h-0`).
     Same shape as the signature shell in AccountSettings. */
  :global(.signature-editor-shell) {
    height: 16rem;
    min-height: 16rem;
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
