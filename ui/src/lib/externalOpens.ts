/**
 * Files and links that the system hands to the app.
 *
 * The backend keeps each one until it is fetched, and also sends it as an
 * event to the window the user was in last.  So the same one can come twice,
 * and at the start more than one caller may fetch.
 */

/** Long enough for both ways, short enough that the user can click the same
 *  link again. */
const REPEAT_MS = 3000

export class ExternalOpens {
  /** What was opened, and when. */
  #recent = new Map<string, number>()
  #fetch: () => Promise<string[]>

  constructor(fetch: () => Promise<string[]>) {
    this.#fetch = fetch
  }

  /** What there is to open now, with the one from the event. */
  async take(fromEvent?: string): Promise<string[]> {
    let waiting: string[] = []
    try {
      waiting = await this.#fetch()
    } catch (e) {
      console.warn('fetching what the system handed over failed', e)
    }
    const now = Date.now()
    for (const [item, at] of this.#recent) {
      if (now - at > REPEAT_MS) this.#recent.delete(item)
    }
    const fresh = [...new Set(fromEvent ? [...waiting, fromEvent] : waiting)].filter(
      (item) => !this.#recent.has(item),
    )
    for (const item of fresh) this.#recent.set(item, now)
    return fresh
  }
}
