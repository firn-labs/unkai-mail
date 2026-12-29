import { expect, it } from 'vitest'
import { type AddressHit, addressParts } from './addressHit'

const hit: AddressHit = { placeId: 1, displayName: 'Somewhere, Earth', lat: 0, lon: 0 }

it('fills the fields from what the place has', () => {
  const address = { road: 'Main St', houseNumber: '5', village: 'Dorf', county: 'Kreis', postcode: '123' }
  expect(addressParts({ ...hit, address })).toEqual({
    street: 'Main St 5',
    locality: 'Dorf',
    region: 'Kreis',
    postal_code: '123',
    country: '',
  })
})

it('uses the name if there is no address', () => {
  expect(addressParts(hit)).toMatchObject({ street: 'Somewhere, Earth', country: '' })
})
