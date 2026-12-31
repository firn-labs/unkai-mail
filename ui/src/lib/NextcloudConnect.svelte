<script lang="ts">
  /**
   * NextcloudConnect — the reusable "connect a Nextcloud server"
   * card (#413).
   *
   * Extracted from NextcloudSettings so the account-setup wizard can
   * offer the same Login Flow v2 connect step without duplicating the
   * polling / TLS-trust logic. Both surfaces render this component;
   * the flow is:
   *
   * 1. User types their NC server URL and clicks "Connect".
   * 2. We call `start_nextcloud_login` to get a browser URL + poll
   *    handle, then open the URL via `open_url`.
   * 3. We poll `poll_nextcloud_login` every 2s until the server
   *    returns the app password (user approved in the browser) or
   *    the user cancels.
   * 4. The backend persists the account + keychain secret itself;
   *    we hand the resulting account record to `onconnected`.
   *
   * Self-signed certificates (#253): a TLS failure during step 2
   * triggers `probe_server_certificate`, the user reviews the chain
   * fingerprints, and on confirm we retry with the chain in the
   * trust list. The trust list rides through the polling call so the
   * saved account record remembers the decision.
   */

  import * as api from './api'
  import type { ProbedCert, TrustedCert } from './api'
  import CertFingerprints from './CertFingerprints.svelte'
  import { looksLikeCertError, mergeTrustedCerts, toTrustedCerts } from './certTrust'
  import { formatError } from './errors'
  import { serverHostPort } from './serverUrl'
  import Icon from './Icon.svelte'
  import { m } from '../paraglide/messages'

  // ── Types (mirror the Rust models) ──────────────────────────
  // Consumers keep their own structural copies of these shapes —
  // TypeScript matches them structurally, so there's no need to
  // export from an instance script (which runes mode disallows).
  interface NextcloudCapabilities {
    version?: string | null
    talk: boolean
    files: boolean
    caldav: boolean
    carddav: boolean
    office?: boolean
    notes?: boolean
    tasks?: boolean
  }
  interface NextcloudAccount {
    id: string
    server_url: string
    username: string
    display_name?: string | null
    capabilities?: NextcloudCapabilities | null
    trusted_certs?: TrustedCert[]
  }
  interface LoginFlowInit {
    login_url: string
    poll_token: string
    poll_endpoint: string
  }

  // ── Props ───────────────────────────────────────────────────
  interface Props {
    /** Fired once the login flow completes and the backend has
     *  persisted the new account. */
    onconnected: (account: NextcloudAccount) => void
    /** The address as typed, for a caller that shows this again later. */
    server?: string
  }
  let { onconnected, server: serverInput = $bindable('') }: Props = $props()

  // ── State ───────────────────────────────────────────────────
  let error = $state('')
  let connecting = $state(false)      // true while a login is in flight
  /** The login that is on now.  Cancel and a new start change it. */
  let login = 0
  // Shown so the user can click/copy the URL if auto-open didn't work.
  let pendingLoginUrl = $state('')

  // Self-signed cert support (#253) — same shape as AccountSetup's
  // IMAP-side prompt.
  let trustedCerts = $state<TrustedCert[]>([])
  let pendingCert = $state<ProbedCert | null>(null)
  /** The servers of the two. */
  let trustedFor = ''
  let pendingCertFor = ''

  // Cleanup: cancel any in-flight polling if the component unmounts.
  $effect(() => () => void (login += 1))

  function hostOf(url: string): string {
    const target = serverHostPort(url)
    return target ? `${target.host}:${target.port}` : ''
  }

  async function handleNcCertError() {
    pendingCert = null
    const url = serverInput.trim()
    const normalised = /^https?:\/\//.test(url) ? url : `https://${url}`
    const target = serverHostPort(normalised)
    if (!target) {
      error = m.nextcloud_connect_error_parse_url()
      return
    }
    try {
      const probed = await api.accounts.probeServerCertificate({
        host: target.host,
        port: target.port,
      })
      pendingCert = probed
      pendingCertFor = hostOf(normalised)
    } catch (e: any) {
      error = m.nextcloud_connect_cert_probe_failed({
        reason: formatError(e) || m.nextcloud_connect_unknown_error(),
      })
    }
  }

  function trustPendingNcCert() {
    if (!pendingCert) return
    trustedCerts = mergeTrustedCerts(trustedCerts, toTrustedCerts([pendingCert]))
    trustedFor = pendingCertFor
    pendingCert = null
    // Retry the connect now that the chain is trusted.
    void startConnect()
  }

  function dismissPendingNcCert() {
    pendingCert = null
  }

  async function startConnect() {
    error = ''
    const url = serverInput.trim()
    if (!url) {
      error = m.nextcloud_connect_error_empty_url()
      return
    }
    // Normalise: tolerate "cloud.example.com" by assuming https. NC
    // never supports plain http in practice, so we don't add that path.
    const normalised = /^https?:\/\//.test(url) ? url : `https://${url}`

    // Trust belongs to one server.
    if (trustedFor !== hostOf(normalised)) trustedCerts = []
    connecting = true
    const mine = ++login
    try {
      const init = await api.nextcloud.startNextcloudLogin({
        serverUrl: normalised,
        // Pass the trust list so a self-signed server gets a clean
        // handshake on the second attempt after the user trusted the
        // cert via the prompt.
        trustedCerts: trustedCerts.length > 0 ? trustedCerts : null,
      })
      if (mine !== login) return
      // Fire-and-forget the browser open — if it fails the user can
      // copy the URL manually from the fallback shown below.
      try {
        await api.system.openUrl({ url: init.login_url })
      } catch (e) {
        console.warn('open_url failed, user must open manually', e)
      }
      pendingLoginUrl = init.login_url
      void pollLogin(init, mine)
    } catch (e) {
      if (mine !== login) return
      const msg = formatError(e) || m.nextcloud_connect_error_start_failed()
      // TLS trust failure → kick off the probe + cert prompt.
      // Anything else falls through as a regular error toast.
      if (looksLikeCertError(msg)) {
        connecting = false
        await handleNcCertError()
        return
      }
      error = msg
      connecting = false
    }
  }

  /** Ask every two seconds, one question after the other, until the
   *  user has answered in the browser.  The token of the login flow
   *  lives for about 20 minutes. */
  async function pollLogin(init: LoginFlowInit, mine: number) {
    for (;;) {
      await new Promise((resolve) => setTimeout(resolve, 2000))
      if (mine !== login) return
      try {
        const result = await api.nextcloud.pollNextcloudLogin({
          pollEndpoint: init.poll_endpoint,
          pollToken: init.poll_token,
          // The saved account keeps the trusted certificates (#253).
          trustedCerts: trustedCerts.length > 0 ? trustedCerts : null,
        })
        if (!result) continue
        // After a cancel in the last moment the account is there all
        // the same, and the user has to see it.
        onconnected(result)
        if (mine !== login) return
        serverInput = ''
      } catch (e) {
        if (mine !== login) return
        error = formatError(e) || m.nextcloud_connect_error_login_failed()
      }
      cancelConnect()
      return
    }
  }

  /** Nothing to tell Nextcloud: the token expires by itself. */
  function cancelConnect() {
    login += 1
    connecting = false
    pendingLoginUrl = ''
  }
