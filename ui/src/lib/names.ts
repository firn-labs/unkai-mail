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
