<script lang="ts">
  /** Asks for the passphrase that `DecryptPrompt` needs. */
  import type { DecryptPrompt } from './decryptPrompt.svelte'
  import PasswordInput from './PasswordInput.svelte'
  import { m } from '../paraglide/messages'

  let { prompt }: { prompt: DecryptPrompt } = $props()
</script>

{#if prompt.question}
  {const { kind, from: sender, error, busy } = $derived(prompt.question)}
  <div
    class="fixed inset-0 z-60 flex items-center justify-center bg-black/50"
    role="dialog"
    aria-modal="true"
    aria-labelledby="decrypt-prompt-title"
    tabindex="-1"
    onclick={(e) => {
      if (e.target === e.currentTarget) prompt.submit(null)
    }}
    onkeydown={(e) => e.key === 'Escape' && prompt.submit(null)}
  >
    <div class="card p-5 max-w-sm w-[90%] glass-float rounded-2xl">
      <h2 id="decrypt-prompt-title" class="text-base font-semibold mb-2">
        {kind === 'forward'
          ? m.mail_decrypt_for_forward_title()
          : kind === 'edit-draft'
            ? m.mail_decrypt_for_draft_title()
            : m.mail_decrypt_for_reply_title()}
      </h2>
      <p class="text-sm text-surface-600 dark:text-surface-300 mb-3">
        {kind === 'forward'
          ? m.mail_decrypt_for_forward_body({ sender })
          : kind === 'edit-draft'
            ? m.mail_decrypt_for_draft_body()
            : m.mail_decrypt_for_reply_body({ sender })}
      </p>
      <form
        onsubmit={(e) => {
          e.preventDefault()
          prompt.submit(prompt.question?.value ?? null)
        }}
      >
        <label for="decrypt-prompt-passphrase" class="block text-xs text-surface-500 mb-1">
          {m.mail_decrypt_passphrase_label()}
        </label>
        <PasswordInput
          id="decrypt-prompt-passphrase"
          class="mb-2"
          inputClass="px-3 py-2 text-sm rounded-lg"
          bind:value={prompt.question.value}
          disabled={busy}
          autofocus={!busy}
        />
        {#if error && !busy}
          <p class="text-xs text-error-500 mb-3">{error}</p>
        {/if}
        <div class="flex justify-end gap-2 mt-2">
          <button
            type="button"
            class="btn btn-sm preset-outlined-surface-500"
            disabled={busy}
            onclick={() => prompt.submit(null)}
          >
            {m.mail_decrypt_cancel_button()}
          </button>
          <button
            type="submit"
            class="btn btn-sm preset-filled-primary-500"
            disabled={busy || !prompt.question.value}
          >
            {busy ? m.mail_decrypt_busy_button() : m.mail_decrypt_submit_button()}
          </button>
        </div>
      </form>
    </div>
  </div>
{/if}
