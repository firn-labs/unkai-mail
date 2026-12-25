/**
 * Saving what is still open before the window, the profile or the app
 * goes away.  An editor that saves by itself registers here (`autosave`
 * does it); whoever closes something asks `mayLeaveAll`.
 */

import { m } from '../paraglide/messages'
import * as api from './api'

/** Saves the rest of one editor.  `false` if that failed. */
type SaveJob = () => Promise<boolean>

const jobs = new Set<SaveJob>()

/** Offline, a save can take a minute to fail. */
const PATIENCE_MS = 5000

/** Returns the function that takes the job out again. */
export function onSaveWork(job: SaveJob): () => void {
  jobs.add(job)
  return () => jobs.delete(job)
}

/** Save everything.  `false` if something is not saved (in time). */
export async function saveWork(): Promise<boolean> {
  let timer: ReturnType<typeof setTimeout> | undefined
  const late = new Promise<boolean>((resolve) => {
    timer = setTimeout(() => resolve(false), PATIENCE_MS)
  })
  const all = Promise.all([...jobs].map((job) => job().catch(() => false)))
  const saved = await Promise.race([all.then((each) => each.every(Boolean)), late])
  clearTimeout(timer)
  return saved
}

/** Save everything; the user decides if that fails.  `onask` runs before
 *  the question. */
export async function mayLeaveAll(onask?: () => Promise<void>): Promise<boolean> {
  if (await saveWork()) return true
  await onask?.()
  return confirm(m.draft_discard_confirm())
}

/** The answer to the `save-work` event (`farewell.rs`). */
export async function answerFarewell(): Promise<void> {
  const answer = api.system.answerFarewell
  await answer({ answer: 'saving' })
  const leave = await mayLeaveAll(() => answer({ answer: 'asking' }))
  await answer({ answer: leave ? 'leave' : 'stay' })
}
