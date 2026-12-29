<script lang="ts">
  /**
   * AddressSuggestField — the street of a contact's address (#259).
   * Picking a suggestion fills the whole address.
   */
  import AddressSearchInput from './AddressSearchInput.svelte'
  import { type AddressPick, addressParts } from './addressHit'
  import { m } from '../paraglide/messages'

  interface Props {
    street: string
    placeholder?: string
    lang?: string
    /** The user's consent to the address search. */
    enabled?: boolean
    onstreetchange: (v: string) => void
    onpick: (parts: AddressPick) => void
  }

  let { street, placeholder, lang, enabled, onstreetchange, onpick }: Props = $props()
</script>

<AddressSearchInput
  value={street}
  {placeholder}
  label={m.contact_form_placeholder_street()}
  {lang}
  {enabled}
  keepOnMiss
  oninput={onstreetchange}
  onpick={(hit) => onpick(addressParts(hit))}
/>
