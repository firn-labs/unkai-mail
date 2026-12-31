<script lang="ts">
  /**
   * AccountSetup — a step-by-step wizard for adding a new email account.
   *
   * The first thing users see (no accounts configured yet), and what "Add
   * account" opens later.  Four steps: who it is, the mail servers, a
   * Nextcloud or another source of contacts and calendars, the signature.
   *
   * The account is saved at the end of the second step, after a login
   * worked.  The rest is optional and works on a saved account.  Going
   * back keeps what was entered, and another login is tested and saved
   * again.
   *
   * `oncomplete` fires at the end, `oncancel` before the account exists.
   * On the first launch there is no way to cancel.
   */

  import * as api from './api'
  import { setupSave, type SetupEntry } from './accountSetup'
  import { accountsStore, changeAccount } from './accountsStore.svelte'
  import type { ProbedCert, TrustedCert } from './api'
  import CertFingerprints from './CertFingerprints.svelte'
  import { looksLikeCertError, mergeTrustedCerts, toTrustedCerts } from './certTrust'
  import { formatError } from './errors'
  import { serverHostPort, serverOrigin } from './serverUrl'
  import { probeCertificates } from './probeCertificates'
  import ConfirmServers from './ConfirmServers.svelte'
  import JmapServerFields from './JmapServerFields.svelte'
  import MailImport from './MailImport.svelte'
  import NextcloudConnect from './NextcloudConnect.svelte'
  import Toggle from './Toggle.svelte'
  import PasswordInput from './PasswordInput.svelte'
  import Icon from './Icon.svelte'
  import Notice from './Notice.svelte'
  import WizardShell, { type WizardStep } from './WizardShell.svelte'
  import Select from './Select.svelte'
  import RichTextEditor from './RichTextEditor.svelte'
  import { m } from '../paraglide/messages'

  type ImportTarget = { archiveId?: string; accountId?: string }

  // ── Props ───────────────────────────────────────────────────
  interface Props {
    /** The account is saved and the wizard done.  `imported` is what
     *  the user wants to see of an import that ended meanwhile. */
    oncomplete: (imported?: ImportTarget) => void
    /** The import wizard is open on top of this one. */
    importing?: boolean
    /** When true, the wizard renders an "X" close button.  Set by
     *  the parent only when the user has at least one account
     *  configured already — first-launch must finish the wizard. */
    canCancel?: boolean
    /** Called when the user clicks the close button.  Required when
     *  `canCancel` is true. */
    oncancel?: () => void
  }
  let { oncomplete, importing = $bindable(false), canCancel = false, oncancel }: Props = $props()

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
  // JMAP server. Filled by a provider preset or by looking it up when
  // the user switches to JMAP.
  let jmapUrl = $state('')
  // HTML, empty for none.  Saved in the last step.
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
  /** A preset, 'auto' to find out, or 'other': none of the presets, for
   *  example the user's own server. */
  let selectedPresetId = $state('auto')
  /** True when the provider was found from the typed email domain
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
    if (id === 'auto' || id === 'other') {
      // Nothing to look up if discovery already found this.
      if (id === 'other' && filled.domain) return
      filled.domain = ''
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
    // Not switched on: it may need an API token, IMAP takes the same
    // password as everywhere else.
    useJmap = false
    discoveryHint = m.account_setup_provider_hint_applied({
      provider: p.display_name,
    })
  }

  // ── Step navigation ─────────────────────────────────────────
  // The titles are functions, as they depend on what was entered.
  const steps: ReadonlyArray<WizardStep> = [
    { title: m.account_setup_welcome_title, text: m.account_setup_welcome_subtitle },
    { title: m.account_setup_step_servers, text: m.account_setup_step_servers_text },
    { title: m.account_setup_step_nextcloud, text: m.account_setup_nextcloud_explainer },
    { title: m.account_setup_step_signature, text: m.account_setup_signature_hint },
  ]
  /** The step where `submit()` saves the mail account. */
  const submitStep = 1

  function nextStep() {
    error = ''
    if (step === 0 && (!displayName.trim() || !email.trim())) {
      error = m.account_setup_validation_step0()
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
    // Once the mail account is saved, closing the wizard must land in the
    // normal "account exists" flow, not the pre-setup cancel path —
    // the parent needs to reload the account list either way.
    if (createdId) {
      void finish()
      return
    }
    oncancel?.()
  }

  // ── Optional Nextcloud step (#413) ──────────────────────────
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
  /** Set once `add_account` succeeded. */
  let createdId = $state('')
  let ncAccount = $state<NcAccountLite | null>(null)
  let ncServer = $state('')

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

  async function handleDavCertError() {
    davPendingCert = null
    const target = serverHostPort(davServerUrl)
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
        const server = serverHostPort(davServerUrl)
        if (!server) {
          davError = m.nextcloud_connect_error_parse_url()
          return
        }
        // Not the address as typed: it can hold a password.
        const name = davDisplayName.trim() || server.host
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
        davPassword = ''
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
    discoveryHint = m.account_setup_discovery_hint_found()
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
    if (activePreset && !presetAutoApplied) return
    const noPreset = selectedPresetId === 'other' && !presetAutoApplied
    const matched = noPreset ? undefined : presets.find((p) => p.domains.includes(domain))
    if (matched) {
      if (matched.id !== selectedPresetId) applyPreset(matched.id, true)
      return
    }
    if (domain === filled.domain && (unconfirmed || (imapHost && smtpHost))) return
    unconfirmed = null
    if (!noPreset) {
      selectedPresetId = 'auto'
      presetAutoApplied = false
    }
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
      notAPreset()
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

    notAPreset()
    fillGuess(domain)
  }

  /** Discovery is done and none of the presets fits. */
  function notAPreset() {
    if (selectedPresetId !== 'auto') return
    selectedPresetId = 'other'
    presetAutoApplied = true
  }

  // ── TLS-trust prompt state ─────────────────────────────────
  // When the login test fails because the mail server's cert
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

  async function handleCertError() {
    pendingCerts = []
    try {
      pendingCerts = await probeCertificates({
        imap_host: imapHost,
        imap_port: imapPort,
        smtp_host: smtpHost,
        smtp_port: smtpPort,
        use_jmap: useJmap,
        jmap_url: jmapUrl,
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

  /** Save the signature and close. */
  async function finish(imported?: ImportTarget) {
    if (signature.trim()) {
      try {
        await accountsStore.load()
        await changeAccount(createdId, { signature: signature.trim() })
      } catch (e) {
        // It can be written again in the settings.
        console.warn('failed to save the signature', e)
      }
    }
    oncomplete(imported)
  }

  const entry = $derived<SetupEntry>({
    displayName, personName, email, imapHost, imapPort, smtpHost, smtpPort, useJmap, jmapUrl,
  })
  /** What the account was saved with. */
  let saved = $state.raw<SetupEntry | null>(null)

  // ── Submit ──────────────────────────────────────────────────
  async function submit() {
    error = ''
    const save = setupSave(createdId ? saved : null, entry, password !== '')
    if (save === 'nothing') {
      step = submitStep + 1
      return
    }
    const needsPassword = save !== 'details' && !password
    if (useJmap && (!serverOrigin(jmapUrl) || needsPassword)) {
      error = m.account_setup_validation_jmap()
      return
    }
    if (!useJmap && (!imapHost.trim() || needsPassword)) {
      error = m.account_setup_validation_step1()
      return
    }
    if (!useJmap && !smtpHost.trim()) {
      error = m.account_setup_validation_step2()
      return
    }
    saving = true
    const attempt = entry

    try {
      // Probe the mail server with the entered credentials *before*
      // persisting anything. This turns "saved a bad account and
      // everything breaks silently on first fetch" into a clear,
      // immediate error the user can act on (wrong host, wrong port,
      // TLS failure, bad password — all surface here). `trustedCerts`
      // grows when the user accepts a self-signed cert via the
      // prompt below, so the same probe will pass on the retry.
      const login = {
        username: email.trim(),
        password,
        trustedCerts: trustedCerts.length > 0 ? trustedCerts : null,
      }
      const jmapServer = serverOrigin(jmapUrl)
      if (save === 'details') {
        // No login to test, and the password is in the keychain.
      } else if (useJmap) await api.accounts.testJmapConnection({ jmapUrl: jmapServer ?? '', ...login })
      else await api.accounts.testConnection({ host: imapHost.trim(), port: imapPort, ...login })

      const account = {
        display_name: displayName.trim(),
        person_name: personName.trim() || null,
        email: email.trim(),
        imap_host: imapHost.trim(),
        imap_port: imapPort,
        smtp_host: smtpHost.trim(),
        smtp_port: smtpPort,
        use_jmap: useJmap,
        jmap_url: jmapServer,
        // `trustedCerts` already carries `added_at` from when the
        // user accepted each cert, so it ships through unchanged.
        trusted_certs: trustedCerts,
      }
      if (createdId && save === 'mailbox') {
        await api.accounts.removeAccount({ id: createdId })
        createdId = ''
      }
      // The password is a separate argument, so the Rust side can put it
      // into the OS keychain; it never gets into the account record.
      if (createdId) {
        if (password) await api.accounts.setAccountPassword({ id: createdId, password })
        await changeAccount(createdId, account)
      } else {
        const id = crypto.randomUUID()
        await api.accounts.addAccount({
          account: { id, ...account, signature: null, folder_icons: [] },
          password,
        })
        createdId = id
      }
      saved = attempt
      // From here on only the keychain has it.
      password = ''

      // Success! The mail account exists now — move on to the
      // optional Nextcloud step instead of closing the wizard.
      // `oncomplete` fires when the user finishes or skips it.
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

{#snippet trustPrompt(servers: ProbedCert[], explainer: string, trust: () => void, cancel: () => void)}
  <div class="uk-note warn" role="alert">
    <Icon name="warning" size={18} />
    <div class="uk-tx uk-col gap-2">
      <p class="font-semibold">{m.account_setup_cert_title()}</p>
      <p>{explainer}</p>
      <CertFingerprints {servers} />
      <div class="uk-r">
        <button type="button" class="uk-btn sml" onclick={trust}>{m.account_setup_cert_button_trust()}</button>
        <button type="button" class="uk-btn sml q" onclick={cancel}>{m.account_setup_cert_button_cancel()}</button>
      </div>
    </div>
  </div>
{/snippet}

{#snippet errorNote(text: string)}
  <div class="uk-note err" role="alert">
    <Icon name="error" size={18} />
    <span class="uk-tx wrap-break-word">{text}</span>
  </div>
{/snippet}

{#if importing}
  <!-- Back leads here again, with everything as it was. -->
  <MailImport ondone={(target) => void finish(target)} oncancel={() => (importing = false)} fromSetup />
{:else}
<WizardShell label={m.account_setup_welcome_title()} {steps} {step} oncancel={canCancel ? handleCancel : undefined}>
  <!-- DNS may answer after the user went on. -->
  {#if unconfirmed && !useJmap && step <= submitStep}
    <ConfirmServers
      domain={unconfirmed.domain}
      servers={[
        `${m.account_setup_step_imap()}: ${unconfirmed.servers.imap_host}`,
        `${m.account_setup_step_smtp()}: ${unconfirmed.servers.smtp_host}`,
      ]}
      onanswer={answerUnconfirmed}
    />
  {/if}

  {#if step === 0}
    <label class="uk-lab">
      <span>{m.account_setup_your_name_label()}</span>
      <input type="text" class="uk-fld" bind:value={personName} placeholder={m.account_setup_your_name_placeholder()} autocomplete="name" />
    </label>
    <label class="uk-lab">
      <span>{m.account_setup_email_label()}</span>
      <input
        type="email"
        class="uk-fld"
        bind:value={email}
        placeholder={m.account_setup_email_placeholder()}
        autocomplete="email"
        onblur={autoFillServers}
        disabled={discovering}
      />
      {#if discovering || discoveryHint}
        <span class="uk-sm uk-m uk-r" role="status">
          <Icon name={discovering ? 'loading' : 'info'} size={16} />
          {discovering ? m.account_setup_email_discovering() : discoveryHint}
        </span>
      {/if}
    </label>
    <label class="uk-lab">
      <span>{m.account_setup_account_name_label()}</span>
      <input type="text" class="uk-fld" bind:value={displayName} placeholder={m.account_setup_account_name_placeholder()} />
      <span class="uk-sm uk-m">{m.account_setup_account_name_hint()}</span>
    </label>
    <!-- Not only by discovery (#413): the settings of a known provider
         are filled in and can still be changed. -->
    <div class="uk-lab">
      <span>{m.account_setup_provider_label()}</span>
      <Select
        class="w-full"
        ariaLabel={m.account_setup_provider_label()}
        bind:value={selectedPresetId}
        options={[
          { value: 'auto', label: m.account_setup_provider_auto() },
          ...presets.map((p) => ({ value: p.id, label: p.display_name })),
          { value: 'other', label: m.account_setup_provider_other() },
        ]}
        onchange={(v) => applyPreset(v)}
      />
    </div>
  {:else if step === 1}
    {#if discoveryHint}<Notice text={discoveryHint} />{/if}
    <!-- Above the fields it changes, so that it stays where it is. -->
    <JmapServerFields bind:useJmap bind:url={jmapUrl} {email} mailHost={imapHost} />
    {#if !useJmap}
      <!-- Some providers have IMAP switched off at first (#413). -->
      {#if activePreset?.hint === 'enable-remote-access'}
        <Notice tone="warning" text={m.account_setup_provider_hint_enable_remote_access({ provider: activePreset.display_name })} />
      {/if}
      <div class="grid grid-cols-[minmax(0,1fr)_96px] gap-x-3 gap-y-3.5">
        <label class="uk-lab">
          <span>{m.account_setup_step_imap()}</span>
          <input type="text" class="uk-fld" bind:value={imapHost} placeholder={m.account_setup_imap_server_placeholder()} />
        </label>
        <label class="uk-lab">
          <span>{m.account_setup_port_label()}</span>
          <input type="number" class="uk-fld" bind:value={imapPort} />
        </label>
        <label class="uk-lab">
          <span>{m.account_setup_step_smtp()}</span>
          <input type="text" class="uk-fld" bind:value={smtpHost} placeholder={m.account_setup_smtp_server_placeholder()} />
        </label>
        <label class="uk-lab">
          <span>{m.account_setup_port_label()}</span>
          <input type="number" class="uk-fld" bind:value={smtpPort} />
        </label>
      </div>
    {/if}
    <label class="uk-lab">
      <span>{m.account_setup_password_label()}</span>
      <PasswordInput
        bind:value={password}
        placeholder={createdId
          ? m.account_setup_password_saved_placeholder()
          : useJmap
            ? m.account_setup_jmap_password_placeholder()
            : m.account_setup_password_placeholder()}
        autocomplete="current-password"
      />
      <span class={['uk-sm', !useJmap && activePreset?.hint === 'app-password' ? 'text-warn' : 'uk-m']}>
        {useJmap
          ? m.account_setup_jmap_token_hint()
          : activePreset?.hint === 'app-password'
            ? m.account_setup_provider_hint_app_password({ provider: activePreset.display_name })
            : m.account_setup_password_hint()}
      </span>
    </label>
    {#if trustedCerts.length > 0 && pendingCerts.length === 0}
      <Notice icon="verified" text={m.account_setup_cert_trusting({ count: trustedCerts.length })} />
    {/if}
  {:else if step === 2}
    {#if ncAccount}
      <Notice
        tone="success"
        text={m.account_setup_nextcloud_connected({
          user: ncAccount.display_name ?? ncAccount.username,
          server: ncAccount.server_url,
        })}
      />
    {:else}
      <NextcloudConnect bind:server={ncServer} onconnected={onNcConnected} />
    {/if}

    <hr class="border-(--uk-line)" />
    {#if davConfigured}
      <Notice
        tone="success"
        text={davConfigured.kind === 'dav'
          ? m.account_setup_dav_added_dav({ name: davConfigured.name })
          : m.account_setup_dav_added_local({ name: davConfigured.name })}
      />
    {:else}
      <div class="uk-col gap-3">
        <p class="uk-s2">{m.account_setup_dav_explainer()}</p>
        {#each [{ value: 'dav' as const, label: m.account_setup_dav_option_dav(), hint: m.account_setup_dav_option_dav_hint() }, { value: 'local' as const, label: m.account_setup_dav_option_local(), hint: m.account_setup_dav_option_local_hint() }] as option (option.value)}
          {const on = $derived(davChoice === option.value)}
          <!-- A second click takes the choice back. -->
          <button class="uk-prev h-auto! min-h-[60px] py-2 text-start" aria-pressed={on} onclick={() => (davChoice = on ? 'skip' : option.value)}>
            <span class={['uk-cb rounded-full!', on && 'y']}><Icon name="check" size={14} /></span>
            <span class="uk-grow uk-col">
              <span>{option.label}</span>
              <span class="uk-sm uk-m">{option.hint}</span>
            </span>
          </button>
        {/each}
      </div>
      {#if davChoice !== 'skip'}
        <label class="uk-lab">
          <span>{m.account_setup_dav_display_name_label()}</span>
          <input type="text" class="uk-fld" bind:value={davDisplayName} placeholder={m.account_setup_dav_display_name_placeholder()} />
        </label>
        {#if davChoice === 'dav'}
          <label class="uk-lab">
            <span>{m.account_setup_dav_server_url_label()}</span>
            <input type="text" class="uk-fld" bind:value={davServerUrl} placeholder="https://dav.example.com" />
          </label>
          <label class="uk-lab">
            <span>{m.account_setup_dav_username_label()}</span>
            <input type="text" class="uk-fld" bind:value={davUsername} autocomplete="username" />
          </label>
          <label class="uk-lab">
            <span>{m.account_setup_dav_password_label()}</span>
            <PasswordInput bind:value={davPassword} autocomplete="current-password" />
          </label>
        {/if}
        <div class="uk-r flex-wrap gap-6!">
          <span class="uk-r gap-3!">
            <Toggle bind:checked={davUseContacts} label={m.account_setup_dav_use_contacts()} />
            {m.account_setup_dav_use_contacts()}
          </span>
          <span class="uk-r gap-3!">
            <Toggle bind:checked={davUseCalendars} label={m.account_setup_dav_use_calendars()} />
            {m.account_setup_dav_use_calendars()}
          </span>
        </div>
        {#if davError}{@render errorNote(davError)}{/if}
        <!-- As for the mail server, but it tries this source again (#253). -->
        {#if davPendingCert}
          {@render trustPrompt([davPendingCert], m.account_setup_dav_cert_explainer(), trustDavPendingCert, () => (davPendingCert = null))}
        {:else if davTrustedCerts.length > 0}
          <Notice icon="verified" text={m.account_setup_cert_trusting({ count: davTrustedCerts.length })} />
        {/if}
        <div>
          <button class="uk-btn" onclick={addDavSource} disabled={davSaving}>
            {#if davSaving}<Icon name="loading" size={18} />{/if}
            {davSaving ? m.account_setup_dav_button_adding() : m.account_setup_dav_button_add()}
          </button>
        </div>
      {/if}
    {/if}
  {:else}
    <!-- No `<label>` around the editor (#317): a click into the text would
         go to the first button of its toolbar. -->
    <div class="uk-card flex h-64 flex-none flex-col">
      <RichTextEditor
        content={signature}
        placeholder={m.account_setup_signature_placeholder()}
        onchange={(html) => (signature = html)}
      />
    </div>
    <div class="uk-note">
      <Icon name="import-mail" size={18} />
      <span class="uk-tx">{m.account_setup_import_offer()}</span>
      <button class="uk-btn sml" onclick={() => (importing = true)}>{m.settings_archives_import_button()}</button>
    </div>
  {/if}

  {#if error}{@render errorNote(error)}{/if}
  {#if pendingCerts.length > 0}
    {@render trustPrompt(pendingCerts, m.account_setup_cert_explainer(), trustPendingCert, dismissCertPrompt)}
  {/if}

  {#snippet actions()}
    {#if step > 0}
      <button class="uk-btn q" disabled={saving} onclick={prevStep}>{m.account_setup_button_back()}</button>
    {:else if canCancel && !createdId}
      <button class="uk-btn q" onclick={handleCancel}>{m.account_setup_cert_button_cancel()}</button>
    {/if}
    <span class="uk-grow"></span>
    {#if step === 0}
      <button class="uk-btn pri" onclick={nextStep}>{m.account_setup_button_next()}</button>
    {:else if step === submitStep}
      <button class="uk-btn pri" onclick={submit} disabled={saving}>
        {#if saving}<Icon name="loading" size={18} />{/if}
        {saving ? m.account_setup_button_saving() : m.account_setup_button_next()}
      </button>
    {:else if step === 2}
      <button class="uk-btn pri" onclick={nextStep}>
        {ncAccount || davConfigured ? m.account_setup_button_next() : m.account_setup_button_skip()}
      </button>
    {:else}
      <button class="uk-btn pri" onclick={() => void finish()}>{m.account_setup_button_finish()}</button>
    {/if}
  {/snippet}
</WizardShell>
{/if}
