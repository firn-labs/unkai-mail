<script lang="ts">
  /**
   * DeleteDialog — asks before something is deleted for good.  Every such
   * question looks the same: Cancel first, then the red word without a
   * filled background, because a dangerous action is never the default.
   */
  import { closeOnEscape } from './dialogs'
  import { m } from '../paraglide/messages'

  interface Props {
    title: string
    /** What is lost. */
    text: string
    /** The button that deletes, also while it runs. */
    label: string
    busy?: boolean
    /** Why it didn't work. */
    error?: string
    onconfirm: () => void
    oncancel: () => void
  }
  let { title, text, label, busy = false, error = '', onconfirm, oncancel }: Props = $props()

  const titleId = $props.id()

  /** What runs can't be taken back. */
  function cancel() {
    if (!busy) oncancel()
  }
</script>

<div
  class="uk-veil dim"
  role="alertdialog"
  aria-modal="true"
  aria-labelledby={titleId}
  tabindex="-1"
  onmousedown={(e) => {
    if (e.target === e.currentTarget) cancel()
  }}
  {@attach closeOnEscape(cancel)}
>
  <div class="uk-dlg">
    <h2 class="uk-h2" id={titleId}>{title}</h2>
    <p class="uk-s2">{text}</p>
    {#if error}
      <div class="uk-note err" role="alert"><span class="uk-tx wrap-break-word">{error}</span></div>
    {/if}
    <div class="uk-r justify-end">
      <button class="uk-btn q" disabled={busy} onclick={cancel}>{m.delete_dialog_cancel()}</button>
      <button class="uk-btn dng" disabled={busy} onclick={onconfirm}>{label}</button>
    </div>
  </div>
</div>
