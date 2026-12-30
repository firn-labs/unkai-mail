<script lang="ts">
  /**
   * SharesView — sidebar-routed full-pane Nextcloud share manager (#117).
   *
   * Lists every public link of the account in a table, to
   *
   *   - copy the public URL to the clipboard
   *   - open the share in their browser
   *   - open the shared document itself (#574) — click the name
   *   - edit password / permissions / expiry
   *   - revoke the share entirely
   *
   * # Why we don't cache shares
   *
   * The list is small (typically a few dozen rows) and a Nextcloud
   * sharing change made elsewhere — Compose dropping a new link,
   * the web UI revoking one — would otherwise leave us stale.  We
   * refetch on a 60s timer plus on demand via the refresh button.
   * Same rationale as TalkView's room list: pure UI cache, no SQLite
   * layer.
   *
   * `NextcloudShareDialog` only creates shares.  Changing one starts from
   * its values and can keep the password, so it has a dialog of its own.
   */

  import * as api from './api'
  import { basename } from './names'
  import { SHARE_PERMISSIONS } from './sharePermissions'
  import { openExternalPopout } from './standalonePopoutWindow'
  import { useNextcloudSource } from './nextcloudSource.svelte'
  import ExpiryField from './ExpiryField.svelte'
  import { formatError } from './errors'
  import FilesNav, { type FilesAreaProps } from './FilesNav.svelte'
  import Icon from './Icon.svelte'
  import Select from './Select.svelte'
  import PasswordInput from './PasswordInput.svelte'
  import SearchInput from './SearchInput.svelte'
  import { m } from '../paraglide/messages'
  import { getLocale } from '../paraglide/runtime'

  /** Row shape mirrors the Rust `NextcloudShareRow` struct. */
  interface ShareRow {
    nc_id: string
    id: string
    path: string
    item_type: string
    url: string
    token: string
    label: string | null
    permissions: number
    has_password: boolean
    expiration: string | null
    stime: number
    mimetype: string
    /** Nextcloud file id — powers the owner-side viewer deep
     *  link (#574).  `null` when the server didn't report one. */
    file_id: string | null
  }

  const { areas, ongo }: FilesAreaProps = $props()

  const source = useNextcloudSource({
    everyMs: 60_000,
    clear: () => (shares = []),
    refresh: (background) => refresh({ silent: background }),
    onerror: (e) => (error = formatError(e) || m.shares_view_load_accounts_error()),
  })
  const accounts = $derived(source.accounts)
  const accountId = $derived(source.accountId)
  let shares = $state<ShareRow[]>([])
  let loading = $state(false)
  let error = $state('')
  /** Free-text filter for the current list.  Case-insensitive
   *  substring match across the share's filename, full path, and
   *  (when present) user-supplied label.  Kept purely client-side
   *  — the share list is small enough that round-tripping to OCS
   *  per keystroke would be wasteful, and filtering in memory keeps
   *  the input feel instant. */
  let searchQuery = $state('')
  const filteredShares = $derived.by(() => {
    const q = searchQuery.trim().toLowerCase()
    if (!q) return shares
    return shares.filter((s) => {
      if (basename(s.path).toLowerCase().includes(q)) return true
      if (s.path.toLowerCase().includes(q)) return true
      if (s.label && s.label.toLowerCase().includes(q)) return true
      return false
    })
  })

  async function refresh(opts: { silent?: boolean } = {}) {
    if (!accountId) return
    const sameAccount = source.watch()
    const isCurrent = source.watchList()
    if (!opts.silent) loading = true
    if (!opts.silent) error = ''
    try {
      const list = await api.nextcloud.listNextcloudShares({
        ncId: accountId,
      })
      // Newest first — the user's most recent share is the one most
      // likely to be on their mind, mirroring how the web UI orders
      // the "Shared with others" list.
      list.sort((a, b) => b.stime - a.stime)
      if (isCurrent()) shares = list
    } catch (e) {
      if (!opts.silent && sameAccount()) error = formatError(e) || m.shares_view_load_shares_error()
    } finally {
      if (!opts.silent && sameAccount()) loading = false
    }
  }

  /** Format a `YYYY-MM-DD` calendar date the way the user's locale
   *  writes dates (`18.06.2026` in de, `6/18/2026` in en-US, etc.).
   *
   *  We deliberately parse the parts and build the `Date` via the
   *  local-zone `Date(y, m, d)` ctor instead of `new Date("YYYY-MM-DD")`
   *  — the string-arg form interprets the value as UTC midnight, which
   *  in negative-offset zones rolls back to the previous day and would
   *  silently shift the displayed expiry one day earlier. */
  function formatExpiryDate(iso: string): string {
    const [yStr, mStr, dStr] = iso.slice(0, 10).split('-')
    const y = Number(yStr)
    const m = Number(mStr)
    const d = Number(dStr)
    if (!y || !m || !d) return iso
    const date = new Date(y, m - 1, d)
    return date.toLocaleDateString(getLocale(), { day: '2-digit', month: '2-digit', year: 'numeric' })
  }

  /** Strip Nextcloud's "reshare" bit (16) before matching against the
   *  canonical dropdown values.  Public-link shares come back from
   *  the server with bit 16 set as a bookkeeping artefact even
   *  though there's no real reshare affordance on a public link
   *  itself — Nextcloud's own picker hides this bit too.  Result:
   *  `17` (1 + 16) reads as "View only" instead of "Custom (17)",
   *  `19` (3 + 16) reads as "View and edit", and so on. */
  function snapPermissionBitsForDisplay(value: number): number {
    const stripped = value & ~16
    // If stripping the reshare bit lands us on a canonical option,
    // surface that; otherwise we genuinely have an exotic
    // combination and fall back to the raw value so the chip /
    // dropdown is at least truthful.
    if (SHARE_PERMISSIONS.some((o) => o.value === stripped)) return stripped
    return value
  }

  function permissionLabel(value: number): string {
    const snapped = snapPermissionBitsForDisplay(value)
    return (
      SHARE_PERMISSIONS.find((o) => o.value === snapped)?.label() ??
      m.shares_view_perm_custom({ value: String(snapped) })
    )
  }

  // ── Copy-to-clipboard with a transient "copied" tick ────────
  let copiedId = $state<string | null>(null)
  let copiedTimer: number | null = null
  async function copyUrl(row: ShareRow) {
    try {
      await navigator.clipboard.writeText(row.url)
      copiedId = row.id
      if (copiedTimer) window.clearTimeout(copiedTimer)
      copiedTimer = window.setTimeout(() => {
        copiedId = null
      }, 1600)
    } catch (e) {
      error = formatError(e) || m.shares_view_copy_error()
    }
  }

  function openInBrowser(row: ShareRow) {
    void api.system.openUrl({ url: row.url })
  }

  // ── Open the shared document (#574) ─────────────────────────
  // Clicking a row's name opens the *file itself*, not the public
  // share page.  Two modes, chosen in Settings → General:
  //
  //   - `popout` (default): an in-app window on the Nextcloud
  //     viewer for the node — `index.php/f/<fileid>` routes to
  //     whatever the server has registered for that type
  //     (Collabora, PDF viewer, Text, the Files app for folders).
  //     Same surface the attachment-open flow uses, so the user's
  //     NC login in the webview carries over.
  //   - `desktop`: the backend downloads a copy to a temp folder
  //     and hands it to the OS default app for the type.  Files
  //     only — folders fall back to the popout.
  //
  // The setting is read per click rather than cached on mount:
  // one cheap IPC, and a change made in Settings while this view
  // is open takes effect immediately.
  type ShareOpenMode = 'popout' | 'desktop'
  let openingId = $state<string | null>(null)

  function viewerUrl(row: ShareRow): string {
    const account = accounts.find((a) => a.id === row.nc_id)
    if (row.file_id && account) {
      const server = account.server_url.replace(/\/+$/, '')
      return `${server}/index.php/f/${row.file_id}`
    }
    // No file id (older server) or the account list is stale —
    // the public link is still a truthful place to land.
    return row.url
  }

  async function openDocument(row: ShareRow) {
    if (openingId) return
    openingId = row.id
    error = ''
    try {
      let mode: ShareOpenMode = 'popout'
      try {
        const settings = await api.settings.getAppSettings()
        if (settings?.share_open_mode === 'desktop') mode = 'desktop'
      } catch (e) {
        console.warn('get_app_settings failed, using in-app viewer:', e)
      }

      if (mode === 'desktop' && row.item_type !== 'folder') {
        await api.system.openNextcloudFileInDesktopApp({
          ncId: row.nc_id,
          path: row.path,
        })
        return
      }
      openExternalPopout('share', viewerUrl(row), {
        title: basename(row.path),
        width: 1200,
        height: 800,
      })
    } catch (e) {
      error = formatError(e) || m.shares_view_open_document_error()
    } finally {
      openingId = null
    }
  }

  // ── Delete ──────────────────────────────────────────────────
  let deletingId = $state<string | null>(null)
  async function deleteShare(row: ShareRow) {
    const ok = window.confirm(
      m.shares_view_revoke_confirm({ name: basename(row.path) }),
    )
    if (!ok) return
    deletingId = row.id
    try {
      await api.nextcloud.deleteNextcloudShare({
        ncId: row.nc_id,
        shareId: row.id,
      })
      source.wrote()
      shares = shares.filter((s) => s.id !== row.id || s.nc_id !== row.nc_id)
    } catch (e) {
      error = formatError(e) || m.shares_view_delete_error()
    } finally {
      deletingId = null
    }
  }

  // ── Edit modal (password / permissions / expiry) ────────────
  // Single-row edit affordance; opens with the row's current values
  // pre-filled so the user can tweak the bits they care about and
  // PUT the lot back in one go.
  let editing = $state<ShareRow | null>(null)
  let editPermissions = $state<number>(1)
  const editPermissionOptions = $derived.by(() => {
    const options: { value: number; label: string }[] = SHARE_PERMISSIONS.filter(
      (o) => !o.folderOnly || editing?.item_type === 'folder',
    ).map((o) => ({ value: o.value, label: o.label() }))
    // Surface a "Custom" option that mirrors the bitmask we got back
    // from Nextcloud so a server-side advanced setting doesn't read
    // as "View only" inside Unkai.
    if (!SHARE_PERMISSIONS.some((o) => o.value === editPermissions)) {
      options.push({
        value: editPermissions,
        label: m.shares_view_perm_custom({ value: String(editPermissions) }),
      })
    }
    return options
  })
  // Three password modes: keep the existing one (default), clear it,
  // or replace it with a new value.  Submitting "replace" with an
  // empty string is silently treated as "clear" by Nextcloud which
  // would surprise the user, so we keep the modes explicit.
  type PasswordMode = 'keep' | 'clear' | 'replace'
  let editPasswordMode = $state<PasswordMode>('keep')
  let editPasswordValue = $state('')
  let editSetExpiration = $state(false)
  let editExpireDate = $state('')
  let editing_busy = $state(false)
  let editError = $state('')

  /** Row.permissions can come back as a bitmask that doesn't match
   *  one of the canonical dropdown options (e.g. the Nextcloud web
   *  UI allows finer-grained custom combinations).  When that
   *  happens, fall through to the closest representative option so
   *  the dropdown has *something* selected and the user sees a
   *  truthful starting state.  Mapping: any value with the "create"
   *  bit but not "update" → file-drop; with both update + create →
   *  full read-write; with update but no create → edit; everything
   *  else → view-only. */
  function snapToCanonicalPermission(p: number): number {
    if (SHARE_PERMISSIONS.some((o) => o.value === p)) return p
    // Strip the reshare bit first — most "non-canonical" values in
    // practice are just (canonical | 16), so dropping it lands us on
    // a clean dropdown option without losing real information.
    const stripped = p & ~16
    if (SHARE_PERMISSIONS.some((o) => o.value === stripped)) return stripped
    const hasUpdate = (stripped & 2) !== 0
    const hasCreate = (stripped & 4) !== 0
    if (hasCreate && !hasUpdate) return 4
    if (hasUpdate && hasCreate) return 15
    if (hasUpdate) return 3
    return 1
  }

  function openEdit(row: ShareRow) {
    editing = row
    editPermissions = snapToCanonicalPermission(row.permissions)
    editPasswordMode = 'keep'
    editPasswordValue = ''
    editSetExpiration = !!row.expiration
    editExpireDate = row.expiration?.slice(0, 10) ?? ''
    editError = ''
    editing_busy = false
  }

  function cancelEdit() {
    if (editing_busy) return
    editing = null
  }

  async function commitEdit() {
    if (!editing) return
    editing_busy = true
    editError = ''

    // Map UI state to backend payload.  `null` / undefined skip the
    // field; empty string is the "clear" sentinel the backend
    // forwards verbatim to Nextcloud's OCS PUT.
    let password: string | null = null
    if (editPasswordMode === 'clear') password = ''
    else if (editPasswordMode === 'replace') password = editPasswordValue

    const expireDate: string | null = editSetExpiration
      ? editExpireDate || null
      : ''

    const permissionsChanged = editPermissions !== editing.permissions
    const payload: Parameters<typeof api.nextcloud.updateNextcloudShare>[0] = {
      ncId: editing.nc_id,
      shareId: editing.id,
    }
    if (password !== null) payload.password = password
    if (permissionsChanged) payload.permissions = editPermissions
    // Expiry: send "" when user cleared a previously-set date, send
    // the new date when set, skip the field when neither holds.
    if (editSetExpiration && editExpireDate) {
      payload.expireDate = editExpireDate
    } else if (!editSetExpiration && editing.expiration) {
      payload.expireDate = ''
    }

    try {
      await api.nextcloud.updateNextcloudShare(payload)
      source.wrote()
      // Optimistically reflect the change in the local row so the UI
      // doesn't lag behind the next refresh tick.
      const idx = shares.findIndex((s) => s.id === editing!.id)
      if (idx >= 0) {
        const next = { ...shares[idx] }
        if (permissionsChanged) next.permissions = editPermissions
        if (password !== null) next.has_password = password.length > 0
        if (payload.expireDate !== undefined) {
          next.expiration = (payload.expireDate as string) || null
        }
        shares = [
          ...shares.slice(0, idx),
          next,
          ...shares.slice(idx + 1),
        ]
      }
      editing = null
    } catch (e) {
      editError = formatError(e) || m.shares_view_update_error()
    } finally {
      editing_busy = false
    }
  }

  /** Esc / outside-click closes the edit modal — mirrors the share
   *  *create* dialog's UX so muscle memory carries between the two
   *  surfaces. */
  function onEditKeydown(e: KeyboardEvent) {
    if (!editing) return
    if (e.key === 'Escape' && !editing_busy) {
      e.preventDefault()
      cancelEdit()
    }
  }
