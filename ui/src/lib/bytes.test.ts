import { expect, test } from 'vitest'
import { encodeBytes, fromBase64, parseWithBytes, stringifyWithBytes, toBase64 } from './bytes'

test('base64 there and back, also for large files', () => {
  const bytes = new Uint8Array(200_001).map((_, i) => i * 7)
  expect(fromBase64(toBase64(bytes))).toEqual(bytes)
  expect(toBase64(new Uint8Array())).toBe('')
})

test('arguments get base64 wherever the bytes are', () => {
  const date = new Date(0)
  const args = { id: 1, none: null, mail: { files: [{ data: new Uint8Array([0, 255]) }] }, date }
  expect(encodeBytes(args)).toEqual({ id: 1, none: null, mail: { files: [{ data: 'AP8=' }] }, date })
  // The caller goes on using its own.
  expect(args.mail.files[0].data).toBeInstanceOf(Uint8Array)
})

test('a payload keeps bytes and text apart', () => {
  const payload = { text: 'AP8=', files: [{ data: new Uint8Array([0, 255]) }], none: null }
  expect(parseWithBytes(stringifyWithBytes(payload))).toEqual(payload)
})
