/**
 * Downloads the files that the user picked in `NextcloudFileBrowser`, to
 * attach them to a mail.  `DownloadList` shows how far it is (#160).
 */

import { m } from '../paraglide/messages'
import * as api from './api'
import { formatError } from './errors'
import { basename } from './names'

export type DownloadStatus =
  | { kind: 'pending' }
  | { kind: 'downloading' }
  | { kind: 'done' }
  | { kind: 'failed'; message: string }

export interface DownloadedFile {
  filename: string
  content_type: string
  data: Uint8Array<ArrayBuffer>
}

/** What is known about the files of the open folder. */
interface Entry {
  path: string
  content_type: string | null
}

export class NextcloudDownloads {
  busy = $state(false)
  /** By path. */
  files = $state.raw<ReadonlyMap<string, DownloadStatus>>(new Map())

  /** While it runs, and after it as long as there is an error to read. */
  readonly visible = $derived(
    this.files.size > 0 &&
      (this.busy || [...this.files.values()].some((s) => s.kind === 'failed')),
  )

  /** Finished files first, then the running ones, then the rest. */
  readonly rows = $derived(
    [...this.files].sort((a, b) => RANK[a[1].kind] - RANK[b[1].kind]),
  )

  /** All files or an error.  They are loaded side by side. */
  async run(ncId: string, paths: string[], entries: Entry[]): Promise<DownloadedFile[]> {
    this.busy = true
    this.files = new Map(paths.map((path) => [path, { kind: 'pending' }]))
    try {
      return await Promise.all(paths.map((path) => this.#load(ncId, path, entries)))
    } finally {
      this.busy = false
    }
  }

  async #load(ncId: string, path: string, entries: Entry[]): Promise<DownloadedFile> {
    this.#set(path, { kind: 'downloading' })
    try {
      const data = await api.nextcloud.downloadNextcloudFile({ ncId, path })
      this.#set(path, { kind: 'done' })
      return {
        filename: basename(path),
        // Unknown for a file from another folder than the open one.
        // Sending finds it out from the name then.
        content_type:
          entries.find((e) => e.path === path)?.content_type ?? 'application/octet-stream',
        data,
      }
    } catch (e) {
      this.#set(path, {
        kind: 'failed',
        message: formatError(e) || m.nextcloud_file_picker_failed(),
      })
      throw e
    }
  }

  #set(path: string, status: DownloadStatus) {
    this.files = new Map(this.files).set(path, status)
  }
}

const RANK: Record<DownloadStatus['kind'], number> = {
  done: 0,
  failed: 0,
  downloading: 1,
  pending: 2,
}
