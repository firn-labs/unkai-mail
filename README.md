<div align="center">

<img src="https://raw.githubusercontent.com/firn-labs/unkai-mail/main/logos/unkai-logo/png/storm/unkai-256.png" alt="Unkai Mail" width="160" />

# Unkai Mail

**A modern, native desktop mail client built on deep Nextcloud integration.**

[![License: GPL-3.0](https://img.shields.io/badge/License-GPL--3.0-blue.svg)](LICENSE)
[![Built with Rust](https://img.shields.io/badge/Built%20with-Rust-orange.svg)](https://www.rust-lang.org/)
[![Built with Tauri 2](https://img.shields.io/badge/Built%20with-Tauri%202-24c8db.svg)](https://tauri.app)
[![Built with Svelte 5](https://img.shields.io/badge/Built%20with-Svelte%205-ff3e00.svg)](https://svelte.dev)

</div>

> ⚠️ **Project status — early releases.** Mail (IMAP / SMTP / JMAP)
> works end-to-end with an encrypted local cache, end-to-end mail
> encryption (OpenPGP + S/MIME), multi-profile support, and a deep
> Nextcloud integration (Talk, Files, Calendar, Contacts, Notes, Tasks).
> Signed installers for Windows, macOS, and Linux ship on the
> [Releases page](https://github.com/firn-labs/unkai-mail/releases), and
> a built-in updater keeps installs current — but expect rough edges;
> it's not yet hardened for daily-driver use. See the
> [Roadmap](#roadmap) and the
> [issue tracker](https://github.com/firn-labs/unkai-mail/issues).
> We are searching for developers that like the vision of the app and
> want to contribute to its future to make it bigger and better.

---

## What it is

Unkai is a desktop mail client for people who already live in Nextcloud.
It speaks IMAP, SMTP, and JMAP for the mail itself, but pulls Talk rooms,
Files, Contacts, and Calendar straight into the inbox so the rest of your
collaboration stack isn't one tab away. Native, fast, encrypted at rest,
and designed to feel like one app rather than five.

<!--
  SCREENSHOT: hero
  Three-pane main window in dark mode. Left rail with the active-account
  avatar + folder tree, middle column with the message list (a few
  unread rows visible), right pane with an open message showing the
  styled HTML body, an attachment chip strip, and the action toolbar.
  Roughly 1600×1000, PNG, hosted in `docs/screenshots/`.
-->
<p align="center">
  <img src="docs/screenshots/hero.png" alt="Unkai Mail three-pane inbox" width="800" />
</p>

---

## Features

### 📬 Mail that gets out of your way

Real protocols, real native rendering. The compose window is a full
rich-text editor (lists, tables, images, signatures, @-mentions). The
reading pane sandboxes HTML mail through DOMPurify, blocks remote images
by default with per-sender trust, and renders attachments inline where
it makes sense. Move messages between folders, and an offline outbox
queues sends when you're disconnected with per-message retry (including
re-prompting for encryption passphrases).

<!--
  SCREENSHOT: compose
  Compose window with rich-text editor open, a styled meeting invite
  card visible in the body (the one inviteHtml.ts produces), the To/Cc
  fields populated, and the toolbar showing the Insert tab. Roughly
  1200×900.
-->
<p align="center">
  <img src="docs/screenshots/compose.png" alt="Unkai Mail compose" width="800" />
  <br />
  <em>Rich-text compose with a styled meeting-invite card in the body</em>
</p>

### 📦 Bring your old mail with you

Import Outlook data files (`.pst` and `.ost`) from *Settings → Imports &
Archives*. You choose the folders and where everything goes:

- **Mail** — into a local archive that sits next to your accounts, or
  into one of your IMAP accounts. Archives are encrypted like the mail
  cache and stay on your computer.
- **Contacts** — into an address book.
- **Events** — into a calendar.
- **Tasks and notes** — into Nextcloud Tasks and Notes.

The import runs in the background and continues after a restart. Unkai
only reads your file and never changes it. An `.ost` file contains only
what Outlook had downloaded to that computer.

### 👥 Profiles

Fully separate mail universes — Work, Private, a shared mailbox — each
with its own accounts, encrypted cache, settings, and window. Switch in
place from the rail switcher (with an animated transition), or open a
profile in its own window and run them side by side. Each profile
window carries the profile's emoji/icon in its title and window icon so
you can tell them apart at a glance.

**Platform notes on the per-profile window icon:**

- **Windows** groups taskbar buttons by AppUserModelID, and a grouped
  button's icon comes from that ID's registered shortcut or icon cache
  rather than the live window. So once you have more than one profile,
  every profile window — the startup profile's included — gets its own
  per-profile ID and forms its own taskbar group with the profile's
  badged icon. A pinned Unkai icon then acts as a launcher (clicking it
  raises the running app) instead of merging with a window's button;
  with a single profile, Unkai keeps the app's ID and classic pin
  behaviour. Alt-Tab always shows each window's badged icon.
- **macOS** has one Dock icon per app — the per-window icon shows in
  Mission Control and window switchers, and the window title always
  carries the profile.
- **Linux** behaviour depends on the desktop shell; the window icon and
  title are honoured by the common Alt-Tab and dock implementations.

### ☁️ Nextcloud, all the way down

- **Talk** — create a meeting room from a thread, attach the join link
  to the outbound mail, defer participant invites until you actually
  hit Send.

<p align="center">
  <img src="docs/screenshots/talk-room.gif" alt="Creating a Nextcloud Talk room from a thread" width="800" />
  <br />
  <em>Create a Talk room from a separate UI and send a link via mail</em>
</p>

- **Files** — attach files straight from your Nextcloud, share via
  password-protected public links, save inbound attachments back into
  any Nextcloud folder.
- **Contacts** (CardDAV) — full sync with Nextcloud Contacts and any
  other CardDAV server. @-mentions in compose autocomplete from your
  addressbook; mailing lists unify Contact Groups, manual `KIND:group`
  vCards, and Nextcloud Teams / Circles.
- **Calendar** (CalDAV) — RSVP to meeting invites inline. The "Respond
  with meeting" action drops a styled invite card into your reply with
  the time, location, notes, and an optional Talk room. Event reminders
  fire as native notifications with snooze.

<!--
  GIF: nextcloud-talk
  Animated capture of the "Respond with meeting" flow: open a thread →
  click Respond with meeting → fill the EventEditor (auto-create Talk
  room toggled) → save → Compose opens pre-filled with the invite card
  pasted into the body. ~10 s, 800×600 webp/gif.
-->
<p align="center">
  <img src="docs/screenshots/nextcloud-talk.gif" alt="Unkai Mail respond with meeting" width="800" />
  <br />
  <em>"Respond with meeting" pastes a styled invite card into your reply</em>
</p>

- **Tasks** (CalDAV `VTODO`) — full sync with the Nextcloud Tasks app.
  Multiple task lists, per-list visibility toggles, due/reminder dates
  with a time picker, and done/not-done toggling from the editor.
- **Notes** — full sync with the Nextcloud Notes app. Real markdown
  end-to-end (no HTML serializer in the middle) with a side-by-side
  preview pane. Two cross-feature autocomplete triggers live in the
  editor:
  - Type **`@`** followed by a name — a popup opens with matching
    contacts from your address book. Pick one and a clickable
    contact reference (`[Name](mailto:address)`) is inserted at the
    cursor.
  - Type **`/mail`** *then a space* — a popup opens that searches
    your cached mail (cross-folder) as you type, with a server-side
    fallback for the active account's inbox. Pick a message and a
    clickable mail reference (`[Subject](mail://account/folder/uid)`)
    is inserted.
  Mail references opened from a note pop out into a standalone
  reader window by default so the editor stays put; flip **"Open
  mails in mail view"** in Settings → General if you'd rather the
  main view jump to the message instead.

<p align="center">
  <img src="docs/screenshots/mail-note.gif" alt="Inserting a mail reference into a Nextcloud note" width="800" />
  <br />
  <em>Create a note out of a mail you sent or received</em>
</p>

### 🔐 End-to-end mail encryption

Both **OpenPGP** (RFC 3156 PGP/MIME) and **S/MIME** (RFC 8551, X.509 /
CMS) are wired end-to-end — send, receive, decrypt, and signature
verification across IMAP, SMTP, and JMAP:

- **Send** — encrypt and/or sign from Compose. When an account has both
  stacks configured, a `PGP | S/MIME` switch appears; single-stack
  accounts keep a plain Encrypt / Sign toggle. BCC recipients get
  per-recipient envelopes so the recipient set never leaks.
- **Receive** — inbound encrypted mail decrypts inline (with an offline
  ciphertext cache), and signatures verify against a TOFU
  fingerprint store *and* the Mozilla CA root set. A tri-tone chip shows
  green (trusted), amber (valid but untrusted issuer / expired), or red
  (tampered).
- **Keys & certs** — import your own key (`.p12` for S/MIME) into the OS
  keychain with an optional "unlock automatically" toggle. Recipient
  public keys and certs auto-import from Nextcloud Contacts vCards
  (`KEY:` property) or paste-in per contact.

### 🔒 Security-first by default

- TLS everywhere, with a per-account "trust this self-signed cert"
  flow that captures the full chain so renewals stay invisible.
- All secrets (mail / Nextcloud passwords, PGP & S/MIME private keys and
  passphrases) live in the OS keychain (Credential Manager / macOS
  Keychain / Secret Service) — never on disk. In-memory secret buffers
  are zeroized after use.
- The local mail cache is encrypted at rest with **SQLCipher** (AES-256).
  The master key lives in the same OS keychain, optionally protected
  by FIDO2 PRF for hardware-backed unlock.
- Unsafe-link protection: links in mail bodies are checked against the
  [URLhaus](https://urlhaus.abuse.ch) malware-URL feed. Flagged links
  get a red "Unsafe" pill and a confirm gate before anything opens.
  The feed snapshot refreshes hourly and lookups happen locally — no
  per-click phoning home. abuse.ch requires a free personal
  [Auth-Key](https://auth.abuse.ch/) for the download: enter yours under
  **Settings → E-Mail**. It is stored in the OS keychain and shared by all
  profiles on the computer. Without a list from the last 48 hours, links
  show as "not checked" instead of safe.
- Signed in-app updates: release bundles are minisign-signed, and the
  built-in updater verifies the signature before installing. Check
  manually from Settings or let it poll in the background.

### 🎨 Themable, accessible, fast

- 22 stock themes plus custom CSS imports via the
  [Skeleton](https://www.skeleton.dev) Theme Generator.
- Light / Dark / Follow-OS toggle on top of any theme.
- Native performance. Tauri shell wrapping a Rust core — not a packaged
  Electron app.

<!--
  SCREENSHOT: theming
  Settings → Design panel with the theme picker grid visible (showing
  several stock themes including Cerberus and a custom imported one
  with the small "custom" tag), and the App-icon picker below it.
-->
<div align="center">
  <table>
    <tr>
      <td align="center" width="50%">
        <img src="docs/screenshots/theming.png" alt="Unkai Mail theme picker" width="400" />
        <br />
        <em>22 stock themes plus custom CSS imports</em>
      </td>
      <td align="center" width="50%">
        <img src="docs/screenshots/theming-icon.png" alt="Unkai Mail app-icon picker" width="400" />
        <br />
        <em>Swap the app icon to match your desktop</em>
      </td>
    </tr>
  </table>
</div>

### 🤖 Bring your own AI — optional, off by default

Unkai never ships or calls an LLM. Instead it can host a local,
token-protected **MCP server** so an AI agent *you* choose (Claude,
or any MCP-capable client) can search your mail, check your calendar,
or draft replies — under per-tool permissions you control. Reads are
on by default once enabled; anything that writes is an explicit
opt-in, and **there is no send tool**: agents can only leave drafts
for you to review. See **[docs/mcp.md](docs/mcp.md)** for setup and
the security model.

### 🔍 Search that scales

Local FTS5 index over the encrypted mail cache for instant searches with
operator-prefixed syntax (`from:alice subject:invoice has:attachment`).
"Search server too" falls back to IMAP `UID SEARCH` for archives that
haven't been opened on this machine yet, with infinite scroll over the
results.

<!--
  SCREENSHOT: search
  Search bar with a query like `from:alice subject:invoice` and the
  results panel showing several hits with `<mark>`-highlighted
  snippets. Capture the empty-state too (the prominent "Search server
  too" CTA).
-->
<p align="center">
  <img src="docs/screenshots/search.gif" alt="Unkai Mail searchbar" width="800" />
  <br />
  <em>Operator-prefixed search over the local FTS5 index, with server fallback</em>
</p>

---

## Tech stack

| Layer | Choice |
|---|---|
| Core logic & protocols | Rust (workspace of focused crates) |
| Desktop shell | [Tauri 2](https://tauri.app) — Rust backend + native webview |
| Frontend | Svelte 5 + TypeScript + Vite |
| UI components | [Skeleton UI v3](https://www.skeleton.dev) on Tailwind |
| Editor | [Tiptap](https://tiptap.dev) (ProseMirror) |
| At-rest encryption | SQLCipher (AES-256) with vendored OpenSSL |
| E2E mail encryption | OpenPGP via [rPGP](https://github.com/rpgp/rpgp) + S/MIME (X.509 / CMS) via OpenSSL |
| Localization | [Paraglide JS](https://inlang.com/m/gerre34r) (English + German) |
| Platforms | Windows, macOS, Linux |

### Project structure

```
unkai-mail/
├── Cargo.toml              # Rust workspace root
├── crates/
│   ├── unkai-core/        # Shared types, models, error handling
│   ├── unkai-imap/        # IMAP mail retrieval
│   ├── unkai-smtp/        # SMTP mail sending
│   ├── unkai-jmap/        # JMAP modern mail access
│   ├── unkai-backend/     # One mail interface over IMAP, JMAP and archives
│   ├── unkai-archive/     # Readers for .pst and .ost files
│   ├── unkai-crypto/      # OpenPGP + S/MIME sign/verify/encrypt/decrypt
│   ├── unkai-dav/         # Shared by CalDAV, CardDAV and WebDAV
│   ├── unkai-caldav/      # CalDAV calendar + tasks sync
│   ├── unkai-carddav/     # CardDAV contact sync
│   ├── unkai-discovery/   # Mozilla autoconfig + DNS SRV discovery
│   ├── unkai-nextcloud/   # Nextcloud OCS API (Talk, Files, …)
│   ├── unkai-mcp/         # Local MCP server for BYO AI agents
│   ├── unkai-store/       # Local cache + encrypted SQLite + keychain
│   └── unkai-commands/    # Application layer behind the Tauri commands
├── vendor/outlook-pst/     # Patched copy of Microsoft's PST parser
├── src-tauri/              # Tauri shell (entry point + capabilities)
└── ui/                     # Svelte 5 + TypeScript + Vite
    └── src/lib/            # Components
```

Each protocol is its own crate so it's testable and swappable. The Tauri
layer is deliberately thin — it exposes commands; all logic lives in the
Rust core.

---

## Install

**Full guide with every platform and package manager: [docs/INSTALL.md](docs/INSTALL.md).**

- **Windows** — `Unkai-Mail_x.y.z_x64-setup.exe` (NSIS) or the `.msi`
  from the [latest release](https://github.com/firn-labs/unkai-mail/releases/latest)
- **macOS** (Apple Silicon) — `Unkai-Mail_x.y.z_aarch64.dmg`
- **Linux, via your package manager** (signed repositories on
  [firn-labs.github.io/packages/unkai](https://firn-labs.github.io/packages/unkai/)):

  | Distro family | Package |
  |---|---|
  | Arch, CachyOS, Manjaro, EndeavourOS | `pacman -Syu unkai-mail-bin` after adding the `[unkai-mail]` repo |
  | Debian, Ubuntu, Mint, Pop!_OS | `apt install unkai-mail` after adding the apt source |
  | Fedora, RHEL, Alma, Rocky, openSUSE | `dnf install unkai-mail` / `zypper install unkai-mail` after adding the `.repo` |
  | Any distro, Flatpak | `flatpak install` from the Firn Labs repository (from the first release after v0.6.0) |

- **Linux, single file** — `.deb`, `.rpm`, `.flatpak` or `.AppImage` from the release page.

Once installed, the app keeps itself current on Windows, macOS and the
AppImage: the built-in updater checks the Releases feed, verifies each
bundle's minisign signature against the key baked into the app, and
applies updates on restart. Package-manager installs are updated by the
package manager instead; the app only tells you a new version exists.
The installers aren't OS code-signed yet
([#558](https://github.com/firn-labs/unkai-mail/issues/558)), so
Windows SmartScreen / macOS Gatekeeper will show a publisher warning on
first launch.

---

## Building from source

### Prerequisites

- **Rust** (stable, edition 2024) — install via [rustup](https://rustup.rs)
- **Node.js** 20+ and npm
- **Tauri system dependencies** — see the
  [Tauri prerequisites guide](https://v2.tauri.app/start/prerequisites/)
  for your OS (WebView2 on Windows, WebKitGTK on Linux, etc.)
- **`cargo tauri` CLI** — `cargo install tauri-cli`
- **Windows only: Strawberry Perl** — SQLCipher's vendored OpenSSL build
  needs a full Perl install:
  ```powershell
  winget install StrawberryPerl.StrawberryPerl
  ```
  Then make sure Strawberry Perl is on `PATH` before Git's Perl. End
  users don't need Perl; OpenSSL is statically linked into the shipped
  binary.

### Run in dev mode

```bash
cd ui && npm install && cd ..
cargo tauri dev
```

On first launch you'll see the account setup wizard. Enter IMAP / SMTP
server details and password (stored in your OS keychain, not on disk).
Connect Nextcloud separately from Settings — Unkai opens a browser-based
login that returns a revocable app password.

<!--
  GIF: account-setup
  ~8 s capture of the AccountSetup wizard: email field with auto-discovery
  hint after blur, then advancing through the IMAP/SMTP steps to a
  successful "test connection" green tick.
-->
<p align="center">
  <em>🎬 Animated demo placeholder — first-launch account setup wizard</em>
</p>

### Build a release

```bash
cargo tauri build
```

Installer / bundle for your platform lands in
`src-tauri/target/release/bundle/`.

### Tests & lint

```bash
cargo test --workspace        # All Rust tests
cargo clippy --workspace      # Lint
cd ui && npm run check        # Svelte / TypeScript type-check
```

---

## Nextcloud connection

Nextcloud is independent of mail accounts — one server can back any
number of IMAP/SMTP identities. From Settings → Nextcloud, enter your
server URL and click *Connect*:

1. Unkai opens your system browser at the Nextcloud login page.
2. You authorise Unkai there. Any IdP / SSO in front of Nextcloud
   (Keycloak, Authelia, Entra ID, …) works because the login happens
   in the browser, not inside Unkai. Accounts from LDAP / Active
   Directory work too, also when the login name differs from the
   Nextcloud user ID.
3. Nextcloud generates a **revocable app password** and hands it back;
   Unkai stores it in the OS keychain. You can revoke Unkai at any
   time from Nextcloud → Personal → Security without changing your
   real password.

Once connected, Unkai probes `/ocs/v2.php/cloud/capabilities` and
shows which Nextcloud apps are available (Talk, Files, Calendar,
Contacts, Office, Notes).

<!--
  SCREENSHOT: nextcloud-settings
  Settings → Nextcloud panel with one connected account showing the
  capability chips (Talk / Files / Calendar / Contacts / Office) and
  the "Trust server cert" button.
-->
<p align="center">
  <em>📸 Screenshot placeholder — Nextcloud connection panel</em>
</p>

---

## Theming

Unkai uses [Skeleton UI](https://www.skeleton.dev) for theming. You can
pick any of Skeleton's 22 stock themes from *Settings → Design* plus a
Light / Dark / Follow-OS toggle. Custom CSS themes from Skeleton's
[Theme Generator](https://themes.skeleton.dev) (or any third-party
Skeleton-shaped CSS file) can be imported via *+ Import theme…*.

App-icon styles (Storm, Dawn, Mint, Sky, Twilight, monochrome black /
white, plus the v2 Copper / Forest / Midnight / Ocean / Rose / Slate /
Sunset set) live in the same panel — pick once, the tray, window
titlebar, and Windows taskbar entry update immediately.

---

## Architecture principles

- **Separation of concerns** — Rust core handles all protocol /
  business logic; the UI is a thin presentation layer.
- **Offline-first** — encrypted local cache so the client works without
  constant connectivity.
- **Security-first** — TLS everywhere, OS-keychain credentials, no
  plaintext secrets on disk.
- **Modular design** — every protocol is its own crate.
- **Stay responsive** — heavy work goes on async background tasks,
  never on the UI thread.

---

## Roadmap

Tracked in [GitHub Issues](https://github.com/firn-labs/unkai-mail/issues).

**Done**
- IMAP: connect, list folders, fetch envelopes + full messages
- SMTP: send messages with rich-text + attachments
- JMAP: modern mail access (fetch, raw blob, encryption sniff)
- Move messages between folders + offline outbox with per-message retry
- End-to-end mail encryption — **OpenPGP** and **S/MIME**: encrypt, sign,
  decrypt, signature verification (TOFU + CA-chain trust), per-recipient
  BCC envelopes, recipient key/cert auto-import from vCards
- Encrypted local cache via SQLCipher, OS-keychain secrets, FIDO2 unlock
- Account setup wizard with IMAP/SMTP probe + autodiscovery
- Nextcloud: browser-based login (Login Flow v2) + capability detection
- Nextcloud Files: attach, share with password, embedded Office viewer
- Nextcloud Talk: room creation from compose, auto-attach join link
- Nextcloud Notes: markdown sync with `@`-contact and `/mail` autocomplete
- Nextcloud Tasks: multi-list `VTODO` sync, due/reminder dates, done toggle
- CalDAV: full calendar view, event creation, iMIP RSVP, reminders + snooze
- CardDAV: contact view, mailing lists, @-mentions in compose
- HTML body renderer with per-sender remote-image trust
- Full-text search over the encrypted cache (operator syntax + filters)
- Infinite scroll for older mails / search results
- System tray + desktop notifications
- Localization (English + German) via Paraglide
- Skeleton theme picker + custom theme import
- App-icon picker (14 styles) with hot-swap
- Local MCP server for BYO AI agents ([#419](https://github.com/firn-labs/unkai-mail/issues/419),
  [docs/mcp.md](docs/mcp.md)) — per-tool permissions, no send tool
- Profiles — fully separate mail universes with per-profile encrypted
  caches, settings, and windows ([#530](https://github.com/firn-labs/unkai-mail/issues/530))
- Unsafe-link checking against the URLhaus feed ([#165](https://github.com/firn-labs/unkai-mail/issues/165))
- Signed in-app updater + branded installers ([#229](https://github.com/firn-labs/unkai-mail/issues/229))
- Outlook import (`.pst` / `.ost`) for mail, contacts, events, tasks and
  notes, plus local mail archives ([#658](https://github.com/firn-labs/unkai-mail/issues/658))

**Next up**
- Code signing for installers — remove the OS publisher warnings ([#558](https://github.com/firn-labs/unkai-mail/issues/558))
- RSVP polish — propose a new timeslot ([#283](https://github.com/firn-labs/unkai-mail/issues/283)) /
  additional response options ([#148](https://github.com/firn-labs/unkai-mail/issues/148))

**Later**
- Spam / phishing classification
- Cross-client interop for `@`-mentions and `/`-attachment refs

---

## Contributing

This is a two-person project (Nick and Jannik) in early development, but
issues and pull requests are welcome.

- `main` is stable and always compiles.
- Feature work happens on short-lived branches named
  `feature/<issue-number>-<slug>`, branched from current `main` and
  merged via PR.
- Never push directly to `main`.

`CLAUDE.md` in the repo root captures the working context document used
during AI-assisted development — read it for the full set of conventions.

---

## License

Unkai Mail itself is [GPL-3.0](LICENSE).

- [`SBOM.md`](SBOM.md) — direct-dependency inventory + licence cheat-sheet
  + what each licence forces our distribution model to look like.
- [`License.md`](License.md) — third-party attribution document
  (the legal-notice rollup we ship next to binaries).
