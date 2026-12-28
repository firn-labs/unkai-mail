<script lang="ts">
  // Small coloured chip for vCard email-kind labels (HOME / WORK
  // / CELL / OTHER / …) shown next to an address in autocomplete
  // dropdowns.  Renders through the shared Badge pill so the chip
  // language reads consistently across the app; tones are Skeleton
  // theme tokens, so the chip re-tints when the user switches
  // themes.
  import Badge, { type BadgeTone } from './Badge.svelte'
  import { m } from '../paraglide/messages'

  interface Props {
    /** vCard kind string — `HOME`, `WORK`, `CELL`, `OTHER`,
     *  `INTERNET`, etc.  Case-insensitive. */
    kind?: string | null
    /** Optional extra classes (margins / inline-block flags). */
    class?: string
  }
  let { kind = '', class: cls = '' }: Props = $props()

  const meta = $derived.by((): { label: string; tone: BadgeTone } | null => {
    const k = (kind ?? '').toLowerCase()
    if (!k) return null
    if (k.includes('work')) return { label: m.contact_form_kind_work(), tone: 'primary' }
    if (k.includes('home')) return { label: m.contact_form_kind_home(), tone: 'success' }
    if (k.includes('cell') || k.includes('mobile'))
      return { label: m.contact_form_kind_mobile(), tone: 'secondary' }
    if (k.includes('fax')) return { label: m.contact_form_kind_fax(), tone: 'warning' }
    if (k.includes('internet')) return { label: m.email_kind_internet(), tone: 'tertiary' }
    // Anything else is the user's own label.
    return { label: k === 'other' ? m.contact_form_kind_other() : (kind ?? k), tone: 'neutral' }
  })
</script>

{#if meta}
  <Badge label={meta.label} tone={meta.tone} class={cls} />
{/if}
