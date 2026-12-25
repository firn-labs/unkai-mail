/** File contents on their way through JSON. */

const CHUNK = 0x8000

export function toBase64(bytes: Uint8Array): string {
  const parts: string[] = []
  for (let i = 0; i < bytes.length; i += CHUNK) {
    // One call can't take a whole file as its arguments.
    parts.push(String.fromCharCode(...bytes.subarray(i, i + CHUNK)))
  }
  return btoa(parts.join(''))
}

export function fromBase64(text: string): Uint8Array<ArrayBuffer> {
  const binary = atob(text)
  const bytes = new Uint8Array(binary.length)
  for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i)
  return bytes
}

/** A copy of a command's arguments with base64 in place of bytes, which
 *  is how Rust reads them (`unkai_core::bytes`). */
export function encodeBytes(value: unknown): unknown {
  if (value instanceof Uint8Array) return toBase64(value)
  if (Array.isArray(value)) return value.map(encodeBytes)
  if (value !== null && typeof value === 'object') {
    const proto = Object.getPrototypeOf(value)
    // Dates and the like know themselves how to become JSON.
    if (proto === Object.prototype || proto === null) {
      return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, encodeBytes(v)]))
    }
  }
  return value
}

const TAG = '$bytes'

/** JSON that keeps bytes apart from text, to be read by `parseWithBytes`. */
export function stringifyWithBytes(value: unknown): string {
  return JSON.stringify(value, (_, v) => (v instanceof Uint8Array ? { [TAG]: toBase64(v) } : v))
}

export function parseWithBytes(json: string): unknown {
  return JSON.parse(json, (_, v) =>
    typeof v?.[TAG] === 'string' && Object.keys(v).length === 1 ? fromBase64(v[TAG]) : v,
  )
}
