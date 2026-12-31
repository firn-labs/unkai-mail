/**
 * What a mail folder is for: the Inbox, Drafts, Trash and so on.
 *
 * The server's special-use attribute (RFC 6154) decides.  Only for a
 * role no folder is marked with does a usual name count, and only the
 * whole name at the top of the mailbox: "Presentations" is not a Sent
 * folder.  The names are those of `FolderRole::names` in
 * `unkai-core/src/mail_util.rs`; keep the two lists the same.
 */

import type { IconName } from './Icon.svelte'

export type FolderRole = 'inbox' | 'drafts' | 'sent' | 'flagged' | 'archive' | 'junk' | 'trash'

export interface FolderLike {
  name: string
  delimiter: string | null
  attributes: string[]
}

interface RoleRule {
  role: FolderRole
  icon: IconName
  attributes: string[]
  names: string[]
}

/** In the order folder lists show them. */
const RULES: RoleRule[] = [
  { role: 'inbox', icon: 'inbox', attributes: ['inbox'], names: ['inbox'] },
  {
    role: 'drafts',
    icon: 'drafts',
    attributes: ['drafts'],
    names: ['drafts', 'draft', 'entwürfe', 'entwurf', 'brouillons', 'brouillon'],
  },
  {
    role: 'sent',
    icon: 'sent',
    attributes: ['sent'],
    names: [
      'sent', 'sent items', 'sent messages', 'sent mail', 'sent-mail',
      'gesendet', 'gesendete elemente', 'gesendete objekte',
      'envoyés', 'messages envoyés', 'éléments envoyés',
    ],
  },
  { role: 'flagged', icon: 'star', attributes: ['flagged', 'starred'], names: [] },
  {
    role: 'archive',
    icon: 'archive',
    attributes: ['archive'],
    names: ['archive', 'archives', 'archiv', 'archivé', 'archivés', 'all mail', 'alle nachrichten'],
  },
  {
    role: 'junk',
    icon: 'spam',
    attributes: ['junk', 'spam'],
    names: [
      'junk', 'junk mail', 'junk email', 'junk e-mail', 'junk-e-mail', 'spam', 'bulk mail',
      'courrier indésirable', 'indésirables',
    ],
  },
  {
    role: 'trash',
    icon: 'trash',
    attributes: ['trash', 'deleted'],
    names: [
      'trash', 'bin', 'deleted', 'deleted items', 'deleted messages',
      'papierkorb', 'gelöscht', 'gelöschte elemente', 'gelöschte objekte',
      'corbeille', 'éléments supprimés',
    ],
  },
]

/** The usual name of a folder at the top of the mailbox.  Some servers
 *  put everything below INBOX, Gmail its own folders below "[Gmail]". */
function topName({ name, delimiter }: FolderLike): string | null {
  const parts = name.toLowerCase().split(delimiter || '/')
  if (parts.length === 1) return parts[0]
  const belowRoot = parts[0] === 'inbox' || parts[0].startsWith('[')
  return parts.length === 2 && belowRoot ? parts[1] : null
}

/** The folders of one account that have a role, by name. */
export function folderRoles(folders: FolderLike[]): Map<string, FolderRole> {
  const roles = new Map<string, FolderRole>()
  for (const { role, attributes, names } of RULES) {
    const free = folders.filter((f) => !roles.has(f.name))
    const marked = free.filter((f) =>
      f.attributes.some((a) => attributes.includes(a.replace(/^\\/, '').toLowerCase())),
    )
    const found = marked.length
      ? marked
      : free.filter((f) => names.includes(topName(f) ?? '')).slice(0, 1)
    for (const f of found) roles.set(f.name, role)
  }
  return roles
}

/** The one folder per role that is shown under the name of the role, in
 *  the language of the app.  Some servers mark two folders ("Sent" and
 *  "Sent Messages"): the other one keeps its own name, or nobody could
 *  tell them apart. */
export function titledFolders(roles: Map<string, FolderRole>): Map<string, FolderRole> {
  const first = new Map<FolderRole, string>()
  for (const [name, role] of roles) {
    const other = first.get(role)
    if (other === undefined || name.length < other.length) first.set(role, name)
  }
  return new Map([...first].map(([role, name]) => [name, role]))
}

/** Position of a role in a folder list. */
export function roleRank(role: FolderRole): number {
  return RULES.findIndex((r) => r.role === role)
}

export type FolderGlyph =
  | { kind: 'icon'; name: IconName }
  | { kind: 'emoji'; value: string }

/** The icon of a folder: the user's pick for it, then its role, then the
 *  user's keyword rules. */
export function folderGlyph(
  folderName: string,
  role: FolderRole | undefined,
  account?: {
    folder_icons?: { keyword: string; icon: string }[]
    folder_icon_overrides?: Record<string, string>
  },
): FolderGlyph {
  const picked = account?.folder_icon_overrides?.[folderName]
  if (picked) return { kind: 'emoji', value: picked }
  const rule = RULES.find((r) => r.role === role)
  if (rule) return { kind: 'icon', name: rule.icon }
  const name = folderName.toLowerCase()
  // Mail apps of phones keep notes in a folder; it has no attribute.
  if (/(^|\/)notes$/.test(name)) return { kind: 'icon', name: 'notes' }
  const match = account?.folder_icons?.find(({ keyword }) => {
    const wanted = keyword.trim().toLowerCase()
    return wanted && name.includes(wanted)
  })
  return match ? { kind: 'emoji', value: match.icon } : { kind: 'icon', name: 'files' }
}
