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
    class="uk-veil dim"
    role="dialog"
    aria-modal="true"
    aria-labelledby="decrypt-prompt-title"
    tabindex="-1"
    onclick={(e) => {
      if (e.target === e.currentTarget) prompt.submit(null)
    }}
    onkeydown={(e) => e.key === 'Escape' && prompt.submit(null)}
  >
    <div class="uk-dlg">
      <h2 class="uk-h2" id="decrypt-prompt-title">
        {kind === 'forward'
          ? m.mail_decrypt_for_forward_title()
          : kind === 'edit-draft'
            ? m.mail_decrypt_for_draft_title()
            : m.mail_decrypt_for_reply_title()}
      </h2>
      <p class="uk-s2">
        {kind === 'forward'
          ? m.mail_decrypt_for_forward_body({ sender })
          : kind === 'edit-draft'
            ? m.mail_decrypt_for_draft_body()
            : m.mail_decrypt_for_reply_body({ sender })}
      </p>
      <form
        class="uk-col gap-4"
        onsubmit={(e) => {
          e.preventDefault()
          prompt.submit(prompt.question?.value ?? null)
        }}
      >
        <label class="uk-lab" for="decrypt-prompt-passphrase">
          <span>{m.mail_decrypt_passphrase_label()}</span>
          <PasswordInput id="decrypt-prompt-passphrase" bind:value={prompt.question.value} disabled={busy} autofocus={!busy} />
        </label>
        {#if error && !busy}
          <div class="uk-note err" role="alert"><span class="uk-tx">{error}</span></div>
        {/if}
        <div class="uk-r justify-end">
          <button type="button" class="uk-btn q" disabled={busy} onclick={() => prompt.submit(null)}>{m.mail_decrypt_cancel_button()}</button>
          <button type="submit" class="uk-btn pri" disabled={busy || !prompt.question.value}>
            {busy ? m.mail_decrypt_busy_button() : m.mail_decrypt_submit_button()}
          </button>
        </div>
      </form>
    </div>
  </div>
{/if}
