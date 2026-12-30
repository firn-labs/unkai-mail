/**
 * Mail-account management: setup wizard discovery, connection tests,
 * certificate trust probing, and CRUD on the account list.
 *
 * Generated wrappers over the backend commands (#473) — one typed
 * function per `#[tauri::command]`. Argument keys mirror the Rust
 * parameter names (camelCased, as Tauri expects on the wire).
 */

import { call } from './core'
import type {
  Account,
  DiscoveredAccount,
  JmapServer,
  ProbedCert,
  ProviderPreset,
  TrustedCert,
} from './types'

export function addAccount(args: { account: Account; password: string }): Promise<void> {
  return call('add_account', args)
}

export function updateAccount(args: { account: Account }): Promise<void> {
  return call('update_account', args)
}

export function removeAccount(args: { id: string }): Promise<void> {
  return call('remove_account', args)
}

export function getAccounts(): Promise<Account[]> {
  return call('get_accounts')
}

export function setAccountPassword(args: { id: string; password: string }): Promise<void> {
  return call('set_account_password', args)
}

export function discoverAccountSettings(args: {
  email: string
}): Promise<DiscoveredAccount | null> {
  return call('discover_account_settings', args)
}

/** `null` if none was found and the user has to enter it. */
export function discoverJmapServer(args: {
  email: string
  mailHost: string | null
}): Promise<JmapServer | null> {
  return call('discover_jmap_server', args)
}

export function listProviderPresets(): Promise<ProviderPreset[]> {
  return call('list_provider_presets')
}

export function probeServerCertificate(args: { host: string; port: number }): Promise<ProbedCert> {
  return call('probe_server_certificate', args)
}

export function probeMailCertificates(args: {
  imapHost: string
  imapPort: number
  smtpHost: string
  smtpPort: number
}): Promise<ProbedCert[]> {
  return call('probe_mail_certificates', args)
}

export function testConnection(args: {
  host: string
  port: number
  username: string
  password: string
  trustedCerts?: TrustedCert[] | null
}): Promise<string> {
  return call('test_connection', args)
}

/** `password` can be an API token. `null` takes the one saved for
 *  `accountId`. */
export function testJmapConnection(args: {
  jmapUrl: string
  username: string
  password: string | null
  accountId?: string
  trustedCerts?: TrustedCert[] | null
}): Promise<string> {
  return call('test_jmap_connection', args)
}
