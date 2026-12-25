<script lang="ts">
  /**
   * RemoteImagesBanner: tells the user that images were not loaded and
   * offers to load them.  Used wherever `blockRemoteContent` hid
   * something.
   */
  import Icon from './Icon.svelte'
  import { m } from '../paraglide/messages'
  import { addTrustedSender, getSenderAddress } from './trustedSenders'

  interface Props {
    /** `From:` of the mail.  With it the user can also trust the sender. */
    from?: string | null
    /** For something other than a mail. */
    message?: string
    /** The user wants to see the images, now or always. */
    onshow: () => void
  }
  let { from = null, message = m.remote_images_blocked(), onshow }: Props = $props()
</script>

<div
  class="flex flex-wrap items-center gap-3 px-6 py-2 bg-warning-500/10 border-b border-warning-500/40 text-sm text-warning-700 dark:text-warning-300"
>
  <span class="shrink-0 inline-flex items-center gap-2">
    <Icon name="shield-image-blocked" size={24} />
    {message}
  </span>
  <button type="button" class="btn btn-sm preset-outlined-surface-500" onclick={onshow}>
    {m.remote_images_show()}
  </button>
  {#if from}
    <button
      type="button"
      class="btn btn-sm preset-outlined-surface-500"
      onclick={() => {
        addTrustedSender(from)
        onshow()
      }}
    >
      {m.remote_images_always_show({ sender: getSenderAddress(from) })}
    </button>
  {/if}
</div>
