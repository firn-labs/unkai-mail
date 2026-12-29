<script lang="ts">
  /** Asks whether a forward takes the original files along (#329). */
  import { m } from '../paraglide/messages'

  let { count, onanswer }: { count: number; onanswer: (include: boolean) => void } = $props()
</script>

<div
  class="fixed inset-0 z-60 flex items-center justify-center bg-black/50"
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
  <div class="card p-5 max-w-sm w-[90%] glass-float rounded-2xl">
    <h2 id="forward-attachments-title" class="text-base font-semibold mb-2">
      {m.compose_forward_attachments_title()}
    </h2>
    <p class="text-sm text-surface-600 dark:text-surface-300 mb-4">
      {m.compose_forward_attachments_body({ count })}
    </p>
    <div class="flex justify-end gap-2">
      <button
        type="button"
        class="btn btn-sm preset-outlined-surface-500"
        onclick={() => onanswer(false)}
      >
        {m.compose_forward_attachments_skip()}
      </button>
      <button
        type="button"
        class="btn btn-sm preset-filled-primary-500"
        onclick={() => onanswer(true)}
      >
        {m.compose_forward_attachments_include()}
      </button>
    </div>
  </div>
</div>
