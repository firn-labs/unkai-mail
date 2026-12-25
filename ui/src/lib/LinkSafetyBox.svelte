<script lang="ts">
  /**
   * LinkSafetyBox: one line about all links of a mail (#482).  Either all
   * of them are fine, or the list can't vouch for them.  Dangerous links
   * are marked in the mail itself (`MailBody`).
   */
  import Icon from './Icon.svelte'
  import { m } from '../paraglide/messages'
  import type { LinkSafetySummary } from './linkSafety'

  let { summary }: { summary: LinkSafetySummary | null } = $props()
</script>

{#if summary && summary.unknown > 0}
  <div class="px-6 py-3 border-b border-surface-200 dark:border-surface-700">
    <div
      class="rounded-lg border border-surface-300 bg-surface-100 dark:border-surface-600 dark:bg-surface-800 p-3 text-sm flex items-center gap-3"
      data-test="link-safety-unavailable"
    >
      <Icon name="warning" size={20} />
      <div class="flex flex-col min-w-0">
        <span class="font-medium">{m.mail_view_links_unchecked()}</span>
        <span class="text-xs opacity-80">{m.mail_view_links_unchecked_detail()}</span>
      </div>
    </div>
  </div>
{:else if summary && summary.unsafe === 0}
  <!-- #529: padding on both sides and a border, or the scrolled mail
       slides flush against the box. -->
  <div class="px-6 py-3 border-b border-surface-200 dark:border-surface-700">
    <div
      class="rounded-lg border border-success-300 bg-success-50 dark:border-success-700 dark:bg-success-900/30 p-3 text-sm flex items-center gap-3 text-success-800 dark:text-success-200"
      data-test="link-safety-all-clear"
    >
      <Icon name="success" size={20} />
      <div class="flex flex-col min-w-0">
        <span class="font-medium">{m.mail_view_links_all_safe()}</span>
        <span class="text-xs opacity-80">
          {summary.total === 1
            ? m.mail_view_links_all_safe_detail_one()
            : m.mail_view_links_all_safe_detail({ count: summary.total })}
        </span>
      </div>
    </div>
  </div>
{/if}
