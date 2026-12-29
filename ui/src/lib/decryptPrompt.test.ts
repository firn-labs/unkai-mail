import { beforeEach, expect, it, vi } from 'vitest'

const crypto = vi.hoisted(() => ({ tryAutoDecryptMessage: vi.fn(), decryptMessage: vi.fn() }))
vi.mock('./api', () => ({ crypto }))
import { type DecryptableMail, type DecryptKind, DecryptPrompt } from './decryptPrompt.svelte'

const locked: DecryptableMail = {
  account_id: 'acc',
  folder: 'INBOX',
  uid: 7,
  from: 'you@example.com',
  body_text: null,
  body_html: null,
  protection: 'encrypted',
  attachments: ['envelope'],
}
const content = {
  body_text: 'hello',
  body_html: null,
  attachments: ['plan.pdf'],
  encrypted_with: 'smime',
  in_reply_to: 'b@x',
  references_ids: ['a@x', 'b@x'],
}

const asked = (prompt: DecryptPrompt) =>
  vi.waitFor(() => expect(prompt.question?.busy).toBe(false))

beforeEach(() => {
  vi.resetAllMocks()
  crypto.tryAutoDecryptMessage.mockResolvedValue(null)
  crypto.decryptMessage.mockResolvedValue(content)
})

it('keeps the encryption and the thread of the mail', async () => {
  crypto.tryAutoDecryptMessage.mockResolvedValue(content)
  const prompt = new DecryptPrompt()
  expect(await prompt.decrypt(locked, 'reply')).toEqual({
    mail: { ...locked, ...content },
    passphrase: '',
  })
  expect(prompt.question).toBeNull()
})

it('asks again after a wrong passphrase', async () => {
  crypto.decryptMessage.mockRejectedValueOnce('Crypto: wrong passphrase')
  const prompt = new DecryptPrompt()
  const result = prompt.decrypt(locked, 'reply')
  await asked(prompt)
  prompt.submit('nope')
  await vi.waitFor(() => expect(prompt.question?.error).toBe('wrong passphrase'))
  expect(prompt.question).toMatchObject({ busy: false, value: '' })
  prompt.submit('secret')
  expect(await result).toEqual({ mail: { ...locked, ...content }, passphrase: 'secret' })
  expect(prompt.question).toBeNull()
})

it('cancels', async () => {
  const prompt = new DecryptPrompt()
  const result = prompt.decrypt(locked, 'forward')
  await asked(prompt)
  prompt.submit(null)
  expect(await result).toBeNull()
  expect(prompt.question).toBeNull()
  expect(crypto.decryptMessage).not.toHaveBeenCalled()
})

it('drops what is being decrypted when the profile changes', async () => {
  let finish = (_: unknown) => {}
  crypto.decryptMessage.mockReturnValue(new Promise((resolve) => (finish = resolve)))
  const prompt = new DecryptPrompt()
  const result = prompt.decrypt(locked, 'reply')
  await asked(prompt)
  prompt.submit('secret')
  await vi.waitFor(() => expect(crypto.decryptMessage).toHaveBeenCalled())
  prompt.submit(null)
  expect(prompt.question?.busy).toBe(true)
  prompt.cancel()
  finish(content)
  expect(await result).toBeNull()
})

it('only decrypts when it has to', async () => {
  const opened = { ...locked, body_text: 'hello' }
  const prompt = new DecryptPrompt()
  for (const [mail, kind] of [
    [{ ...locked, protection: null }, 'forward'],
    [opened, 'reply'],
    [{ ...opened, attachments: [] }, 'forward'],
  ] satisfies [DecryptableMail, DecryptKind][]) {
    expect(await prompt.decrypt(mail, kind)).toEqual({ mail, passphrase: null })
  }
  expect(crypto.tryAutoDecryptMessage).not.toHaveBeenCalled()

  crypto.tryAutoDecryptMessage.mockResolvedValue(content)
  await prompt.decrypt(opened, 'forward')
  await prompt.decrypt({ ...opened, attachments: [] }, 'edit-draft')
  expect(crypto.tryAutoDecryptMessage).toHaveBeenCalledTimes(2)
})
