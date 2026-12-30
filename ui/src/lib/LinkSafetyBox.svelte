<script lang="ts">
  /**
   * LinkSafetyBox: one line about all links of a mail (#482).  Either all
   * of them are fine, or the list can't vouch for them.  Dangerous links
   * are marked in the mail itself (`MailBody`).
   */
  import Icon from './Icon.svelte'
  import { m } from '../paraglide/messages'
  import type { LinkSafetySummary } from './linkSafety'

  interface Props {
    summary: LinkSafetySummary | null
    /** `chip` is the good news, `note` the bad: they go to different
     *  places in the reader. */
    part: 'chip' | 'note'
  }
  let { summary, part }: Props = $props()
</script>

{#if part === 'note' && summary && summary.unsafe > 0}
  <div class="uk-note err" role="alert" data-test="link-safety-unsafe">
    <span class="text-err"><Icon name="warning" size={18} /></span>
    <span class="uk-tx"><b class="font-semibold">{m.mail_view_links_unsafe()}</b> {m.mail_view_links_unsafe_detail()}</span>
  </div>
{:else if part === 'note' && summary && summary.unknown > 0}
  <div class="uk-note" data-test="link-safety-unavailable">
    <span class="uk-s2"><Icon name="warning" size={18} /></span>
    <span class="uk-tx"><b class="font-semibold">{m.mail_view_links_unchecked()}</b> {m.mail_view_links_unchecked_detail()}</span>
  </div>
{:else if part === 'chip' && summary && summary.unknown === 0 && summary.unsafe === 0}
  <span
    class="uk-chip ok"
    title={m.mail_view_links_all_safe_detail({ count: summary.total })}
    data-test="link-safety-all-clear"
  >
    <Icon name="success" size={14} />
    {m.mail_view_links_all_safe()}
  </span>
{/if}
