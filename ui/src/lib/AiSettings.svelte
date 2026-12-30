<script lang="ts">
  /**
   * AI settings — the control surface for the local MCP server
   * (#439, design note on #419).
   *
   * Unkai never ships or calls an LLM itself: the MCP server
   * exposes the user's mail and groupware to whatever MCP-capable
   * agent *they* bring (BYO model).  This page is the only place
   * that interface is controlled from:
   *
   *   1. Master toggle — starts/stops the localhost listener
   *      (`AppSettings::mcp_enabled`; the backend reconciles the
   *      running server inside `update_app_settings`).
   *   2. Token management — generate/rotate/revoke the bearer
   *      token.  The secret is shown exactly once, right after
   *      generation; afterwards only a "token exists" bool is
   *      available from the backend.
   *   3. Client config snippet — ready-to-paste MCP client JSON
   *      (endpoint URL + Authorization header).
   *   4. Per-tool toggles — the page renders whatever
   *      `mcp_list_tools` advertises, grouped by category, so the
   *      tool surfaces landing in #440/#441 appear here without
   *      another frontend change.  Write tools carry warning
   *      hints because some groupware writes are themselves
   *      outbound channels (creating an event mails invites).
   *   5. Encrypted-content policy — default off: E2E-encrypted
   *      bodies stay redacted from tool responses.
   *
   * Persistence note: `update_app_settings` replaces the whole
   * settings struct, so every mutation here re-fetches the live
   * settings first and edits only the MCP fields — otherwise a
   * stale copy would silently roll back changes made from other
   * panels.  The `onsettingschanged` callback lets the parent
   * (SettingsView) refresh its own copy for the same reason.
   */

  import * as api from './api'
  import { changeAppSettings } from './appSettings'
  import { formatError } from './errors'
  import { notifySettingsChanged } from './settingsBundle'
  import SettingRow from './SettingRow.svelte'
  import SettingToggle from './SettingToggle.svelte'
  import { m } from '../paraglide/messages'

  /** The MCP slice of the Rust `AppSettings` struct.  The index
   *  signature keeps every other field intact on the round-trip —
   *  we always save the full object we fetched. */
  interface AppSettingsMcp {
    mcp_enabled: boolean
    mcp_port: number
    mcp_tool_enablement: Record<string, boolean>
    mcp_expose_decrypted_content: boolean
    [key: string]: unknown
  }
  /** Mirrors `unkai_mcp::McpServerStatus` (snake_case wire shape). */
  interface McpServerStatus {
    running: boolean
    port: number | null
    endpoint: string | null
    last_error: string | null
  }
  /** Mirrors the `McpToolView` rows from `mcp_list_tools`. */
  interface McpTool {
    id: string
    category: string
    access: 'read' | 'write'
    description: string
    enabled: boolean
  }

  interface Props {
    /** Fired after every successful save with the fresh settings
     *  object, so the parent can update its own cached copy
     *  instead of later overwriting ours with stale MCP fields. */
    onsettingschanged?: (settings: AppSettingsMcp) => void
  }
  let { onsettingschanged }: Props = $props()

  let settings = $state<AppSettingsMcp | null>(null)
  let status = $state<McpServerStatus | null>(null)
  let tools = $state<McpTool[]>([])
  let hasToken = $state(false)
  let loading = $state(true)
  let saving = $state(false)
  let generating = $state(false)
  let error = $state('')

  /** The freshly-generated bearer token.  Lives only in this
   *  component's memory while the panel is open — the backend
   *  never returns it again after `mcp_generate_token`. */
  let generatedToken = $state<string | null>(null)

  /** Raw string state for the port input so a half-typed value
   *  doesn't fight the number parsing. */
  let portRaw = $state('')

  const enabled = $derived(settings?.mcp_enabled ?? false)

  // ── Category grouping ────────────────────────────────────────
  // Known categories get a fixed order + localized label; anything
  // the registry adds beyond these is appended with its raw id so
  // a new backend category never renders an empty page.
  const CATEGORY_ORDER = ['mail', 'contacts', 'calendar', 'talk', 'server']
  const CATEGORY_LABELS: Record<string, () => string> = {
    mail: m.settings_ai_cat_mail,
    contacts: m.settings_ai_cat_contacts,
    calendar: m.settings_ai_cat_calendar,
    talk: m.settings_ai_cat_talk,
    server: m.settings_ai_cat_server,
  }
  /** Warning hints for write tools whose side effects reach other
   *  people (see the #419 security model).  Keyed by stable tool
   *  id; the ids land with #440/#441 and pick their hint up here. */
  const WRITE_TOOL_HINTS: Record<string, () => string> = {
    create_draft: m.settings_ai_hint_create_draft,
    create_contact: m.settings_ai_hint_create_contact,
    create_event: m.settings_ai_hint_create_event,
    rsvp_event: m.settings_ai_hint_rsvp_event,
    create_talk_room: m.settings_ai_hint_create_talk_room,
    create_meeting_invite: m.settings_ai_hint_create_meeting_invite,
  }
  /** The tools in the words of the user.  One without a name here shows
   *  its ID and the description it gives to agents. */
  const TOOL_NAMES: Record<string, () => string> = {
    create_contact: m.settings_ai_tool_create_contact,
    create_draft: m.settings_ai_tool_create_draft,
    create_event: m.settings_ai_tool_create_event,
    create_meeting_invite: m.settings_ai_tool_create_meeting_invite,
    create_talk_room: m.settings_ai_tool_create_talk_room,
    get_availability: m.settings_ai_tool_get_availability,
    get_events: m.settings_ai_tool_get_events,
    get_message: m.settings_ai_tool_get_message,
    get_thread: m.settings_ai_tool_get_thread,
    list_accounts: m.settings_ai_tool_list_accounts,
    list_calendars: m.settings_ai_tool_list_calendars,
    list_folders: m.settings_ai_tool_list_folders,
    list_talk_rooms: m.settings_ai_tool_list_talk_rooms,
    ping: m.settings_ai_tool_ping,
    rsvp_event: m.settings_ai_tool_rsvp_event,
    search_contacts: m.settings_ai_tool_search_contacts,
    search_mail: m.settings_ai_tool_search_mail,
  }
  function toolHint(tool: McpTool): string {
    const hint = tool.access === 'write' ? WRITE_TOOL_HINTS[tool.id]?.() : undefined
    return hint ?? (TOOL_NAMES[tool.id] ? '' : tool.description)
  }
  const masterHint = $derived.by(() => {
    if (!enabled) return m.settings_ai_master_hint_off()
    if (status?.running && status.endpoint) return m.settings_ai_master_running({ endpoint: status.endpoint })
    if (status?.last_error) return m.settings_ai_master_error({ error: status.last_error })
    return m.settings_ai_master_starting()
  })
  const groupedTools = $derived.by(() => {
    const byCategory = new Map<string, McpTool[]>()
    for (const tool of tools) {
      const list = byCategory.get(tool.category) ?? []
      list.push(tool)
      byCategory.set(tool.category, list)
    }
    const order = [
      ...CATEGORY_ORDER,
      ...[...byCategory.keys()].filter((c) => !CATEGORY_ORDER.includes(c)).sort(),
    ]
    return order
      .filter((c) => byCategory.has(c))
      .map((c) => ({
        category: c,
        label: CATEGORY_LABELS[c]?.() ?? c,
        tools: byCategory.get(c)!,
      }))
  })

  // ── Client config snippet ────────────────────────────────────
  // Uses the live endpoint while the server runs, otherwise the
  // address it *would* bind, so the snippet is correct either way.
  const endpointUrl = $derived(
    status?.endpoint ?? `http://127.0.0.1:${settings?.mcp_port ?? ''}/mcp`,
  )
  const configSnippet = $derived(
    JSON.stringify(
      {
        mcpServers: {
          'unkai-mail': {
            type: 'http',
            url: endpointUrl,
            // i18n-ignore: part of a config file
            headers: { Authorization: `Bearer ${generatedToken ?? 'YOUR_TOKEN'}` },
          },
        },
      },
      null,
      2,
    ),
  )

  // ── Loading ──────────────────────────────────────────────────
  async function loadAll() {
    loading = true
    try {
      const [fetchedSettings, fetchedStatus, fetchedToken, fetchedTools] =
        await Promise.all([
          api.settings.getAppSettings(),
          api.settings.mcpServerStatus(),
          api.settings.mcpTokenStatus(),
          api.settings.mcpListTools(),
        ])
      settings = fetchedSettings
      status = fetchedStatus
      hasToken = fetchedToken
      tools = fetchedTools
      portRaw = String(fetchedSettings.mcp_port)
    } catch (e) {
      error = formatError(e) || m.settings_ai_error_load()
    } finally {
      loading = false
    }
  }
  $effect(() => {
    void loadAll()
  })

  async function refreshStatus() {
    try {
      status = await api.settings.mcpServerStatus()
    } catch (e) {
      console.warn('mcp_server_status failed', e)
    }
  }

  async function refreshTools() {
    try {
      tools = await api.settings.mcpListTools()
    } catch (e) {
      console.warn('mcp_list_tools failed', e)
    }
  }

  // ── Saving ───────────────────────────────────────────────────
  async function saveMcp(mutate: (s: AppSettingsMcp) => void) {
    if (saving) return
    saving = true
    error = ''
    try {
      const fresh = await changeAppSettings(mutate)
      settings = fresh
      onsettingschanged?.(fresh)
      // Kick the Nextcloud settings-sync worker (#168) — the MCP
      // prefs travel in the bundle (the token never does).
      void notifySettingsChanged()
    } catch (e) {
      error = formatError(e) || m.settings_ai_error_save()
    } finally {
      saving = false
    }
  }

  async function setMcpEnabled(v: boolean) {
    await saveMcp((s) => {
      s.mcp_enabled = v
    })
    // `update_app_settings` reconciles the server before it
    // returns, so the status right after is already accurate.
    await refreshStatus()
  }

  async function onPortChange() {
    const parsed = parseInt(portRaw, 10)
    if (!Number.isFinite(parsed) || parsed < 1024 || parsed > 65535) {
      // Out of range or not a number — snap back to the saved
      // value rather than persisting something the bind would
      // reject anyway.
      portRaw = String(settings?.mcp_port ?? '')
      return
    }
    if (parsed === settings?.mcp_port) return
    await saveMcp((s) => {
      s.mcp_port = parsed
    })
    await refreshStatus()
  }

  async function setToolEnabled(tool: McpTool, v: boolean) {
    await saveMcp((s) => {
      s.mcp_tool_enablement = { ...s.mcp_tool_enablement, [tool.id]: v }
    })
    // Re-read from the backend so the rows always show the
    // *effective* enablement the server will enforce.
    await refreshTools()
  }

  async function setExposeDecrypted(v: boolean) {
    await saveMcp((s) => {
      s.mcp_expose_decrypted_content = v
    })
  }

  // ── Token management ─────────────────────────────────────────
  async function generateToken() {
    if (generating) return
    if (hasToken && !confirm(m.settings_ai_token_regenerate_confirm())) return
    generating = true
    error = ''
    try {
      generatedToken = await api.settings.mcpGenerateToken()
      hasToken = true
    } catch (e) {
      error = formatError(e) || m.settings_ai_error_save()
    } finally {
      generating = false
    }
  }

  async function revokeToken() {
    if (!confirm(m.settings_ai_token_revoke_confirm())) return
    error = ''
    try {
      await api.settings.mcpRevokeToken()
      hasToken = false
      generatedToken = null
    } catch (e) {
      error = formatError(e) || m.settings_ai_error_save()
    }
  }

  // ── Copy-to-clipboard with a transient "copied" tick ─────────
  let copiedTarget = $state<'token' | 'snippet' | null>(null)
  let copiedTimer: number | null = null
  async function copyText(target: 'token' | 'snippet', text: string) {
    try {
      await navigator.clipboard.writeText(text)
      copiedTarget = target
      if (copiedTimer) window.clearTimeout(copiedTimer)
      copiedTimer = window.setTimeout(() => {
        copiedTarget = null
      }, 1600)
    } catch (e) {
      error = formatError(e) || m.settings_ai_error_save()
    }
  }
