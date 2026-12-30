/** Short forms of names and paths. */

/** One or two letters for an avatar without a picture. */
export function initials(name: string): string {
  const parts = name.trim().split(/\s+/).filter(Boolean)
  if (parts.length === 0) return '?'
  // By character, as an emoji takes two places in a string.
  const first = [...parts[0]][0]
  const last = parts.length > 1 ? [...parts[parts.length - 1]][0] : ''
  return (first + last).toUpperCase()
}

/** The last part of a Nextcloud path. */
export function basename(path: string): string {
  return path.split('/').filter(Boolean).pop() ?? path
}

/** What a file tile says: the ending, if it is short enough. */
export function extensionLabel(filename: string): string {
  const extension = filename.includes('.') ? filename.split('.').pop()! : ''
  return extension.length > 0 && extension.length <= 4 ? extension.toUpperCase() : ''
}

/** The host of a server address, for a label. */
export function hostname(url: string): string {
  try {
    return new URL(url).host
  } catch {
    return url
  }
}
