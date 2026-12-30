import { expect, test } from 'vitest'
import { meetingUrl } from './meetingUrl'

test('the URL of the event comes first', () => {
  expect(meetingUrl({ url: 'https://a.example/1', location: 'https://b.example/2' })).toBe('https://a.example/1')
  expect(meetingUrl({ url: null, location: 'Room 2', description: 'Join (https://b.example/2).' })).toBe('https://b.example/2')
})

test('a place is not a link', () => {
  expect(meetingUrl({ url: null, location: 'Main street 5', description: 'ftp://x.example' })).toBeNull()
  expect(meetingUrl({})).toBeNull()
})
