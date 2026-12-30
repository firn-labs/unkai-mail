<script lang="ts" module>
  export interface ThreadMail {
    account_id: string
    folder: string
    uid: number
    from: string
    subject: string
    date: string
  }
</script>

<script lang="ts">
  /**
   * ThreadStrip — the older mails of a conversation, one line each, above
   * the open one.  A line shows how the mail starts, as far as its text is
   * on this device; nothing is fetched for it.
   */

  import * as api from './api'
  import Avatar from './Avatar.svelte'
  import { parseFromHeader, senderLabel } from './fromHeader'
  import { htmlToText } from './mailHtml'
  import { messageKey, refOf, type MessageRef } from './messageRef'
  import { m } from '../paraglide/messages'
  import { getLocale } from '../paraglide/runtime'

  interface Props {
    /** Oldest first. */
    mails: ThreadMail[]
    onopen: (mail: MessageRef) => void
  }
  let { mails, onopen }: Props = $props()

  /** More would push the open mail off the screen. */
  const LINES = 4
  let showAll = $state(false)
  const shown = $derived(showAll ? mails : mails.slice(-LINES))

  let starts = $state<Record<string, string>>({})
  $effect(() => {
    let current = true
    for (const mail of shown) {
      const ref = refOf(mail)
      void api.mail
        .getCachedMessage(ref)
        .then((full) => {
          if (!current || !full) return
          const text = full.body_text?.trim() || (full.body_html ? htmlToText(full.body_html) : '')
          starts[messageKey(ref)] = text.replace(/\s+/g, ' ').trim().slice(0, 160)
        })
        .catch((e) => console.warn('get_cached_message for a conversation failed', e))
    }
    return () => void (current = false)
  })
</script>

<div class="uk-col gap-1.5">
  {#if mails.length > shown.length}
    <button class="uk-lnk uk-sm self-start px-1" onclick={() => (showAll = true)}>
      {m.mail_view_thread_older({ count: mails.length - shown.length })}
    </button>
  {/if}
  {#each shown as mail (messageKey(refOf(mail)))}
    {const from = $derived(senderLabel(parseFromHeader(mail.from)) || m.mail_unknown_sender())}
    <button class="uk-prev" onclick={() => onopen(refOf(mail))}>
      <Avatar displayName={from} size={24} />
      <span class="whitespace-nowrap font-medium">{from}</span>
      <span class="uk-grow uk-el uk-m">{starts[messageKey(refOf(mail))] || mail.subject}</span>
      <span class="uk-sm uk-m flex-none">
        {new Date(mail.date).toLocaleString(getLocale(), { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' })}
      </span>
    </button>
  {/each}
</div>
