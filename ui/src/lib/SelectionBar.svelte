<script lang="ts">
  /**
   * What can be done with the selected rows of a list, at its lower edge
   * (`uk-sel`).  The list keeps its header, so nothing moves when a
   * selection starts or ends.
   *
   * Always render it, also without a selection: a screen reader only reads
   * out a change in an area that was there before.
   */

  import type { Snippet } from 'svelte'
  import Icon from './Icon.svelte'
  import { releaseOnEscape } from './dialogs'
  import { m } from '../paraglide/messages'

  interface Props {
    /** How many rows are selected.  0 hides the bar. */
    count: number
    onclear: () => void
    /** The actions, as `uk-ib t` buttons. */
    children: Snippet
  }
  let { count, onclear, children }: Props = $props()

  const label = $derived(count > 0 ? m.maillist_selected({ count }) : '')
</script>

<span class="uk-vh" role="status">{label}</span>
{#if count > 0}
  <div class="uk-sel" {@attach releaseOnEscape(() => onclear())}>
    <div role="toolbar" aria-label={label}>
      <span class="uk-sm uk-el mr-1 tabular-nums" aria-hidden="true">{label}</span>
      <!-- In a narrow list -->
      <span class="uk-sm mr-1 tabular-nums" aria-hidden="true">{count}</span>
      {@render children()}
      <button class="uk-ib t" title={m.maillist_clear_selection()} aria-label={m.maillist_clear_selection()} onclick={onclear}>
        <Icon name="close" size={16} />
      </button>
    </div>
  </div>
{/if}
