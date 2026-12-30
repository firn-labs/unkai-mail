<script lang="ts" module>
  /**
   * Badge — the one pill shape.
   *
   * Every small status or label goes through this component, so that they
   * look the same everywhere.  Don't build another one; if a new meaning
   * appears, add a tone here and in the conventions.
   */
  export type BadgeTone =
    | 'neutral'
    | 'primary'
    | 'secondary'
    | 'tertiary'
    | 'success'
    | 'warning'
    | 'error'

  export const BADGE_TONE_CLASSES: Record<BadgeTone, string> = {
    neutral: '',
    primary: 'acc',
    secondary: '',
    tertiary: '',
    success: 'ok',
    warning: 'warn',
    error: 'err',
  }
</script>

<script lang="ts">
  import Icon, { type IconName } from './Icon.svelte'

  interface Props {
    label: string
    tone?: BadgeTone
    /** Optional leading icon from the registry, rendered at 11px. */
    icon?: IconName
    /** Tooltip + aria-label for badges whose label alone is terse
     *  (e.g. "PGP" → "Encrypted with OpenPGP"). */
    title?: string
    /** Extra classes (margins / alignment flags only). */
    class?: string
  }
  let { label, tone = 'neutral', icon, title, class: cls = '' }: Props = $props()
</script>

<span
  class="uk-chip h-5! gap-1! rounded-[6px]! px-1.5! align-middle text-xs! {BADGE_TONE_CLASSES[tone]} {cls}"
  {title}
  aria-label={title}
>
  {#if icon}<Icon name={icon} size={12} />{/if}
  <span>{label}</span>
</span>
