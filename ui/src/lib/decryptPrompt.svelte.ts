/**
 * Decrypts a mail before the user answers, forwards or edits it, and asks
 * for the passphrase if necessary (#341).  `DecryptPromptDialog` shows the
 * question.  Every window that offers these actions has its own, so the
 * question appears where the user clicked.
 */

import { m } from '../paraglide/messages'
import * as api from './api'
import { formatError } from './errors'
import { type ProtectedMail, type ThreadedMail, wasEncrypted, withDecrypted } from './mailDraft'

export type DecryptKind = 'reply' | 'reply-all' | 'forward' | 'edit-draft'

export interface DecryptableMail extends ThreadedMail, ProtectedMail {
  account_id: string
  folder: string
  uid: number
  from: string
  body_text: string | null
  body_html?: string | null
  attachments?: unknown[]
}

export interface Decrypted<T> {
  mail: T
  /** For the attachments, which are decrypted later.  Empty if the backend
   *  takes it from the keychain, `null` if nothing had to be decrypted.
   *  Never store it anywhere. */
  passphrase: string | null
}

interface Question {
  kind: DecryptKind
  from: string
  /** What the user types. */
  value: string
  error: string
  /** Decrypting, so the dialog can't be closed. */
  busy: boolean
  answer: (passphrase: string | null) => void
}

/** Whether the mail has to be decrypted, although it may be readable
 *  already because the user opened it. */
function needsKey(mail: DecryptableMail, kind: DecryptKind): boolean {
  if (!wasEncrypted(mail)) return false
  // Saving replaces the draft, so what is opened must be complete.
  if (kind === 'edit-draft') return true
  // Only the decrypted mail knows the real files.
  if (kind === 'forward' && mail.attachments?.length) return true
  return !mail.body_text?.trim() && !mail.body_html?.trim()
}

function reason(e: unknown): string {
  return (formatError(e) || m.mail_decrypt_failed()).replace(/^Crypto:\s*/i, '')
}

export class DecryptPrompt {
  /** What the dialog asks. */
  question = $state<Question | null>(null)
  #cancelled = 0

  /** From the dialog.  `null` if the user doesn't want to. */
  submit(passphrase: string | null) {
    if (this.question && !this.question.busy) this.question.answer(passphrase)
  }

  /** Give up on everything, also on what is being decrypted. */
  cancel() {
    this.#cancelled += 1
    this.question?.answer(null)
    this.question = null
  }

  /** `mail` with its readable content, or `null` if the user cancelled. */
  async decrypt<T extends DecryptableMail>(
    mail: T,
    kind: DecryptKind,
  ): Promise<Decrypted<T> | null> {
    if (!needsKey(mail, kind)) return { mail, passphrase: null }
    const started = this.#cancelled
    const cancelled = () => started !== this.#cancelled
    const ref = { accountId: mail.account_id, folder: mail.folder, uid: mail.uid }

    let error = ''
    try {
      // Returns nothing at once unless the account unlocks automatically.
      const auto = await api.crypto.tryAutoDecryptMessage(ref)
      if (cancelled()) return null
      if (auto) return { mail: withDecrypted(mail, auto), passphrase: '' }
    } catch (e) {
      error = reason(e)
    }

    while (!cancelled()) {
      const passphrase = await this.#ask(mail, kind, error)
      if (passphrase === null) return null
      const question = this.question
      if (question) question.busy = true
      try {
        const decrypted = await api.crypto.decryptMessage({ ...ref, pgpPassphrase: passphrase })
        if (cancelled()) return null
        this.question = null
        return { mail: withDecrypted(mail, decrypted), passphrase }
      } catch (e) {
        error = reason(e)
      }
    }
    return null
  }

  #ask(mail: DecryptableMail, kind: DecryptKind, error: string): Promise<string | null> {
    // Another mail was waiting for an answer.
    if (this.question && !this.question.busy) this.question.answer(null)
    return new Promise((resolve) => {
      this.question = {
        kind,
        from: mail.from,
        value: '',
        error,
        busy: false,
        answer: (passphrase) => {
          if (passphrase === null) this.question = null
          resolve(passphrase)
        },
      }
    })
  }
}
