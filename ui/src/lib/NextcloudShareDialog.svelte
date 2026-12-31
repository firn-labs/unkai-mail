<script lang="ts" module>
  import { SHARE_PERMISSIONS } from './sharePermissions'
  import Select from './Select.svelte'
  import { closeOnEscape } from './dialogs'
  /**
   * NextcloudShareDialog — the password / permissions / expiry
   * sub-modal used to mint public share links.
   *
   * Two callers today, both driving the same OCS endpoint via
   * `create_nextcloud_share`:
   *   - **NextcloudFilePicker** — opens from inside Compose's
   *     "Attach from Nextcloud" flow.  Sits over its parent's
   *     own modal so it renders at `zIndex: 70`; passes the
   *     recipient string as `shareLabel` so the Nextcloud
   *     "Shared with others" list shows who got the link
   *     (#91).
   *   - **FilesView** — opens from the sidebar-routed Files
   *     view's "New mail with link" action.  No outer modal,
   *     so the default `zIndex: 50` is fine.  No recipient
   *     list yet (Compose hasn't opened), so no `shareLabel`.
   *
   * Both surfaces previously embedded near-identical inline
   * modals; #324 added an expiry picker to the picker side
   * and revealed how much duplication had built up.  Pulling
   * the markup + state + IPC into one component keeps the
   * two flows from drifting (permission options, copy,
   * dropdown styling, and now expiry all live in one place).
   */

  /** A "share as link" result. `id` / `ncId` ride along so the
   *  caller can drive later share-label updates (#91) or
   *  share-deletion-on-draft-discard cleanup (#193).  Callers
   *  that don't need them are free to project the value down
   *  to `{filename, url}`. */
  export interface ShareLink {
    filename: string
    url: string
    id: string
    ncId: string
  }
</script>

<script lang="ts">
  import * as api from './api'
  import { basename } from './names'
  import ExpiryField from './ExpiryField.svelte'
  import PasswordInput from './PasswordInput.svelte'
  import { formatError } from './errors'
  import { m } from '../paraglide/messages'

  interface Props {
    /** Whether the dialog is rendered.  The parent owns
     *  open/close state so it can coordinate with its own
     *  keyboard handlers (e.g. a wrapping picker's Esc-closes-
     *  outer-modal behaviour). */
    open: boolean
    /** Nextcloud account id to bill the share against. */
    accountId: string
    /** Selected paths to mint share links for.  The snapshot is
     *  taken by the parent at click time so toggling the file
     *  tree behind the dialog can't change what gets shared. */
    paths: string[]
    /** True if any of `paths` points at a folder — drives which
     *  permission options the dropdown surfaces.  "Upload + edit"
     *  and "File drop" only make sense for folder shares; file-only
     *  selections shouldn't see them. */
    hasFolders: boolean
    /** Optional human-readable label attached to every share
     *  (#91) so the Nextcloud "Shared with others" list shows
     *  who got the link rather than the auto-generated name. */
    shareLabel?: string
    /** Stacking depth.  The picker nests this dialog over its
     *  own modal so it needs `70`; the standalone Files surface
     *  has no outer modal and uses `50`. */
    zIndex?: number
    /** Called with the freshly-minted share links once the OCS
     *  calls succeed.  The parent decides what to do next
     *  (insert into draft, hand off to Compose, …) and is also
     *  responsible for hiding the dialog by clearing `open`. */
    onresolve: (links: ShareLink[]) => void
    /** Called when the user dismisses without sharing — Cancel
     *  button, Esc, or backdrop click. */
    oncancel: () => void
  }
  let {
    open,
    accountId,
    paths,
    hasFolders,
    shareLabel,
    zIndex = 50,
    onresolve,
    oncancel,
  }: Props = $props()

  // Form state.  Reset each time the dialog opens so a previous
  // run's password / permissions / expiry don't leak into the
  // next selection.
  let password = $state('')
  let permissions = $state(1)
  let setExpiration = $state(false)
  let expireDate = $state('')
  let sharing = $state(false)
  let error = $state('')

  $effect(() => {
    if (open) {
      password = ''
      permissions = 1
      setExpiration = false
      expireDate = ''
      sharing = false
      error = ''
    }
  })

  let visiblePerms = $derived(
    SHARE_PERMISSIONS.filter((o) => !o.folderOnly || hasFolders),
  )
  function permHint(value: number): string {
    return SHARE_PERMISSIONS.find((o) => o.value === value)?.hint() ?? ''
  }

  async function commitShare() {
    if (!open || paths.length === 0) return
    sharing = true
    error = ''
    try {
      const pw = password.trim() ? password : null
      // Only send `expireDate` when the user actually opted into
      // it.  An empty `expireDate=` posted to OCS is parsed as a
      // bad date and rejects the whole share, so the toggle-off
      // path must omit the field entirely.
      const exp = setExpiration && expireDate ? expireDate : null
      const results = await Promise.all(
        paths.map(async (p) => {
          const r = await api.nextcloud.createNextcloudShare({
            ncId: accountId,
            path: p,
            password: pw,
            label: shareLabel?.trim() || null,
            permissions,
            expireDate: exp,
          })
          return {
            filename: basename(p),
            url: r.url,
            id: r.id,
            ncId: accountId,
          } satisfies ShareLink
        }),
      )
      onresolve(results)
    } catch (e) {
      error = formatError(e) || m.nc_share_failed()
    } finally {
      sharing = false
    }
  }
</script>

{#if open}
  <div
    class="uk-veil dim"
    style="z-index: {zIndex}"
    role="dialog"
    aria-modal="true"
    tabindex="-1"
    onmousedown={(e) => {
      if (e.target === e.currentTarget && !sharing) oncancel()
    }}
    {@attach closeOnEscape(() => {
      if (!sharing) oncancel()
    })}
  >
    <div class="uk-dlg">
      <div class="uk-col gap-0.5">
        <h2 class="uk-h2">{m.nc_share_title()}</h2>
        <p class="uk-sm uk-m">{m.nc_share_body({ count: paths.length })}</p>
      </div>
      <div class="uk-col gap-1.5">
        <label class="uk-lab" for="nc-share-dialog-pw">{m.nc_share_password_label()}</label>
        <PasswordInput
          id="nc-share-dialog-pw"
          placeholder={m.nc_share_password_placeholder()}
          bind:value={password}
          disabled={sharing}
          autofocus
          onkeydown={(e) => {
            if (e.key === 'Enter') {
              e.preventDefault()
              void commitShare()
            }
          }}
        />
      </div>
      <div class="uk-col gap-1.5">
        <label class="uk-lab" for="nc-share-dialog-perms">{m.shares_edit_perm_label()}</label>
        <Select
          id="nc-share-dialog-perms"
          class="w-full"
          bind:value={permissions}
          options={visiblePerms.map((p) => ({ value: p.value, label: p.label() }))}
          disabled={sharing}
        />
        <p class="uk-sm uk-m">{permHint(permissions)}</p>
      </div>
      <ExpiryField bind:enabled={setExpiration} bind:date={expireDate} disabled={sharing} />
      {#if error}
        <div class="uk-note err" role="alert"><span class="uk-tx">{error}</span></div>
      {/if}
      <div class="uk-r justify-end">
        <button class="uk-btn q" disabled={sharing} onclick={oncancel}>{m.nextcloud_file_picker_cancel()}</button>
        <button class="uk-btn pri" disabled={sharing} onclick={() => void commitShare()}>
          {sharing ? m.files_view_send_link_sharing() : m.nc_share_submit()}
        </button>
      </div>
    </div>
  </div>
{/if}