</script>

{#if error}
  <div class="uk-note err" role="alert"><span class="uk-tx wrap-break-word">{error}</span></div>
{/if}

{#if loading}
  <p class="uk-m">{m.settings_ai_loading()}</p>
{:else if settings}
  <section>
    <h2>{m.settings_ai_connection_title()}</h2>
    <SettingToggle
      label={m.settings_ai_master_label()}
      hint={masterHint}
      tone={enabled && !status?.running && status?.last_error ? 'err' : undefined}
      checked={enabled}
      disabled={saving}
      onchange={(v) => void setMcpEnabled(v)}
    />
    {#if enabled}
      <SettingRow label={m.settings_ai_port_label()} for="mcp-port" hint={m.settings_ai_port_hint()}>
        <input
          id="mcp-port"
          type="number"
          min="1024"
          max="65535"
          class="uk-fld w-[96px]!"
          bind:value={portRaw}
          onchange={() => void onPortChange()}
          disabled={saving}
        />
      </SettingRow>
      <SettingRow
        label={m.settings_ai_token_title()}
        hint={hasToken ? m.settings_ai_token_status_present() : m.settings_ai_token_status_absent()}
      >
        <button class={['uk-btn sml', !hasToken && 'pri']} disabled={generating} onclick={() => void generateToken()}>
          {hasToken ? m.settings_ai_token_regenerate() : m.settings_ai_token_generate()}
        </button>
        {#if hasToken}
          <button class="uk-btn sml dng" disabled={generating} onclick={() => void revokeToken()}>{m.settings_ai_token_revoke()}</button>
        {/if}
      </SettingRow>
      {#if generatedToken}
        <!-- Only this once: the backend never gives it out again. -->
        <div class="uk-note warn" role="status">
          <div class="uk-tx uk-col gap-2">
            <p>{m.settings_ai_token_secret_note()}</p>
            <div class="uk-r">
              <code class="uk-mono uk-grow wrap-anywhere select-all">{generatedToken}</code>
              <button class="uk-btn sml flex-none" onclick={() => void copyText('token', generatedToken ?? '')}>
                {copiedTarget === 'token' ? m.settings_ai_copied() : m.settings_ai_copy()}
              </button>
            </div>
          </div>
        </div>
      {/if}
    {/if}
  </section>

  {#if enabled}
    <section>
      <h2>{m.settings_ai_tools_title()}</h2>
      <p class="uk-sm uk-m">{m.settings_ai_tools_hint()}</p>
      {#if tools.length === 0}
        <p class="uk-m pt-3">{m.settings_ai_tools_empty()}</p>
      {/if}
    </section>
    {#each groupedTools as group (group.category)}
      <section>
        <h3 class="uk-sm uk-m">{group.label}</h3>
        {#each group.tools as tool (tool.id)}
          <SettingToggle
            label={TOOL_NAMES[tool.id]?.() ?? tool.id}
            hint={toolHint(tool)}
            checked={tool.enabled}
            disabled={saving}
            onchange={(v) => void setToolEnabled(tool, v)}
          />
        {/each}
      </section>
    {/each}
    <section>
      <h2>{m.settings_ai_encrypted_title()}</h2>
      <SettingToggle
        label={m.settings_ai_encrypted_label()}
        hint={settings.mcp_expose_decrypted_content ? m.settings_ai_encrypted_hint_on() : m.settings_ai_encrypted_hint_off()}
        tone={settings.mcp_expose_decrypted_content ? 'warn' : undefined}
        checked={settings.mcp_expose_decrypted_content}
        disabled={saving}
        onchange={(v) => void setExposeDecrypted(v)}
      />
    </section>
    <section>
      <div class="uk-r pb-2">
        <h2 class="uk-grow mb-0!">{m.settings_ai_snippet_title()}</h2>
        <button class="uk-btn sml" onclick={() => void copyText('snippet', configSnippet)}>
          {copiedTarget === 'snippet' ? m.settings_ai_copied() : m.settings_ai_copy()}
        </button>
      </div>
      <pre class="uk-code">{configSnippet}</pre>
      <p class="uk-hint pt-2">{m.settings_ai_snippet_hint()}</p>
    </section>
  {/if}
{/if}
