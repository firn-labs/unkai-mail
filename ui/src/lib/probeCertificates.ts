import * as api from './api'
import type { ProbedCert } from './api'
import { serverHostPort } from './serverUrl'

/** The connection of a mail account, as saved or still in a form. */
export interface MailServers {
  imap_host: string
  imap_port: number
  smtp_host: string
  smtp_port: number
  use_jmap: boolean
  jmap_url: string
}

/** The certificates of the servers the account really talks to. */
export async function probeCertificates(servers: MailServers): Promise<ProbedCert[]> {
  const jmap = servers.use_jmap ? serverHostPort(servers.jmap_url) : null
  if (jmap) return [await api.accounts.probeServerCertificate(jmap)]
  return api.accounts.probeMailCertificates({
    imapHost: servers.imap_host.trim(),
    imapPort: servers.imap_port,
    smtpHost: servers.smtp_host.trim(),
    smtpPort: servers.smtp_port,
  })
}