</script>

<svelte:window onkeydown={onEditKeydown} />

<FilesNav
  area="shares"
  {areas}
  {ongo}
  {accounts}
  {accountId}
  onselect={(id) => void source.select(id)}
  create={{ label: m.files_view_new_folder(), disabled: !accountId, onclick: () => ongo('files', true) }}
/>

<main class="uk-sheet flex-col">
  <div class="uk-bar">
    <h1 class="uk-h2 uk-grow uk-el">{m.shares_view_title()}</h1>
    <SearchInput bind:value={searchQuery} placeholder={m.shares_view_search_placeholder()} class="uk-hide-s w-[220px]" />
    <button
      class="uk-ib"
      disabled={!accountId || loading}
      title={loading ? m.shares_view_refreshing() : m.shares_view_refresh_title()}
      aria-label={loading ? m.shares_view_refreshing() : m.shares_view_refresh_title()}
      onclick={() => refresh()}
    >
      <Icon name={loading ? 'loading' : 'refresh'} size={18} />
    </button>
  </div>
  {#if error}
    <div class="uk-note err mx-5 mt-4" role="alert"><span class="uk-tx">{error}</span></div>
  {/if}
  <div class="uk-scr uk-tw">
    {#if accounts.length === 0}
      <p class="uk-empty">{@html m.shares_view_no_account_html()}</p>
    {:else if loading && shares.length === 0}
      <p class="uk-empty">{m.shares_view_loading()}</p>
    {:else if shares.length === 0}
      <p class="uk-empty">{@html m.shares_view_empty_html()}</p>
    {:else if filteredShares.length === 0}
      <p class="uk-empty">{m.shares_view_no_matches()}</p>
    {:else}
      <table class="uk-tb min-w-[860px]">
        <thead>
          <tr>
            <th scope="col" class="w-[26%]">{m.shares_view_col_item()}</th>
            <th scope="col" class="w-[19%]">{m.shares_view_col_permission()}</th>
            <th scope="col" class="w-[14%]">{m.shares_view_col_protection()}</th>
            <th scope="col" class="w-[17%]">{m.shares_view_col_expiry()}</th>
            <th scope="col" class="w-[24%]"><span class="uk-vh">{m.table_actions()}</span></th>
          </tr>
        </thead>
        <tbody>
          {#each filteredShares as row (row.id)}
            <tr>
              <th scope="row">
                <span class="uk-col min-w-0">
                  <button
                    class="uk-el rounded text-start hover:underline"
                    disabled={openingId === row.id}
                    title={row.item_type === 'folder' ? m.shares_view_open_folder_title() : m.shares_view_open_document_title()}
                    onclick={() => void openDocument(row)}
                  >
                    {basename(row.path)}
                    {#if openingId === row.id}<span class="uk-m inline-block align-middle"><Icon name="loading" size={14} /></span>{/if}
                  </button>
                  <span class="uk-sm uk-m uk-el" title={row.path}>{row.label || m.shares_view_no_label()}</span>
                </span>
              </th>
              <td><span class="uk-s2">{permissionLabel(row.permissions)}</span></td>
              <td>
                <span class={['uk-chip', row.has_password && 'ok']}>
                  <Icon name={row.has_password ? 'lock' : 'unlocked'} size={14} />
                  {row.has_password ? m.shares_view_password() : m.shares_view_password_none()}
                </span>
              </td>
              <td>
                <span class="uk-sm uk-s2">
                  {row.expiration ? m.shares_view_expires_label({ date: formatExpiryDate(row.expiration) }) : m.shares_view_no_expiry_label()}
                </span>
              </td>
              <td>
                <span class="uk-r justify-end gap-0.5!">
                  <button class="uk-btn sml" title={m.shares_view_copy_title()} onclick={() => copyUrl(row)}>
                    {copiedId === row.id ? m.shares_view_copied() : m.shares_view_copy_link()}
                  </button>
                  <button class="uk-ib" title={m.shares_view_open_title()} aria-label={m.shares_view_open()} onclick={() => openInBrowser(row)}>
                    <Icon name="open-link" size={18} />
                  </button>
                  <button class="uk-ib" title={m.shares_view_edit_title()} aria-label={m.shares_view_edit()} onclick={() => openEdit(row)}>
                    <Icon name="signed" size={18} />
                  </button>
                  <button
                    class="uk-ib d"
                    disabled={deletingId === row.id}
                    title={m.shares_view_revoke_title()}
                    aria-label={m.shares_view_revoke()}
                    onclick={() => void deleteShare(row)}
                  >
                    <Icon name={deletingId === row.id ? 'loading' : 'block'} size={18} />
                  </button>
                </span>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
  </div>
</main>

{#if editing}
  <div
    class="uk-veil dim"
    role="dialog"
    aria-modal="true"
    aria-labelledby="share-edit-title"
    tabindex="-1"
    onmousedown={(e) => {
      if (e.target === e.currentTarget && !editing_busy) cancelEdit()
    }}
  >
    <div class="uk-dlg">
      <div class="uk-col gap-0.5">
        <h2 class="uk-h2" id="share-edit-title">{m.shares_edit_title()}</h2>
        <p class="uk-sm uk-m uk-el" title={editing.path}>{basename(editing.path)}</p>
      </div>
      <div class="uk-col gap-1.5">
        <label class="uk-lab" for="shares-edit-perms">{m.shares_edit_perm_label()}</label>
        <Select
          id="shares-edit-perms"
          class="w-full"
          bind:value={editPermissions}
          options={editPermissionOptions}
          disabled={editing_busy}
        />
      </div>
      <!-- An empty password field would be unclear, so keeping, removing
           and replacing are three answers. -->
      <fieldset class="uk-col gap-2" disabled={editing_busy}>
        <legend class="uk-lab mb-1.5">{m.shares_edit_password_legend()}</legend>
        <label class="uk-r cursor-pointer">
          <input type="radio" class="uk-rb" bind:group={editPasswordMode} value="keep" />
          {editing.has_password ? m.shares_edit_password_keep_set() : m.shares_edit_password_keep_none()}
        </label>
        {#if editing.has_password}
          <label class="uk-r cursor-pointer">
            <input type="radio" class="uk-rb" bind:group={editPasswordMode} value="clear" />
            {m.shares_edit_password_remove()}
          </label>
        {/if}
        <label class="uk-r cursor-pointer">
          <input type="radio" class="uk-rb" bind:group={editPasswordMode} value="replace" />
          {editing.has_password ? m.shares_edit_password_set_new() : m.shares_edit_password_set_first()}
        </label>
        {#if editPasswordMode === 'replace'}
          <PasswordInput placeholder={m.shares_edit_password_placeholder()} bind:value={editPasswordValue} />
        {/if}
      </fieldset>
      <ExpiryField bind:enabled={editSetExpiration} bind:date={editExpireDate} disabled={editing_busy} />
      {#if editError}
        <div class="uk-note err" role="alert"><span class="uk-tx">{editError}</span></div>
      {/if}
      <div class="uk-r justify-end">
        <button class="uk-btn q" disabled={editing_busy} onclick={cancelEdit}>{m.shares_edit_cancel()}</button>
        <button class="uk-btn pri" disabled={editing_busy} onclick={() => void commitEdit()}>
          {editing_busy ? m.shares_edit_saving() : m.shares_edit_save()}
        </button>
      </div>
    </div>
  </div>
{/if}
