<script lang="ts">
  /**
   * LocationField — the event editor's Location row (#280).
   *
   * Picking a suggestion hands the parent its name and coordinates, which
   * it keeps for the event's `GEO` property.  Typing on drops the
   * coordinates, so the map doesn't show a place the text no longer names.
   */
  import AddressSearchInput from './AddressSearchInput.svelte'
  import { m } from '../paraglide/messages'

  interface Props {
    value: string
    latitude: number | null
    longitude: number | null
    placeholder?: string
    lang?: string
    /** The user's consent to the address search. */
    enabled?: boolean
    /** The user typed or picked something. */
    onpick: (value: string, latitude: number | null, longitude: number | null) => void
  }

  let { value, latitude, longitude, placeholder, lang, enabled, onpick }: Props = $props()
</script>

<AddressSearchInput
  {value}
  id="event-location"
  inputClass="input w-full px-3 py-2 text-sm rounded-lg"
  {placeholder}
  label={m.location_field_label()}
  {lang}
  {enabled}
  detail={(hit) => hit.kind || hit.class}
  oninput={(next) => {
    const same = next === value
    onpick(next, same ? latitude : null, same ? longitude : null)
  }}
  onpick={(hit) => onpick(hit.displayName, hit.lat, hit.lon)}
/>
