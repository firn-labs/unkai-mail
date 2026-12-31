import { describe, expect, it } from 'vitest'
import { setupSave, type SetupEntry } from './accountSetup'

const entry: SetupEntry = {
  displayName: 'Work',
  personName: 'Alex Morgan',
  email: 'alex@example.com',
  imapHost: 'mail.example.com',
  imapPort: 993,
  smtpHost: 'mail.example.com',
  smtpPort: 587,
  useJmap: false,
  jmapUrl: '',
}
const after = (change: Partial<SetupEntry>, password = false) =>
  setupSave(entry, { ...entry, ...change }, password)

describe('setupSave', () => {
  it('creates the account the first time', () => {
    expect(setupSave(null, entry, true)).toBe('mailbox')
  })

  it('saves nothing if the user only went back and forth', () => {
    expect(after({})).toBe('nothing')
  })

  it('needs no login for names and the outgoing server', () => {
    expect(after({ displayName: 'Private' })).toBe('details')
    expect(after({ smtpHost: 'smtp.example.com' })).toBe('details')
  })

  it('tests a new password or port', () => {
    expect(after({}, true)).toBe('login')
    expect(after({ imapPort: 1993 })).toBe('login')
  })

  it('replaces the account for another mailbox', () => {
    expect(after({ email: 'jane@example.com' })).toBe('mailbox')
    expect(after({ imapHost: 'other.example.com' })).toBe('mailbox')
    expect(after({ useJmap: true, jmapUrl: 'https://jmap.example.com' })).toBe('mailbox')
  })

  it('takes another spelling of the same mailbox as the same', () => {
    expect(after({ email: 'Alex@example.com ' })).toBe('details')
  })
})
