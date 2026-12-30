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

<div class="uk-note">
  <span class="uk-s2"><Icon name="shield-image-blocked" size={18} /></span>
  <span class="uk-tx">{message}</span>
  <button type="button" class="uk-btn sml" onclick={onshow}>{m.remote_images_show()}</button>
  {#if from}
    <button
      type="button"
      class="uk-btn sml q max-w-full"
      title={m.remote_images_always_show({ sender: getSenderAddress(from) })}
      onclick={() => {
        addTrustedSender(from)
        onshow()
      }}
    >
      {m.remote_images_always()}
    </button>
  {/if}
</div>
