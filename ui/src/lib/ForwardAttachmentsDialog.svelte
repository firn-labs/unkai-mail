<script lang="ts">
  /** Asks whether a forward takes the original files along (#329). */
  import { m } from '../paraglide/messages'

  let { count, onanswer }: { count: number; onanswer: (include: boolean) => void } = $props()
</script>

<div
  class="uk-veil dim"
  role="dialog"
  aria-modal="true"
  aria-labelledby="forward-attachments-title"
  tabindex="-1"
  onclick={(e) => {
    // Clicks on the buttons arrive here too.
    if (e.target === e.currentTarget) onanswer(false)
  }}
  onkeydown={(e) => e.key === 'Escape' && onanswer(false)}
>
  <div class="uk-dlg">
    <h2 class="uk-h2" id="forward-attachments-title">{m.compose_forward_attachments_title()}</h2>
    <p class="uk-s2">{m.compose_forward_attachments_body({ count })}</p>
    <div class="uk-r justify-end">
      <button type="button" class="uk-btn q" onclick={() => onanswer(false)}>{m.compose_forward_attachments_skip()}</button>
      <button type="button" class="uk-btn pri" onclick={() => onanswer(true)}>{m.compose_forward_attachments_include()}</button>
    </div>
  </div>
</div>
