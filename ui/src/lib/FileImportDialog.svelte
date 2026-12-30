<script lang="ts">
  /**
   * FileImportDialog — bring a `.vcf` or `.ics` file in: choose where it
   * goes (`children`) and the file, run it, and see what was skipped and
   * why before closing (#484, #518).
   */
  import type { Snippet } from 'svelte'
  import Icon from './Icon.svelte'
  import { m } from '../paraglide/messages'

  interface Props {
    title: string
    intro: string
    /** The name of the chosen file, empty without one. */
    fileName: string
    /** Everything needed is chosen. */
    ready: boolean
    busy: boolean
    error: string
    /** How it went, once it ran. */
    result?: { summary: string; errors: string[] }
    onpickfile: () => void
    onrun: () => void
    onclose: () => void
    children: Snippet
  }
  const { title, intro, fileName, ready, busy, error, result, onpickfile, onrun, onclose, children }: Props = $props()
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.key === 'Escape' && !busy) onclose()
  }}
/>

<div
  class="uk-veil dim"
  role="dialog"
  aria-modal="true"
  aria-labelledby="file-import-title"
  tabindex="-1"
  onmousedown={(e) => {
    if (e.target === e.currentTarget && !busy) onclose()
  }}
>
  <div class="uk-dlg">
    <div class="uk-col gap-1">
      <h2 class="uk-h2" id="file-import-title">{title}</h2>
      <p class="uk-s2">{intro}</p>
    </div>
    {@render children()}
    <div class="uk-lab">
      <span>{m.file_import_file()}</span>
      <div class="uk-r">
        <span class={['uk-grow uk-el', !fileName && 'uk-m']} title={fileName}>{fileName || m.file_import_no_file()}</span>
        <button class="uk-btn sml flex-none" disabled={busy} onclick={onpickfile}>{m.settings_archives_import_button()}</button>
      </div>
    </div>
    {#if result}
      <div class="uk-note ok" role="status">
        <Icon name="success" size={18} />
        <span class="uk-tx">{result.summary}</span>
      </div>
      {#if result.errors.length > 0}
        <div class="uk-col gap-1">
          <p class="uk-sm uk-m">{m.file_import_errors()}</p>
          <ul class="uk-sm max-h-32 overflow-y-auto text-err">
            {#each result.errors as problem}<li class="wrap-break-word">{problem}</li>{/each}
          </ul>
        </div>
      {/if}
    {/if}
    {#if error}
      <div class="uk-note err" role="alert"><span class="uk-tx wrap-break-word">{error}</span></div>
    {/if}
    <div class="uk-r justify-end">
      {#if result}
        <button class="uk-btn pri" onclick={onclose}>{m.signature_popout_done()}</button>
      {:else}
        <button class="uk-btn q" disabled={busy} onclick={onclose}>{m.account_setup_cert_button_cancel()}</button>
        <button class="uk-btn pri" disabled={busy || !ready} onclick={onrun}>
          {#if busy}<Icon name="loading" size={18} />{/if}
          {busy ? m.file_import_running() : m.settings_import()}
        </button>
      {/if}
    </div>
  </div>
</div>
