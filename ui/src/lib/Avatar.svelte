<script lang="ts">
  /**
   * Avatar — round photo or initials circle.  Used by ContactsView
   * (contact list rows, mailing-list member rows) and MailList (the
   * sender column on each envelope row, #305).  Centralising the
   * markup here keeps the two views visually identical without each
   * having to repeat the photo/initials branching.
   *
   * The size is driven via inline `width` / `height` style (not a
   * Tailwind `w-N h-N` class) so a numeric prop survives Tailwind's
   * just-in-time class scanner — dynamically composed utility class
   * names get purged out of the final CSS bundle.
   */
  import { nameInitials } from './fromHeader'

  interface Props {
    /** Pre-resolved photo URL (e.g. via `contactPhotoSrc`).  Pass
     *  null/undefined to render the initials fallback. */
    photo?: string | null
    /** String the initial letter is taken from.  Required so we
     *  always have *something* to render even when the photo URL is
     *  missing or 404s mid-flight. */
    displayName: string
    /** Pixel size — used for both width/height and the font-size of
     *  the initial letter (scaled to ~40% of the box).  32 matches
     *  the contact-row layout; mail rows use 36 for visual balance
     *  against the two-line text block. */
    size?: number
    /** Optional `<img alt>` text.  Defaults to empty (decorative) —
     *  the sender's name is already rendered next to the avatar, so
     *  duplicating it would just produce a screen-reader stutter. */
    alt?: string
  }

  const {
    photo,
    displayName,
    size = 32,
    alt = '',
  }: Props = $props()

  // Two-letter initials when the name has more than one word
  // ("Max Mustermann" → "MM"), single letter otherwise.  See
  // `nameInitials` in fromHeader.ts for the full rule table.
  const initials = $derived(nameInitials(displayName))

  const sizePx = $derived(`${size}px`)
  // Font scales down a notch when there are two glyphs to fit so the
  // pair doesn't crowd the circle.  Floor at 9 px so the smallest
  // (28 px) avatars stay legible.
  const fontPx = $derived(
    `${Math.max(9, Math.round(size * (initials.length > 1 ? 0.36 : 0.42)))}px`,
  )
</script>

{#if photo}
  <img
    src={photo}
    {alt}
    loading="lazy"
    class="uk-av object-cover"
    style="width: {sizePx}; height: {sizePx};"
  />
{:else}
  <span
    class="uk-av"
    style="width: {sizePx}; height: {sizePx}; font-size: {fontPx};"
    aria-hidden="true"
  >
    {initials}
  </span>
{/if}
