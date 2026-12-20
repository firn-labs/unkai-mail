/**
 * mailImportsStore — the mail imports of this profile (#658).
 *
 * They run in the backend, so the list there is the truth: App.svelte
 * calls `load` on every `mail-imports-changed`.  Only the progress in
 * between is applied here directly.
 */

import * as api from './api'
import type {
  ImportUploadReport,
  MailImportJob,
  MailImportProgress,
  MailImportReport,
} from './api'

export function hasEnded(job: MailImportJob): boolean {
  return job.state === 'done' || job.state === 'failed'
}

/** What happened to everything that went to an account. */
function uploads(report: MailImportReport): ImportUploadReport[] {
  const { upload, contacts, events, tasks, notes } = report
  return [upload, contacts, events, tasks, notes].filter((u) => u !== null)
}

/** Did everything that was asked for arrive? */
export function hasProblem(job: MailImportJob): boolean {
  if (job.state === 'failed') return true
  if (job.state !== 'done') return false
  return job.report.failed > 0 || uploads(job.report).some((u) => !u.complete || u.refused > 0)
}

/** Did an upload end early, so that it can be continued? */
export function canResume(job: MailImportJob): boolean {
  return job.state === 'done' && !job.cancelled && uploads(job.report).some((u) => !u.complete)
}

export function percentDone(job: MailImportJob): number {
  if (job.state !== 'running' || job.progress.total === 0) return 0
  return Math.round((job.progress.done / job.progress.total) * 100)
}

class MailImportsStore {
  /** Oldest first. */
  list = $state<MailImportJob[]>([])

  /** Called once for every import that has just ended. */
  onEnded: (job: MailImportJob) => void = () => {}

  private latest: Promise<void> = Promise.resolve()

  /** When this resolves, `list` includes everything that happened
   *  before the call, even if a newer `load` overtook this one. */
  load(): Promise<void> {
    const request: Promise<void> = api.archives.listMailImports().then(
      (list) => {
        if (this.latest !== request) return this.latest
        const active = new Set(this.list.filter((j) => !hasEnded(j)).map((j) => j.importId))
        this.list = list
        list.filter((j) => hasEnded(j) && active.has(j.importId)).forEach((j) => this.onEnded(j))
      },
      (e) => console.warn('list_mail_imports failed:', e),
    )
    this.latest = request
    return request
  }

  /** Another profile moved in.  Drops answers that are still on their way. */
  reset() {
    this.latest = Promise.resolve()
    this.list = []
  }

  applyProgress(progress: MailImportProgress) {
    const job = this.list.find((j) => j.importId === progress.importId)
    if (job?.state === 'running') job.progress = progress
  }

  cancel(importId: string) {
    void api.archives
      .cancelMailImport({ importId })
      .catch((e) => console.warn('cancel_mail_import failed:', e))
  }

  async resume(importId: string) {
    try {
      await api.archives.resumeMailImport({ importId })
    } catch (e) {
      console.warn('resume_mail_import failed:', e)
    }
    await this.load()
  }

  /** The user went to look at the mail.  An import that can be continued
   *  stays listed. */
  async seen(job: MailImportJob) {
    if (!canResume(job)) await this.dismiss(job.importId)
  }

  async dismiss(importId: string) {
    try {
      await api.archives.dismissMailImport({ importId })
    } catch (e) {
      console.warn('dismiss_mail_import failed:', e)
    }
    await this.load()
  }
}

export const mailImportsStore = new MailImportsStore()
