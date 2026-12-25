/**
 * Pictures that are kept to show them again.  A blob URL holds its data
 * until it is revoked, no matter who still knows the URL, so whatever
 * leaves the cache is revoked.
 */

function release(url: string) {
  if (url.startsWith('blob:')) URL.revokeObjectURL(url)
}

/** By bytes: such an entry goes when the bytes are gone. */
const byBytes = new WeakMap<object, string>()
const cleanup = new FinalizationRegistry<string>(release)

export class ThumbCache {
  /** The one used last is at the end. */
  #byKey = new Map<string, { url: string; size: number }>()
  #size = 0

  constructor(private readonly limit: number) {}

  get(key: string | object): string | undefined {
    if (typeof key !== 'string') return byBytes.get(key)
    const entry = this.#byKey.get(key)
    if (!entry) return undefined
    this.#byKey.delete(key)
    this.#byKey.set(key, entry)
    return entry.url
  }

  /** `size` is roughly what the URL keeps in memory. */
  put(key: string | object, url: string, size: number) {
    if (typeof key !== 'string') {
      byBytes.set(key, url)
      if (url.startsWith('blob:')) cleanup.register(key, url)
      return
    }
    this.#drop(key)
    this.#byKey.set(key, { url, size })
    this.#size += size
    for (const oldest of [...this.#byKey.keys()]) {
      // The newest one stays, however large it is: it is on screen.
      if (this.#size <= this.limit || oldest === key) break
      this.#drop(oldest)
    }
  }

  #drop(key: string) {
    const entry = this.#byKey.get(key)
    if (!entry) return
    this.#byKey.delete(key)
    this.#size -= entry.size
    release(entry.url)
  }
}
