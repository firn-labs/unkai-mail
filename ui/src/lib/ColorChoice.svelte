<script lang="ts">
  /**
   * ColorChoice — pick a colour for something of the user's own, such as a
   * calendar or a profile: the presets and, with `custom`, any other one.
   */
  import { COLOR_PRESETS } from './colorPresets'
  import { m } from '../paraglide/messages'

  interface Props {
    /** `#rrggbb`, or `null` if none is set. */
    value: string | null
    /** Offer the colour field of the system as well. */
    custom?: boolean
    disabled?: boolean
    onpick: (color: string) => void
  }
  let { value, custom = false, disabled = false, onpick }: Props = $props()
</script>

<div class="flex flex-wrap gap-2">
  {#each COLOR_PRESETS as swatch (swatch)}
    <button
      type="button"
      class={[
        'size-7 rounded-full',
        value === swatch && 'shadow-[0_0_0_2px_var(--uk-sheet),0_0_0_4px_var(--uk-acc)]',
      ]}
      style="background-color: {swatch}"
      title={swatch}
      aria-label={m.calendar_color_swatch({ color: swatch })}
      aria-pressed={value === swatch}
      {disabled}
      onclick={() => onpick(swatch)}
    ></button>
  {/each}
</div>
{#if custom}
  <label class="uk-r">
    <span class="uk-s2">{m.calendar_color_custom()}</span>
    <input
      type="color"
      class="h-8 w-12 rounded-lg"
      value={value ?? COLOR_PRESETS[0]}
      {disabled}
      oninput={(e) => onpick(e.currentTarget.value)}
    />
    {#if value}<span class="uk-mono uk-m">{value}</span>{/if}
  </label>
{/if}