</script>

<div class="uk-col gap-3">
  {#if error}
    <div class="uk-note err" role="alert"><span class="uk-tx">{error}</span></div>
  {/if}

  {#if !connecting}
    <div class="uk-col gap-1.5">
      <label class="uk-lab" for="nc-connect-server">{m.nextcloud_connect_server_url_label()}</label>
      <div class="uk-r">
        <input
          id="nc-connect-server"
          class="uk-fld"
          placeholder="https://cloud.example.com"
          bind:value={serverInput}
          onkeydown={(e) => e.key === 'Enter' && startConnect()}
        />
        <button class="uk-btn flex-none" onclick={startConnect}>{m.nextcloud_connect_button_connect()}</button>
      </div>
    </div>

    <!-- A certificate that no known authority signed (#253). -->
    {#if pendingCert}
      <div class="uk-note warn">
        <Icon name="warning" size={18} />
        <div class="uk-tx uk-col gap-2">
          <p class="font-semibold">{m.nextcloud_connect_cert_title()}</p>
          <p>{m.nextcloud_connect_cert_explainer()}</p>
          <CertFingerprints servers={[pendingCert]} />
          <div class="uk-r">
            <button type="button" class="uk-btn sml" onclick={trustPendingNcCert}>{m.nextcloud_connect_cert_button_trust()}</button>
            <button type="button" class="uk-btn sml q" onclick={dismissPendingNcCert}>{m.nextcloud_connect_cert_button_cancel()}</button>
          </div>
        </div>
      </div>
    {:else if trustedCerts.length > 0}
      <p class="uk-sm uk-m uk-r">
        <Icon name="verified" size={16} />
        {m.nextcloud_connect_trusting({ count: trustedCerts.length })}
      </p>
    {/if}
  {:else}
    <div class="uk-r" role="status">
      <Icon name="loading" size={18} />
      <span class="uk-grow">{m.nextcloud_connect_waiting()}</span>
      <button class="uk-btn sml q" onclick={cancelConnect}>{m.nextcloud_connect_button_cancel()}</button>
    </div>
    {#if pendingLoginUrl}
      <p class="uk-sm uk-m">
        {m.nextcloud_connect_waiting_fallback()}
        <a class="uk-lnk wrap-anywhere" href={pendingLoginUrl} target="_blank" rel="noopener">{pendingLoginUrl}</a>
      </p>
    {/if}
  {/if}
</div>
