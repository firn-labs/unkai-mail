<script lang="ts">
  /** One line of the settings: what it is, a hint, and its control. */
  import type { Snippet } from 'svelte'

  interface Props {
    label: string
    /** The field the label belongs to. */
    for?: string
    hint?: string
    /** The hint is a warning or an error. */
    tone?: 'ok' | 'warn' | 'err'
    /** More under the hint, such as a second control. */
    more?: Snippet
    children?: Snippet
  }
  let { label, for: forId, hint, tone, more, children }: Props = $props()
  const color = { ok: 'text-ok!', warn: 'text-warn!', err: 'text-err!' }
</script>

<div class="uk-sr">
  <div class="uk-tx">
    {#if forId}<label for={forId}>{label}</label>{:else}<div>{label}</div>{/if}
    {#if hint}<span class={['wrap-break-word', tone && color[tone]]} aria-live={tone ? 'polite' : undefined}>{hint}</span>{/if}
    {@render more?.()}
  </div>
  {#if children}<div class="uk-r flex-none justify-end">{@render children()}</div>{/if}
</div>
