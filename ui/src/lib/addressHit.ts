/** What the address search (Nominatim) returns, and how a contact form uses it. */

export interface GeocodeAddress {
  road?: string | null
  houseNumber?: string | null
  neighbourhood?: string | null
  suburb?: string | null
  city?: string | null
  town?: string | null
  village?: string | null
  hamlet?: string | null
  municipality?: string | null
  county?: string | null
  state?: string | null
  stateDistrict?: string | null
  region?: string | null
  postcode?: string | null
  country?: string | null
  countryCode?: string | null
}

/** A result of `geocode_search`. */
export interface AddressHit {
  placeId: number
  displayName: string
  lat: number
  lon: number
  osmType?: string | null
  class?: string | null
  kind?: string | null
  address?: GeocodeAddress | null
}

/** What the parent gets back when the user picks a suggestion. */
export interface AddressPick {
  street: string
  locality: string
  region: string
  postal_code: string
  country: string
}

/** Map a Nominatim `address` object to the form fields.
 *  Locality / region fall back through the OSM hierarchy
 *  because Nominatim only emits the keys it has — a German
 *  city sets `city`, a small village sets `village`, etc.
 *  Street combines `road` with `house_number`; ordering is
 *  language-dependent in real life, but `road house_number`
 *  works for most European postal conventions including DE.
 *
 *  Fallback: a hit with no `address` block at all (rare,
 *  but Nominatim returns these for some POI / amenity hits)
 *  seeds `street` with the human-readable `display_name`
 *  rather than emptying the form silently — picking *any*
 *  suggestion should produce *something* visible. */
export function addressParts(hit: AddressHit): AddressPick {
  const a = hit.address ?? ({} as GeocodeAddress)
  const street = [a.road ?? '', a.houseNumber ?? '']
    .map((s) => s.trim())
    .filter((s) => s.length > 0)
    .join(' ')
  const locality =
    a.city
    || a.town
    || a.village
    || a.hamlet
    || a.municipality
    || a.suburb
    || a.neighbourhood
    || ''
  const region =
    a.state || a.stateDistrict || a.region || a.county || ''
  const postal_code = a.postcode || ''
  const country = a.country || ''
  if (!street && !locality && !region && !postal_code && !country) {
    return {
      street: hit.displayName,
      locality: '',
      region: '',
      postal_code: '',
      country: '',
    }
  }
  return { street, locality, region, postal_code, country }
}
