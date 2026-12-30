<script lang="ts">
  /**
   * SyncStatusRow — what is kept from a server, when it was fetched, and
   * a button to fetch it now.  The parent does the work.
   */

  import SettingRow from './SettingRow.svelte'
  import { formatRelative } from './relativeTime'
  import { m } from '../paraglide/messages'

  interface Props {
    /** Row label — "Contacts" / "Calendars" / future categories. */
    label: string
    /** Total cached items for context — "12 cached". When zero
        the chip is dropped so a brand-new account doesn't show
        "0 cached" before its first sync. */
    count?: number | null
    /** RFC 3339 timestamp of the last successful sync, or `null`
        if the account has never finished one. */
    lastSyncedAt?: string | null
    /** True while a sync is in flight — disables the button and
        swaps its icon to `loading`. */
    syncing?: boolean
    /** Most recent sync error to surface, or empty/null for none. */
    error?: string | null
    /** Click handler for the "Sync now" button. Required — without
        it the row is read-only and the button gets hidden. */
    onsync?: () => void
  }

  let {
    label,
    count = null,
    lastSyncedAt = null,
    syncing = false,
    error = null,
    onsync,
  }: Props = $props()

  /** Format a sync timestamp as a relative phrase ("12 min.
      ago", "yesterday"). Computed inside an `$effect` so it
      ticks once a minute and the row updates without the parent
      having to push a refresh signal — feels alive without being
      a perf concern (one closure, one setInterval per mount). */
  let now = $state(Date.now())
  $effect(() => {
    const t = window.setInterval(() => {
      now = Date.now()
    }, 60_000)
    return () => window.clearInterval(t)
  })

  const hint = $derived.by(() => {
    const ts = Date.parse(lastSyncedAt ?? '')
    if (syncing) return m.sync_status_row_syncing()
    if (error) return error
    if (Number.isNaN(ts)) return m.sync_status_row_never()
    const last = m.sync_status_row_last({ time: formatRelative(ts / 1000, now) })
    return count ? `${m.sync_status_row_cached({ count })}, ${last}` : last
  })
</script>

<SettingRow {label} {hint} tone={error && !syncing ? 'err' : undefined}>
  {#if onsync}
    <button type="button" class="uk-btn sml" onclick={onsync} disabled={syncing}>{m.sync_status_row_sync_now()}</button>
  {/if}
</SettingRow>
