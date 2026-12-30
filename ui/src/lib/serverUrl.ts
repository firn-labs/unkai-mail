/** Server addresses as people type them, with or without `https://`. */

function parse(text: string): URL | null {
  const typed = text.trim()
  if (!typed) return null
  try {
    const url = new URL(/^[a-z][a-z0-9+.-]*:\/\//i.test(typed) ? typed : `https://${typed}`)
    return url.protocol === 'https:' || url.protocol === 'http:' ? url : null
  } catch {
    return null
  }
}

/** The server without path, login or query. `null` if it makes no sense. */
export function serverOrigin(text: string): string | null {
  return parse(text)?.origin ?? null
}

/** Where to ask for the certificate of a server. */
export function serverHostPort(text: string): { host: string; port: number } | null {
  const url = parse(text)
  return url && { host: url.hostname, port: url.port ? Number.parseInt(url.port, 10) : 443 }
}
