# Unkai Mail

## Vision

A modern, native desktop mail client built in Rust that stands out through deep **Nextcloud integration** — targeting both businesses and end users. The goal is to be more appealing and capable than existing alternatives by combining standard email protocols with modern APIs and tight collaboration features.

## Key Differentiators

- **Nextcloud Talk integration** — create and join Talk rooms directly from the mail client (similar to Teams integration in Outlook)
- **Nextcloud Files integration** — attach, share, and browse files from Nextcloud directly within the client
- **Contact & Calendar sync** — full sync with Nextcloud Contacts and Calendar
- **Modern protocol support** — JMAP and direct API calls alongside traditional protocols

## Tech Stack

- **Language:** Rust (core logic, protocol handling, backend)
- **UI Framework:** Tauri 2 (native desktop app with Rust backend + system webview for UI)
- **Frontend:** Svelte 5 + TypeScript + Vite
- **UI Library:** Skeleton UI v3 (Tailwind CSS-based component library, theme: cerberus)
- **Platform targets:** Windows, macOS, Linux

## Project Structure

```
unkai-mail/
├── Cargo.toml              # Workspace root
├── crates/
│   ├── unkai-core/        # Shared types, models, error handling
│   ├── unkai-imap/        # IMAP mail retrieval
│   ├── unkai-smtp/        # SMTP mail sending
│   ├── unkai-jmap/        # JMAP modern mail access
│   ├── unkai-backend/     # `MailBackend` trait: one interface over IMAP / JMAP (#658)
│   ├── unkai-archive/     # Readers for mail archive files such as .pst and .ost: mail, contacts, events (#658)
│   ├── unkai-dav/         # What CalDAV, CardDAV and WebDAV share: HTTP, discovery, sync, XML (#679)
│   ├── unkai-caldav/      # CalDAV calendar sync
│   ├── unkai-carddav/     # CardDAV contact sync
│   ├── unkai-nextcloud/   # Nextcloud API (Talk, Files, Forms, OCS)
│   ├── unkai-store/       # Local storage, caching, keychain
│   ├── unkai-discovery/   # Account autoconfiguration (SRV, autoconfig)
│   ├── unkai-crypto/      # OpenPGP + S/MIME primitives
│   ├── unkai-mcp/         # Local MCP server (#438)
│   └── unkai-commands/    # Transport-agnostic application layer (#476)
├── vendor/outlook-pst/     # Patched copy of Microsoft's PST parser, see its UNKAI.md
├── src-tauri/              # Tauri desktop shell (command shims + chrome)
└── ui/                     # Frontend (Svelte 5 + TypeScript + Vite)
    ├── src/
    │   ├── lib/            # Svelte components
    │   ├── app.css         # Global styles (Tailwind + Skeleton)
    │   ├── App.svelte      # Root component
    │   └── main.ts         # Entry point
    └── public/             # Static assets
```

## Protocols & Integrations

| Protocol/API | Purpose | Crate |
|---|---|---|
| IMAP | Mail retrieval | `unkai-imap` |
| SMTP | Mail sending | `unkai-smtp` |
| JMAP | Modern mail access (where supported) | `unkai-jmap` |
| CalDAV | Calendar sync (Nextcloud + others) | `unkai-caldav` |
| CardDAV | Contact sync (Nextcloud + others) | `unkai-carddav` |
| Nextcloud OCS/API | Talk rooms, file sharing, Forms, app integrations | `unkai-nextcloud` |

## Architecture Principles

- **Separation of concerns** — Rust core library handles all protocol/business logic; UI layer is a thin presentation layer
- **One archive reader interface (#658)** — files with mail in them go through `unkai_archive::open(path)`, which detects the format and returns a `Box<dyn ArchiveReader>`. Every reader hands out standard RFC 822 bytes plus flags, vCards and iCalendar objects, so storage, views and imports never know the format. A new format adds an `ArchiveFormat` variant and a module. Readers block and are not `Send`: use one inside a single `spawn_blocking`. One unreadable item is an `Err` for that item only, never the end of the import. The file can be made to crash us, and `catch_unwind` doesn't catch a full stack or memory: every tree in the vendored parser must go down a level with each step, refuse blocks it has already seen, and never reserve memory for a size the file only claims. Never open the user's file for writing (the vendored parser's `open` / `open_store` do, use `read_from`).
- **One mail backend interface (#658)** — commands never ask which protocol an account speaks. They call `BackendKind::of(&account).require(Operation::…)` before touching the cache, then `unkai_backend::connect(&account)` for a `Box<dyn MailBackend>`. `BackendKind::supports` is the single capability table. A new mail source implements `MailBackend` and adds a `BackendKind`; never add a protocol `if` to a command. Sending is the one exception, see below. Optimistic actions build the `Connector` *before* hiding rows, so a missing password leaves the cache untouched. `logout()` returns the connection to a pool (`unkai-backend/src/pool.rs`) instead of closing it, so always call it; a connection whose last command failed is closed. IMAP methods must therefore SELECT / EXAMINE their folder themselves and never rely on a fresh session.
- **One way to build a mail** — `unkai_smtp::prepare` turns an `OutgoingEmail` into the finished, signed or encrypted bytes, and SMTP and JMAP only deliver them (`run_send_pipeline` in `compose.rs`). `Protection::of` is the only place that reads the encryption mode, and an unknown mode is an error, never a plain mail. The Sent copy of an encrypted mail is encrypted too. So is the draft of a mail that will be encrypted, to the own key and without a passphrase (`unkai_backend::drafts::build`, also for the MCP server); without a key saving fails, never plain text. Whatever opens a mail in Compose again must pass its `protection` on, or it goes out unencrypted. Bcc recipients appear only in the Sent copy and in drafts (`build_draft`). Never write headers by hand: a subject or name from a received mail can contain line breaks, so all headers go through lettre. The Message-ID is fixed when the mail is queued, so a retry sends the same mail. The outbox row remembers who already got a copy (`deliver`), as encrypted Bcc copies go out one by one. After the servers accepted it, nothing may return an error, or the outbox sends it again.
- **One unread count (#740)** — `folders.unread_count` in the cache is behind every number: the folder, the account, "All inboxes", the tray and the taskbar. A poll sets it from the server's own list of unread messages (`Cache::set_unread`), never by adding what looks new. Changes made here adjust it together with the message (`change_unread`), and whoever may have changed a count calls `refresh_unread_badge`. `folder_counts_loop` refreshes the folders nobody opens (#742), counts only.
- **One search syntax (#699)** — `unkai_core::search::MailQuery` is the only parser for what the user types. The local index (`cache/search.rs`), IMAP and JMAP (`search.rs` in their crates) only translate it, so a new operator is added there and in all three. A server search covers the same folders as the local one (#707): commands go through `search_folders` in `unkai-backend`, which searches folder by folder, remembers a position (UID) in each and merges the hits by date.
- **A JMAP account needs only its JMAP server (#734)** — it sends mail and read receipts through it too, so IMAP and SMTP hosts can be empty and the secret can be an API token that nothing else accepts. Never open an SMTP connection without asking `BackendKind` first (`Mailer`, `send_receipt`). Whether the secret is a password or a token is found out when signing in (`Login` in `unkai-jmap`) and remembered in `jmap_token_logins`, so there is no setting for it. `JmapServerFields.svelte` is the only place that asks for the server. A server named by DNS outside of the mail domain needs the user's yes, and a redirect to another host never gets the password.
- **An unchanged JMAP mailbox isn't listed again** — `list_all_uids` compares the server's `queryState` and the number of messages with the last full listing (`jmap_listings`). Only a full listing may store that state.
- **A UID must still mean the same message** — before a change by UID, `ImapClient` compares the folder's `UIDVALIDITY` with the cached one and refuses if it differs. A JMAP message can be in several folders: `delete_emails` only destroys it if this is the last one, and refuses if it was moved away meanwhile. A message that leaves a JMAP folder loses its UID there, so that it shows up again if it comes back. Never send a plain `EXPUNGE`, which also deletes what other programs marked; use `expunge_uids`. JMAP has no UIDs, so the cache gives every message a lasting one (`cache/jmap_ids.rs`, table `jmap_emails`), and `JmapBackend` translates. Assign them oldest first, or old mail counts as new. A failed listing is an error, never an empty folder. Every connection needs a time limit.
- **Mail archives are a separate database each (#658)** — an imported file (`unkai-archive` reads it, `commands/archives.rs` copies it) becomes `profiles/<id>/archives/<uuid>.db` with the normal cache schema, plus the full raw mail. Its account ID starts with `archive-` and never appears in the main cache, so polling, badges and unified views can't pick it up. A Tauri shim that takes an `account_id` and reads mail must pass `h.ctx.cache_for(&account_id)?` instead of `h.ctx.cache`. Mail and folders can be moved, renamed and deleted inside the archive: `ArchiveBackend` does the database work there, where IMAP would ask the server. Deleting is always permanent. What an archive can't do (send, reminders, receipts) is refused through `BackendKind::Archive`; the UI hides it with `isArchive(accountId)` from `lib/archives.ts`. `(account_id, folder, uid)` is repeated in several tables, so only change a message's place through `cache/folder_changes.rs`. A new file format implements `ArchiveReader` and adds an `ArchiveFormat`; wizard and import stay as they are.
- **Importing into an account (#658)** — an import always fills an archive first and uploads from there (`commands/mail_upload.rs`), even if the user wants no archive; then it is deleted at the end. The archive gives the upload the right order: servers number mail as it arrives and the mail list pages by those numbers, so the oldest has to go first. The upload skips Message-IDs the target folder already has, so running an import again continues it. It reconnects on its own, and it never ends in an error: `UploadReport` says how far it got. Pass the original date to `append_message`, and check `ImportJobs::is_imported` before announcing new mail, or every old message becomes a notification. The accounts on offer come from `list_import_accounts`, which asks `BackendKind::supports`.
- **Importing contacts, events, tasks and notes (#658)** — `unkai-archive/src/outlook/` converts Outlook items through the `Item` trait, which any Outlook format can implement. An item only counts in a folder of its own kind, so deleted contacts don't come back. Everything but mail waits in the table `import_items` of the import's archive until `commands/dav_upload.rs` has written it, which is also how an interrupted import goes on. Every import, also of `.vcf` and `.ics` files, writes through `ContactWriter` / `EventWriter` / `TaskWriter` / `NoteWriter`: they decide what a duplicate is, and the first two know local sources. Another kind of item needs a writer and a `Section`. Notes have no ID of their own, so equal text means duplicate. Never give `EventWriter` events with attendees, or the server sends invitations.
- **Recurring events keep their time zone (#658)** — always expand with `unkai_caldav::expand_events` and pass the time zones from `ExpansionInput`. A rule applied to UTC times is an hour off after a clock change, and changed occurrences no longer match. `build_ics_series` writes a whole series with its exceptions and `VTIMEZONE`.
- **A change to a series has a scope (#698)** — `SeriesScope` says whether it applies to this occurrence, this and following, or all; `unkai-caldav/src/edit/series.rs` does it inside the server's text. An occurrence without a row of its own has the ID `{master}::occ::{epoch}`, which `get_event_server_handle` understands. `EXDATE`, `RDATE`, `RECURRENCE-ID` and `UNTIL` move with the series, or deleted occurrences come back; a rule that can't express the new day is refused. "This and following" makes two objects: `change_series_of` writes the new one first, so a failure never loses events.
- **Imports run in the background (#658)** — `start_mail_import` returns at once and the job lives in the profile's `ImportJobs`, not in a window. One import runs at a time, the others wait. The UI re-reads `list_mail_imports` on `mail-imports-changed` (`mailImportsStore`); never keep import state in a component. Every import has its archive database from the start and keeps its state there (`SavedImport`, table `import_state`), so it goes on after a restart: half-read files are read again, uploads continue after the last message (`resume_imports_on_launch`, which waits for a locked profile). An archive with such a state refuses moving mail, renaming folders and being removed, because the upload goes through it folder by folder. Dismissing the import clears the state. Quitting needs no special care.
- **Login name and user ID are different things (#679)** — Nextcloud's `username` only signs in (app passwords are tied to it); URLs contain `user_id`, which is a UUID with LDAP. Never format `/remote.php/dav/…` for the own user by hand: use `carddav_home_url()`, `caldav_home_url()` or `nextcloud_dav_url(root)` on `NextcloudAccount`, and load the account with `support::load_dav_account`, which looks up a missing ID (`unkai_backend::nextcloud`, also for the MCP server).
- **One DAV layer (#679)** — `unkai-dav` holds everything CalDAV and CardDAV have in common; `DavService` is the only place that knows how they differ on the wire. `unkai-caldav` and `unkai-carddav` only turn bodies into events, tasks and contacts. Never copy a request, sync or XML helper into one of them: a fix has to reach all. Multistatus answers are read with `xml::read_multistatus`, which refuses anything incomplete. After a sync call `SyncDelta::add_missing` before applying the delta, or what the server deleted stays in the cache. A write that ends in `EtagMismatch` means the object changed on the server: refresh, merge with `unkai_core::merge`, and try once more, as `contacts::edit_contact_of` does. Events, tasks and contacts are never rebuilt from our model, which knows only a part of them: `edit_event` (through `unkai_backend::calendar::change_event_of`), `edit_task` and `unkai_carddav::edit_vcard` change what the user changed inside the server's text. `build_ics`, `build_vtodo_ics` and `build_vcard` are for new objects only. A contact property that can be there several times implements `Entry` (`entry.rs`), which reading, writing and editing share. `crates/unkai-commands/tests/ldap_account.rs` runs them against a mock Nextcloud with LDAP in a subfolder. `tests/dav_sync.rs` next to it covers forgotten sync tokens and conflicts.
- **One reader for iCalendar and vCard lines** — `unkai_core::content_line` folds, escapes and splits, for calendars, tasks, free/busy and contacts. Never split such a line by hand. It leaves out what makes no sense instead of failing, so one bad line doesn't hide a whole calendar. Time zone names go through `unkai_caldav::time_zone::find`, which also knows the Windows names. A repeat rule comes from strangers and can be endless: `expand.rs` limits the steps and the results.
- **A signature counts only for the sender** — a valid signature made by someone else's key is `signer-mismatch`, not verified, and one by a revoked key isn't either. Compare addresses with `unkai_core::address`. Keys from contacts are read with `ContactKey::from_vcard` and count only for the addresses of that contact. The real `From` is always shown, also if the encrypted part has another one. Ask `showsRemoteContent` before loading remote content: in an encrypted mail it could send the text to an attacker, also if the signature is valid, because the quote in an honest answer can be from the attacker.
- **Don't repeat what a server refused (#683)** — a request that only finds out whether something is possible (the write check of a calendar, syncing a collection, a group's members) goes through `unkai-backend/src/server_answers.rs`: `known(…)` first, then `remember(…)`. Otherwise every sync fills the server's log with errors and can trigger its brute-force protection. The answers are in the table `server_answers`, count for a day, and are forgotten when the user refreshes by hand (`askAgain` in the `api/` wrappers, only for buttons, never for timers or opening a view). Remember only a real refusal, never a network error. A new kind of question adds a `ServerQuestion`. `crates/unkai-commands/tests/server_refusals.rs` counts the requests.
- **One Nextcloud session** — every signed-in Nextcloud request goes through `unkai_nextcloud::Session` (`session.rs`). It holds the credentials, the trusted certificates and the HTTPS check, and it takes paths instead of URLs, so the app password only reaches the account's own server. `ocs()` reads the OCS envelope. Commands get one from `support::nextcloud_session` and pass it on; make one per task, not per request. Never build a client or send credentials by hand.
- **The app and the MCP server share their logic** — what both need belongs in a crate below them (`unkai-core`, `unkai-nextcloud`, `unkai-backend`), never as a copy in each. `unkai_backend::calendar` reads and changes events, answers invites and looks up who is busy; `dav_write` creates objects. The crypto bridge is there too, because both write drafts. Only the rules for agents are in `unkai-mcp`.
- **An agent acts on what strangers write** — every argument of an MCP tool can come from a mail. A URL that gets a password must be one the server or the cache listed, never the argument itself (`pick_addressbook`). Without "expose decrypted content" nothing may tell what is in an encrypted mail, not even whether a search finds it (`SearchFilters::ignore_encrypted_text`), and a draft that answers one is encrypted to the user's own key or refused (#700). Addresses go through `required_addresses`. Once a write reached the server, a tool may not return an error, or the agent does it again and people get a second invitation.
- **Offline-first** — local caching and sync so the client works without constant connectivity
- **Security-first** — TLS everywhere, credential storage via OS keychain, no plaintext secrets
- **One HTTP client** — every reqwest client starts from `unkai_core::http::client_builder`, which brings the certificate check, the user agent and redirects that stay on HTTPS. Callers only add timeouts. Read answers from strangers with `http::read_body`, which has a size limit. Errors and log lines name a server with `unkai_core::url::server_of`, never with the whole URL: DAV paths contain the user name.
- **One certificate check** — `unkai-core/src/tls.rs` decides for every protocol which servers are trusted, including the certificates the user accepted. Never accept a certificate anywhere else, and never send a password before the check passed. A library that can't take the rustls config (lettre) uses `verify_server_chain` right after the handshake.
- **Modular design** — each protocol as its own crate for testability and reuse
- **Agents read what the user sees** — mail text goes to an MCP client only through `visible_text::body` (`crates/unkai-mcp`), which leaves out hidden HTML, invisible characters and a text part that differs from the HTML. It approximates CSS; a new way to hide text gets a line in its tests. The search index still holds everything, so excerpts are checked against the visible text.
- **Profile-scoped storage (#530/#531)** — profiles are a *filesystem* dimension, never a schema dimension: each profile owns its own `cache.db` (existing schema, zero profile columns/migrations) plus settings files under `profiles/<id>/`, encrypted with its own SQLCipher key (keychain account `master-key:<profile-id>`; the MCP bearer token is likewise keyed `bearer-token:<profile-id>`). **All path construction goes through `unkai_store::paths::ProfilePaths`** — never build `dirs::config_dir()/unkai-mail/...` paths inline; loaders (`app_settings`, `settings_sync`) take the file path as an argument.
- **Machine-scoped storage (#532)** — the one deliberate exception to the profile dimension: `<config_dir>/unkai-mail/shared.db` (`unkai_store::SharedCache`, plaintext SQLite, own append-only migration ladder in `shared_cache.rs`) holds data that is identical for every profile and carries no user content — today exactly the URLhaus feed snapshot (`urlhaus_urls`/`urlhaus_meta`, one hourly download per machine via ONE process-wide `urlhaus_refresh_worker` spawned in `.setup()`, never per profile; the user's own abuse.ch Auth-Key it needs has the same scope: one keychain entry, never profile-suffixed, never in settings JSON or `shared.db`. The key is part of the download URL, so never log that URL or put it in an error. An unlisted link is `safe` only while the snapshot is non-empty and at most 48 h old, otherwise `unknown`. Hosts where anyone can publish, such as code hosting and file sharing, match on the exact URL only: `SHARED_HOSTS` in `link_check.rs`). The scope rule is binary and documented on both structs: `Cache` = profile-scoped (everything account-keyed plus personal account-less tables — `geocode_cache` stays per-profile *on purpose*, queried locations are personal), `SharedCache` = machine-scoped public data. Classify any new account-less table against that rule explicitly. Every `AppContext` carries a clone of the same `SharedCache` (`ctx.shared`) — threaded explicitly, no globals — and deleting a profile must never touch `shared.db`.
- **Cache rules** — a transaction takes the write lock at its start (set in `cache/pool.rs`), so it may read before it writes; keep network requests out of it. Lists of envelopes are read with `read_envelopes`, and each kind of cached object has one write function (`write_event`, `write_contact`, ...) for syncs and single changes. A new table with an `account_id` or `nextcloud_account_id` has to be added to `cache/wipe.rs`, or its rows outlive the account; the tests there fail if it is missing. If the key doesn't open `cache.db`, the file is renamed to `cache.db.unreadable-<time>` and a new one is started: never delete it, unsent mail could be in it. Only a deliberate wipe removes these copies.
- **Secrets and settings files** — the keychain is only used through `Secret` in `unkai-store/src/secret.rs`, which splits values that are too long for Windows (1280 characters). Add a new secret of a mail account to `mail_account_secrets` in `credentials.rs`, so that it goes with the account. Settings files are written with `json_file::save`, which replaces them in one step.
- **A settings bundle never changes the connection of an existing account** — it can lie on a Nextcloud where others can change it, and the password is already in the keychain. `keep_local_connection` in `settings_bundle.rs` lists the fields; a new `Account` field has to be sorted in there.
- **A settings bundle never changes who can read the mail** — for the same reason it can't switch on the MCP server or its tools. `keep_local_access` lists these settings; a new one of that kind has to be added there. Settings that protect the user (link check, remote images) can only get stronger through a bundle, trusted certificates are never taken over, and new trusted senders need the user's yes (`restoreTrustedSenders`).
- **File paths come from Rust dialogs** — a command only reads or writes a path the user picked in a dialog on the Rust side (`src-tauri/src/granted_paths.rs`: `grant` after the dialog, `check` before the access). The webview has no permission to open a file dialog itself, so script from a mail can't name a file. A new import adds a `pick_…` command.
- **Files that can't be read are kept** — an unreadable cache or settings file is renamed with `unkai_store::set_aside` and replaced by an empty one. The user is told once per file (`list_files_set_aside`), and wiping a profile also deletes these copies.
- **An attachment never starts a program** — `viewer_open_attachment` is the only way to open one outside the app. It refuses what `unkai_core::file_name::can_start_program` lists, and marks the file as coming from the internet. Every file name from a mail goes through `safe_file_name`.
- **`FolderRole` (`unkai_core::mail_util`) is the only place that guesses folders** — drafts, sent, trash, junk and archive, by attribute first, then by name. Never compare folder names in a command.
- **Reminders and the outbox have loops of their own** — `reminder_loop` and `outbox_loop` don't depend on the background sync, which the user can switch off. An outbox row is only sent, changed or removed through an `OutboxClaim` (`cache/outbox.rs`), or a mail goes out twice.
- **Settings sync** — change its state only through `update_state`. `notify_settings_changed` is told whether something really changed, so that a mere save doesn't upload.
- **Shims with database, key or file work are `#[tauri::command(async)]`** — a plain synchronous command runs on the main thread and freezes every window. Whatever reads, changes and writes back then needs a lock, as `lock_envelope` in `settings.rs`.
- **Multi-profile runtime (#533)** — one process hosts N profile contexts; every command, loop, and event is profile-scoped, and there are **no process globals** for profile state (`GLOBAL_CACHE` / `active_profile()` are gone — don't reintroduce them). `src-tauri/src/registry.rs` owns the `ProfileRegistry` (window label → profile, profile → `ProfileHandle` bundling the `AppContext`, per-profile `McpServer`, sync plumbing, and background-loop handles; `build_profile_handle` constructs the whole set). **Every `#[tauri::command]` shim that touches profile state takes `window: tauri::Window, reg: State<'_, ProfileRegistry>` and resolves once via `profile_ctx(&window, &reg)?`** — never inline map lookups; pass the body exactly what it needs from the handle (`&h.ctx.cache`, `&h.ctx`, `&h.ctx.profile`, …). Window-label→profile resolution lives only in `src-tauri`; `unkai-commands` never sees a window label. The tray is the one shared surface: one icon, aggregate unread badge across profiles.
- **Profile windows (#535)** — one *primary* window per profile: the static `"main"` window hosts the startup profile, additional profiles live in Rust-created `profile-*` windows (`src-tauri/src/windows.rs` is the only place that creates/finds/raises them — outside `.setup()`'s boot-time handling of the static main window, never `get_webview_window("main")` directly; raise-the-app surfaces go through `windows::show_primary_window`, which targets the most recently focused primary window). Switch-in-place = registry remap of the window's label (labels are immutable) + `App.svelte`'s `switchProfile` state reset; the backend also closes the outgoing profile's popouts so their parent-targeted handoffs can't leak into the new profile's shell. Close-to-tray hides ONLY the static main window; `profile-*` windows destroy on close — a hidden window would keep its label mapped and make its profile undeletable. Closing a profile's last window does NOT shut its context down (background sync + the aggregate tray badge continue; new-mail toasts pause until a window reopens, reminders become plain toasts from Rust); only `delete_profile` (which tears down window-less contexts via `registry::shutdown_profile_context`) and app exit do. Every registry read-modify-write goes through `unkai_store::profiles::update_registry` (serialised — concurrent writers would lose updates). Frontend event listeners are window-targeted (`api/events.ts` listens on the current webview window), backend pushes use `emit_to` per profile label, and popout→main handoffs use `emitAppEventToParent` (broadcast fallback when the parent window is gone) — a bare broadcast fires in every profile's shell, so treat `emitAppEvent` as a last resort. Profile-scoped `localStorage` keys are namespaced `unkai.<profile-id>.<suffix>` via `profileLocalStorage.ts` (all windows share one origin); machine-global keys stay bare.
- **Profile window chrome & external-open routing (#536)** — three "exactly one module" rules from the chunk-5 cleanup, keep them that way:
  - **`src-tauri/src/external_open.rs`** is the single place OS-handed payloads (`mailto:` URLs, `.eml`/`.ics` paths) are captured, buffered, and routed. The routing rule lives in `route_external_open`: most recently focused primary window, else a (re)created startup-profile window. Never add argv scanning, deep-link handling, or pending-payload state to `main.rs` — the cold-start drains (`take_pending_mailto_urls` / `take_pending_files_to_open`) and the targeted `unkai://mailto` / `unkai://open-file` events (frontend twin: `processPendingMailtoUrls` / `processPendingFileOpens` in `App.svelte`, deduped by `ExternalOpens` because the backend always buffers AND emits) are the only delivery paths.
  - **Profile icons render in exactly two places**: `ProfileGlyph.svelte` for DOM surfaces (rail bubble, switcher popover, transition screen — never branch on `icon.kind` in a component) and `profileIcon.ts` for canvas/title work (window-icon compositing + `profileWindowTitle`). The composited PNG goes to the backend via `set_window_identity` (body in `windows.rs`); the frontend rasterizes because the webview can draw colour emoji and Rust can't. On Windows, once >1 profile exists EVERY primary window gets a per-profile AUMID (`com.unkai.mail.profile.<id>`) — the startup profile too, because a grouped taskbar button's icon comes from the AUMID's shortcut/icon-cache, not the live window icon, so a base-AUMID startup window shows the plain logo while its siblings show badges (tried, reverted). A pinned shortcut is then a launcher, not a merged button. Single-profile installs keep base `com.unkai.mail` + classic pin behaviour, and stay unbadged and untitled ("Unkai Mail", plain logo).
  - **`FullscreenState.svelte` is the ONE full-viewport wait screen**: the boot/loading variant (app logo + status line) and the profile-switch transition (from/to glyphs + flow dots) are the same component — no bare "Loading…" divs, ever. `App.svelte`'s `profileTransition` state raises it for the whole switch-in-place sequence and a dismissal `$effect` drops it on the new shell's first frame — never on an animation timer, and immediately when the target profile is locked (the LockScreen must become interactive).

## Frontend ↔ backend IPC: the `api/` layer (#473)

All backend IPC in the frontend goes through the typed layer in [`ui/src/lib/api/`](ui/src/lib/api/) — **never import `@tauri-apps/*` directly in a component.** A vitest guard (`ui/src/lib/api/noDirectIpc.test.ts`) fails the build on violations.

- **Commands**: one typed wrapper per `#[tauri::command]`, grouped into domain modules (`api/mail`, `api/compose`, `api/accounts`, `api/contacts`, `api/calendar`, `api/nextcloud`, `api/talk`, `api/notes`, `api/profiles`, `api/tasks`, `api/crypto`, `api/settings`, `api/system`), all funnelling through `call()` in `api/core.ts`. Components do `import * as api from './api'` and call `api.mail.fetchEnvelopes({ accountId, folder, limit })`. **When you add/rename/change a Rust command, update its wrapper in the matching domain module in the same PR** — that's the point of the layer: the compiler finds every affected call site.
- **Events**: every event name (backend push channels + popout↔main handoffs) is registered in `AppEventPayloads` in `api/events.ts`. Subscribe with `api.onAppEvent('new-mail', handler)` (handler gets the Tauri `Event`, payload under `.payload`), emit with `api.emitAppEvent(...)`. Adding a new event = adding it to the registry first.
- **File contents are `Uint8Array`, never `number[]`.** A command that returns a file answers with `raw(bytes)` (`src-tauri/src/commands/mod.rs`) and its wrapper uses `callForBytes`; as an argument, `call()` turns bytes into base64 and Rust takes them as `unkai_core::bytes::Bytes`. What a popout needs to start goes through `openPopout({ payload })` and `takePopoutPayload()`, which keep it in memory; don't put it into `localStorage`.
- **Platform affordances** (plugin notifications, `convertFileSrc` asset URLs) live in `api/platform.ts` — this file is the canonical list of desktop-only surface.
- **DTO types**: `api/types.ts` holds placeholder `any` aliases for backend DTOs. Tightening them is **lazy**, like the i18n migration: replace an alias with a real interface whenever you touch code that consumes it; don't open a bulk-typing PR.
- **Allowed exceptions** (window plumbing only, enforced by the guard test): `standalone*Window.ts` files may use `@tauri-apps/api/webviewWindow` — in practice only the shared popout helper `standalonePopoutWindow.ts` (#535) still does; the per-kind wrappers and `attachmentOpen.ts` go through it. Standalone components may use `@tauri-apps/api/window` to close themselves; type-only imports from `@tauri-apps/api/event` are fine anywhere. **Never spawn a popout by hand** — `openPopout()` owns the payload stash, the label, the parent-window threading, and the profile registration; a hand-rolled `new WebviewWindow` silently binds the popout to the startup profile.

## Shared frontend building blocks

Each of these replaced several copies that had drifted apart. Use them instead of writing the same thing again.

- **A mail is a `MessageRef`** (`messageRef.ts`: account + folder + UID). UIDs repeat across folders and accounts, so never select, compare or key mails by UID alone, and never fill in the active account for a mail: in the unified inbox and in search the row knows its own. Replies, moves and drafts go out from the mail's account. `mailLink` / `parseMailLink` handle `mail://` links.
- **Folder roles come from `folderRole.ts` / `folderRolesStore`**, never from matching names in a component. The name list is the same as `FolderRole::names` in Rust.
- **Settings are changed with `changeAppSettings(change)`, accounts with `changeAccount(id, change)`.** The backend takes whole objects. Both read the current one first and save in turn, so an older copy on screen can't undo what another window wrote. Never call `updateAppSettings` or `updateAccount` directly.
- **Views of a Nextcloud account use `useNextcloudSource`** for account choice and polling. Take `source.watch()` (or `watchList()` for a whole list) before an `await` and ask it afterwards; call `source.wrote()` after every change on the server.
- **Editors that save by themselves use `OpenDraft` + `autosave`.** They send only changed fields, one save after the other, keep the rest when the user moves on (`mayLeave`), and ask when the item was changed elsewhere. Other changes to the open item (move, star) go through `draft.change()`.
- **Nothing closes before the work is saved.** `autosave` registers the editor in `saveWork.ts`. Rust asks each app window through the `save-work` event before it closes, quits, restarts or updates (`src-tauri/src/farewell.rs`), so end the app with `farewell::quit`, never with `app.exit`. Whatever discards the page itself (switching the profile) asks `mayLeaveAll()`.
- **Pictures kept for later go into a `ThumbCache`** (`thumbCache.ts`). It has a limit and revokes blob URLs, which otherwise keep their data until the window closes.
- **Searches while typing number their requests** and drop every answer but the last. Picking a result or leaving the field ends the search too.
- **Private keys of an account use `PrivateKeySettings`** (import, replace, remove, "Unlock automatically"). Another kind of key only brings its commands, texts and the way to choose it, like `EncryptionSettings` and `SmimeSettings`.
- **Certificates to compare are shown with `CertFingerprints`.** The trust prompt opens only if the error names the certificate (`looksLikeCertError`), so in Rust a failed HTTP request becomes an error through `unkai_core::http::network_error` (#736), never with `{e}`.
- **Address suggestions come from `AddressSearchInput`**, which also holds the consent to ask Nominatim.
- **Files picked in Nextcloud are downloaded with `NextcloudDownloads`** and shown with `DownloadList`. What is selected comes from `selected` and `selectedDirs`, never from the open folder.
- **`initials` and `basename` are in `names.ts`.**
- **`App.svelte` holds the state of the shell, not the logic of a feature.** What Compose starts with for an answer is in `mailAnswers.ts`, a meeting from a mail or `.ics` file in `meetingDraft.ts`, notes and tasks from a mail in `mailToNextcloud.ts`, notifications in `notifications.ts`. They get what they need as arguments and have tests.

## Backend command layer: the `unkai-commands` crate (#476)

The backend twin of the `api/` layer above. Every `#[tauri::command]` body and the background loops live in `crates/unkai-commands` — a crate with **no `tauri` dependency**. `src-tauri/src/commands/` holds only thin `#[tauri::command]` shims (extract managed state → delegate), and the rest of `src-tauri` is the desktop shell: tray, menus, windows, native notifications, deep links, URI-scheme protocols, each in its own module. `main.rs` only puts them together.

- **Domain modules mirror `ui/src/lib/api/` exactly** — `commands::mail` ↔ `api/mail.ts`, `commands::calendar` ↔ `api/calendar.ts`, etc. A command and its typed frontend wrapper always share a name and a domain. **When you add a Rust command: body goes in the matching `unkai-commands` module, a shim goes in the module of the same name in `src-tauri/src/commands/` + `generate_handler![]` in `main.rs`, and the wrapper goes in the matching `api/` module — all in the same PR.**
- **`UiNotifier` (`commands::notify`) is the only channel back to the UI.** The application layer never emits Tauri events; it calls trait methods (`new_mail`, `outbox_updated`, `unread_total_changed`, …) carrying the same payload structs the frontend already deserialises. `src-tauri/src/notifier.rs` (`TauriNotifier`) is the desktop implementation — the one place that knows "notify the user" means "emit a Tauri event / repaint the tray". Adding a push channel = a trait method + a `TauriNotifier` impl + an `api/events.ts` registry entry.
- **`AppContext` (`commands::state`) bundles shared state** (`cache`, `settings`, `reminders`, `ui`) for the background loops and the few commands that notify. Plain-`Cache` commands keep taking `&Cache` — don't thread the context where it isn't needed.
- **Support modules**: `support` (helpers used by 2+ domains), `background` (the startup loops `main.rs` spawns), `state`, `notify`, `geocode`.
- **Keep `unkai-commands` Tauri-free.** Anything that needs an `AppHandle`, a window, or the tray belongs in `src-tauri` (either behind a `UiNotifier` method or in the shell itself). The payoff is that the whole application layer compiles and tests without a Tauri runtime.

## UI Conventions

**The authoritative design-language spec is [`docs/UI_CONVENTIONS.md`](docs/UI_CONVENTIONS.md) — read it before writing or editing any Svelte component.** It carries the hard rules (token-only color, the glass-utility mandate, radius tiers, the three button shapes, icon/emoji/glyph bans, motion and density limits), a grep-able ban list, and the drift ledger of known violations to fix lazily. The sections below remain authoritative for behavioral idioms (menus, anchoring, dismissal, view-shell structure). Where the two disagree on a visual question, `docs/UI_CONVENTIONS.md` wins — notably: **destructive color is now `error-*` tokens, not raw `red-*`** (lazy migration; never add new `red-*`).

### Glass aesthetic (#451)

The app chrome uses a frosted-glass look built on two utilities defined in `ui/src/app.css` — always reach for these instead of hand-rolling translucent backgrounds:

- **`.glass-panel`** — persistent layout chrome: IconRail, Sidebar, view headers/toolbars, integration-view nav columns, the reader action bar. Pair it with the structural border side you need (`border-r`, `border-b`); it supplies the translucent surface-derived background, blur, and border colour itself.
- **`.glass-float`** — floating layers: modal cards, context menus, dropdowns, popovers. Supplies background, blur, 1px border, and shadow — don't re-add `border`/`shadow-*` classes next to it.
- **`.popover-opaque`** — floating layers that render *inside* a glass surface (popovers/menus anchored in the Compose / EventEditor modals or the editor canvas), where stacking a second `backdrop-filter` is banned. Opaque surface fill + 1px border + the same `--glass-shadow`. These two utilities are the only legal float recipes — see `docs/UI_CONVENTIONS.md` rule 2.
- **Radii tiers**: panels/cards/modals `rounded-2xl`; compact anchored menus/dropdowns `rounded-xl`; buttons/inputs/list rows `rounded-lg`; badges/avatars/chips `rounded-full`. `rounded-md` is retired in UI chrome.
- **Hover/selected states** use translucent primary tints (`hover:bg-primary-500/10`, selected rows `bg-primary-500/12` + subtle inset ring), not solid surface fills. Transitions are 150ms ease-out.
- **Performance rules**: `backdrop-filter` lives ONLY in the two glass utilities — never per list row, and never stack two glass layers (a popover that renders *inside* a glass modal stays opaque; see EmojiPicker). All glass colours derive from Skeleton theme variables via `color-mix`, so every stock + user-imported theme keeps working; a `@supports` fallback keeps WebKitGTK (Linux) on full-value opaque surfaces.
- **Text on glass uses the contrast tokens (#453)**, never raw `text-surface-*` greys: `.text-on-glass` for primary text, `.text-on-glass-muted` for labels/placeholders (calibrated ≥4.5:1 against the composited modal chrome across stock themes; muted is the floor — don't go weaker). Skeleton `.input`/`.select` are restyled centrally in `app.css` (translucent fill, ≥3:1 border, primary focus ring) — don't re-add per-field fills or borders. Reading/writing canvases (editor content) sit on the opaque `.glass-writing-surface`, never directly on glass or near-black.
- **The white email card** (`.email-html-body` + quoted-collapse rules in `app.css`) is deliberately exempt — no glass, no radii changes there.

These are project-wide affordances we expect Claude to apply automatically when adding new list rows, sidebar items, or any other repeating element that has actions attached:

- **Left swatch is the visibility / enabled toggle.** When a row can be hidden, muted, suppressed-from-autocomplete, or otherwise disabled without removing it, expose the toggle as a small coloured square on the *left* edge of the row. Filled with the row's accent colour = enabled; outlined (transparent fill, same border colour) = disabled. The row's name text greys out (`text-surface-400 dark:text-surface-500`) when the toggle is off so the row reads as "still here, just inert" at a glance. Calendars (`CalendarView` mute swatch) and mailing lists (`ContactsView` hide-from-autocomplete swatch) are the canonical references — copy that shape rather than inventing a new disabled-state visual.
- **Three-dot button (⋯) signals "this row has actions."** Whenever a row carries any action beyond its primary click (rename, delete, change emoji/icon, hide, etc.), surface a `⋯` button on the right side of the row. Default to opacity-0 with `group-hover:opacity-100` (and persistent when its own menu is open) so resting rows stay quiet. The button must be keyboard-focusable and the menu must dismiss on outside-click and Escape.
- **Right-click does the same thing.** Every row that has a three-dot button must also respond to `oncontextmenu` by opening the *exact same* menu, anchored at the cursor position. The two surfaces share one menu component — never let them drift. This is our compatibility contract for trackpad / touchscreen users (who get the dots) versus mouse users (who reach for right-click).
- **Menu anchor pattern.** Use `position: fixed`, with coordinates converted through `ui/src/lib/coords.ts` — **never raw `e.clientX/Y` or `getBoundingClientRect()` values** (#480). Client/rect coordinates are *visual* pixels; fixed-position styles are *layout* pixels, and the two diverge whenever the UI-scale zoom (#191) is active, leaving the menu off-cursor by the zoom factor. The vocabulary: `cursorAnchor(e)` for right-click menus, `anchorRect(el)` for three-dot triggers and popovers, `clampToViewport(pos, w, h)` to keep them on screen (never clamp against `window.innerWidth/Height` — use `layoutViewport()` if clamping manually), `pointerOffsetIn(e, el)` for click/drag maths on grids, and `visualDeltaToLayout(d)` for drag deltas. Stop `mousedown` from propagating out of the menu div — the document-level mousedown listener that dismisses it fires *before* a click, and without `stopPropagation` the menu unmounts before its item handlers run.
- **Inline edits over modals where possible.** "Rename" should swap the row's label for an `<input>` (Enter commits, Escape cancels, blur commits) — not a modal. Modals are reserved for create flows and destructive confirms.
- **Shared `EmojiPicker` for any emoji input.** Never build a one-off grid. Use `ui/src/lib/EmojiPicker.svelte` (categories + search + clear). Set `allowClear={false}` only when "no emoji" is meaningless (e.g. inserting into a text editor).
- **Outside-click dismissal idiom.** When you open a popover, register `document.addEventListener('mousedown', close)` *inside an `$effect` that depends on the open state*, with a one-tick delay (`setTimeout(..., 0)`) so the click that opened it doesn't immediately close it. Tear down on close.
- **Small action buttons are icon-only with `preset-outlined-surface-500` as the base, all the same shape.** For per-row / per-setting actions (save, edit, replace, remove, cancel, configure) use the project's standing icon-button vocabulary rather than tonal/filled buttons with text labels. The base shape is identical across neutral and destructive — only the hover overlay differs — so a Save next to a Cancel next to a Remove read as siblings, not as different button kinds.
  - **Base** (all icon buttons): `class="btn btn-sm preset-outlined-surface-500 inline-flex items-center justify-center"` with `<Icon name="..." size={14} />` inside, plus `title=` and `aria-label=` carrying the action label. Don't add `text-xs px-2` or other spacing modifiers — the default `btn-sm` padding is the canonical width and matching everything to it is what keeps a row of icon buttons visually even.
  - **Destructive variant** (remove, delete, drop): same base + `hover:bg-error-500/15 hover:text-error-500 hover:border-error-500/40`, paired with the `trash` icon. (Older code uses raw `red-500` here — that's drift; swap to `error-*` when touching the file.) Stays neutral at rest, turns red only on hover — so the destructive action doesn't visually shout from the page. Canonical refs: the Trusted Senders remove row in `AccountSettings.svelte`, the Remove key button in `EncryptionSettings.svelte`.
  - Canonical refs for the full set living side-by-side: the title-row Replace + Remove and the form-row Save + Cancel in `EncryptionSettings.svelte`.
- **Standard icon idioms** — reach for the registered `IconName` in [`ui/src/lib/Icon.svelte`](ui/src/lib/Icon.svelte) before introducing a new SVG:
  - `compose` → **edit / rename / replace** (project-wide "edit" glyph, including outside Compose — e.g. SecuritySettings' "Change passphrase" affordance, EncryptionSettings' "Replace key")
  - `save-draft` → **save** (inline form-confirm buttons too — see NextcloudFileBrowser's create-folder row for the canonical icon-only save / cancel pair)
  - `trash` → **remove / delete** (destructive, pair with the red-on-hover shape above)
  - `more` → **more actions / overflow / settings on a row**
  - `success` → **saved / ok / verified** (pair with a short label for status badges; see below)
  - `lock` / `encrypted` → **encryption is on**
  - `unlocked` → **password not set / no gate** (the open-padlock companion to `lock`; e.g. the share-management row chip when a share has no password)
  - `plus` → **create new** (the universal "+" glyph — New event, New room, New folder, etc.; pair with a filled-primary button to signal a primary CTA)
  - `copy` → **copy to clipboard** (two-overlapping-pages glyph; flip the icon to `success` for the post-copy "Copied" tick state)
  - `refresh` → **reload the current view** (purely client-side cache flush + re-fetch, no server-side write)
  - `sync` → **sync with the server** (semantically heavier than `refresh` — pushes / pulls state, drives a long-running task; surface with the `loading` swap below)
  - `close` → **dismiss / cancel** (X glyph — inline-form cancel buttons, modal close, etc.)
  - `share-links` → **share a public link** (chain-link glyph; the rail entry for the share manager and the row chip for "this share has a link")
  - `forms` → **Nextcloud Forms** (sheet-with-field-rows glyph; the rail entry for the Forms manager and Compose's "Form" insert button)
  - `loading` → **action is in flight** — swap the leading icon to `loading` on stateful buttons (Refresh, Sync, Save, Sharing…, Downloading…) instead of replacing the whole label with text. Keeps the button width stable mid-action and removes a layout flicker; canonical refs are the SharesView / TalkView / FilesView header refresh buttons.
- **Status badges pair `success` with a short label, not descriptive prose.** When a toggle or setting has a saved/active confirmation, render an inline badge: `<div class="inline-flex items-center gap-1 mt-1 text-xs text-success-500" aria-live="polite"><Icon name="success" size={14} /><span>{label}</span></div>`. The badge replaces the on-state hint copy — don't render both, the badge IS the confirmation. Off-state hint copy is still useful (it explains what the toggle *would* do). Canonical ref: Encryption Settings "Passphrase saved" badge.
- **Settings panels share one button + input + dropdown vocabulary — never invent a panel-specific shape.** Every control in `AccountSettings`, `SecuritySettings`, `EncryptionSettings`, `NextcloudSettings`, and any future settings sub-panel must match an existing control in another settings panel rather than introducing a new style. Before adding a button / `<input>` / dropdown, search the other settings files for the closest analogous control and copy its class string exactly. The Settings menu should read as one design language; a panel that uses tonal-filled buttons when its neighbours use outlined-icon, or a `border-2 border-surface-400` input when its neighbours use the default `input` shape, breaks the visual rhythm and ages the panel out of the system.
  - **Buttons**: the icon-only `preset-outlined-surface-500` shape documented above (one shape, optional red-hover overlay for destructive). No tonal/filled wide-text buttons for per-row actions.
  - **Text inputs**: `class="input flex-1 text-sm px-2 py-1 rounded-lg"` (Sidebar rename + EncryptionSettings passphrase) or the slightly larger `class="input ... text-sm px-3 py-1.5 rounded-lg"` (SecuritySettings hardware-key + passphrase enrollment). Pick the one that matches the panel you're in — don't introduce a third variant. The default Skeleton `input` border carries enough "type here" signal; don't pile on `border-2 border-surface-400` overrides.
  - **Toggle rows**: toggle on the left, then a `flex-1` column with the label + saved-badge / off-state hint + any dependent sub-form (so the form aligns with the label, not the toggle button). Canonical refs: `SecuritySettings` Key Encryption toggle, `EncryptionSettings` Unlock automatically toggle.
- **Every dropdown is `Select.svelte`, never a native `<select>`.** The OS draws the native option list and follows the theme only partly, which produced unreadable grey-on-white lists. `Select` takes `options`, `bind:value` or `value` + `onchange`, `size` (`md` forms, `sm` settings rows, `xs` sidebars) and layout classes through `class`. `nativeSelect.test.ts` enforces this.
- **Form fields and dropdowns are outline-only and slim (#522).** A stack of wide filled boxes reads heavy and dated on the app canvas, so form/editor fields render with a **transparent fill** — the 1px `.input` border alone carries the "type here" signal — at `text-sm` with `SearchInput`'s slim `py-1.5` height. Implement it as ONE scoped rule on the form's wrapper class, not per-field utilities: `Select` and `DateField` triggers carry the same `.input` class as raw inputs, so `background-color: transparent; padding-block: 0.375rem` on `.<form-scope> .input, .<form-scope> .textarea` flattens text inputs, textareas, AND dropdowns together and keeps mixed rows (kind picker + input) even without every control's padding utilities having to agree. Being unlayered, the scoped rule deliberately beats Tailwind's layered padding utilities — leave a comment saying so. The central `app.css` border, placeholder, and primary focus-ring styling stays untouched, and field labels drop to the small muted voice (`0.75rem`, surface-500). Canonical ref: `.contact-form` in `ContactsView.svelte`. Migration is lazy — apply the scoped treatment when you're already touching a form. (`SearchInput` fields keep their central styling as-is, and controls sitting on glass surfaces keep the translucent fill — the #453 contrast calibration depends on it.)

When in doubt, look at how `ContactsView` (mailing-list rows) and `Sidebar` (mail-folder rows) implement these — they're the canonical reference.

## Sidebar-routed integration view shell

These conventions apply to every full-pane view the `IconRail` routes to — `FilesView`, `CalendarView`, `TalkView`, `NotesView`, `ContactsView`, `SharesView`, `FormsView`. They emerged from the #117 redesign that unified those views into one design language; future integration views should follow the same shape from day one rather than re-inventing.

- **No Close button in the header.** The `IconRail` owns navigation back to the inbox — every Close button in an integration view duplicates the rail's job. Drop the button *and* the `onclose` prop entirely; don't leave a dead prop behind. (Settings is the one exception: it's reached via the rail but uses its own shell.)
- **Stacked header: title above its action buttons, docked LEFT (#522).** The left slot stacks the view title on top of the icon-only action-button row. Rationale: every integration view's interactive content (nav sidebar, list columns) hugs the left edge, so right-pinned actions drift out of the user's viewing angle on wide monitors — the left-docked stack keeps the actions directly above the columns they act on. When the view has a search bar it stays horizontally centered, with an empty `flex-1` right spacer mirroring the left slot so the search doesn't drift as the title/actions width changes (German vs. English):
  ```html
  <div class="flex items-center gap-3 px-6 py-3 border-b glass-panel">
    <div class="flex-1 min-w-0 flex flex-col items-start gap-2">
      <h2 class="text-xl font-semibold truncate">…</h2>
      <div class="flex items-center gap-2 shrink-0">
        … icon-only action buttons …
      </div>
    </div>
    <div class="flex-1 flex justify-center min-w-0">
      <SearchInput bind:value={query} placeholder={…} class="w-full max-w-md" />
    </div>
    <div class="flex-1"></div>
  </div>
  ```
  When there's no search bar (`CalendarView` today), the same left cluster stands alone — drop the center/right slots. A master-detail view whose search filters one specific column (`ContactsView`) also skips the header search and instead puts the `SearchInput` in a slim bordered row at the top of that column, directly above the list it filters — never both. Whatever the variant, the header's contents must not change between a view's internal tabs/modes, so its height never jumps.
- **Shared `SearchInput` component**, never re-inline the magnifier-icon + clear-X pattern. [`ui/src/lib/SearchInput.svelte`](ui/src/lib/SearchInput.svelte) wraps the canonical magnifier + Skeleton `.input` + clear-X shape and is used by every "Search …" surface (mail, contacts, notes, shares, files, talk). Accepts a `children` snippet that renders inside the relative wrapper, so callers that need a popover can anchor it to the input's bounding box without re-pasting the absolute positioning. (The mail `SearchBar`'s search-syntax documentation deliberately does NOT use this — passive focus-anchored dropdowns over the mail list read as noise under the glass chrome, so it lives in a standard modal popup; see #460. The `SearchBar` itself is a slim single row whose filter glyph opens an advanced-search popout that *builds* the operator query visibly into the input — structured fields and the query string are one source of truth, and the From/To fields reuse `AddressAutocomplete` in `pickMode="replace-address"`.)
  - **The clear-X assigns `value = ''` programmatically**, which doesn't fire the underlying input's native `input` event. Callers debouncing keystrokes should react via `$effect(() => { void value; scheduleSearch() })` rather than `oninput=`, otherwise the clear button won't kick off a re-search. Canonical ref: `SearchBar.svelte`'s `$effect`-based scheduler.
- **Header action buttons are icon-only** — the same shape vocabulary as the per-row icon buttons but at the page level. Always carry both `title=` (tooltip) **and** `aria-label=` (screen reader) since the visible text label is gone; neither is optional.
  - **Primary CTA** (New event, New folder, New room, New …): `class="btn btn-sm preset-filled-primary-500 inline-flex items-center justify-center"` with the action icon (`plus`, `add-folder`, …).
  - **Secondary** (Refresh, Sync): `class="btn btn-sm preset-tonal-surface inline-flex items-center justify-center"` with the matching glyph.
  - **Both swap their leading icon to `loading`** mid-action — see the `loading` entry in the icon idioms above.
- **Filter views with a `$derived` filtered list and a dedicated "no matches" empty state.** The user needs to know whether the search narrowed too far or whether the underlying data is empty — never collapse the two:
  ```svelte
  {#if rooms.length === 0}
    <p>No Talk rooms yet …</p>            {/* genuine empty */}
  {:else if filteredRooms.length === 0}
    <p>No rooms match this search.</p>     {/* filter narrowed to zero */}
  {:else}
    {#each filteredRooms as r (r.id)}…
  {/if}
  ```
- **Context-changing navigation clears the filter.** When the user moves to a different folder / calendar / list / etc., reset `searchQuery` — a filter scoped to "Documents/" is rarely also useful inside "Documents/Photos/", and matching local-explorer conventions is more predictable than carrying stale filters. Canonical ref: `FilesView` resets on `currentPath` change via a `$effect`.
- **Labeled action buttons in footers** (e.g. FilesView's "Link" / "Attachment" selection-commit row) use the *same* `btn-sm` + `inline-flex items-center gap-1.5` shape as the icon-only header buttons — just with the label after the icon. Filled-primary for the default action, outlined-primary for the alternative. Loading state swaps the leading icon to `loading` (not the label) so the button width stays stable mid-action.
- **Inline-edit form Confirm / Cancel buttons** use the icon-only shape too — `save-draft` glyph for Confirm, `close` (X) for Cancel. Canonical ref: NextcloudFileBrowser's create-folder name-input row.
- **Modal dialog shape** is consistent across views: `class="fixed inset-0 flex items-center justify-center bg-black/50"` backdrop + `class="glass-float rounded-2xl w-[28rem] max-w-full p-5"` card. Escape + outside-click both dismiss. When editing a value that's intentionally hidden (e.g. a stored password's hash), use a tri-state radio (Keep current / Remove / Replace) rather than a single text input — explicit modes prevent the "submitting blank silently clears the value" trap. Canonical ref: SharesView's edit-share modal.
- **Children-of-`NextcloudFileBrowser`-style imperative actions**: when an inner reusable browser owns state (folder navigation, listing, create-folder) and the parent wants to surface a header-level trigger for one of those actions, expose the function via the `on…ref?: (fn) => void` callback pattern Compose uses (see `oncancelref` / `onaddattachmentsref`). The child fires it once on mount with its internal function; the parent stores it in `$state` and invokes it imperatively. Pair with an optional `hide…Trigger` boolean prop so the child can drop its own inline affordance when the parent provides a header one. Canonical ref: `NextcloudFileBrowser`'s `onstartcreatefolderref` / `onrefreshref` / `hideInlineNewFolderTrigger`.
- **Localised dates via `toLocaleDateString`**, never the raw `YYYY-MM-DD` string from the server. Parse the parts and construct via the local-zone `new Date(y, m - 1, d)` ctor — the `new Date("YYYY-MM-DD")` string-arg form interprets the value as UTC midnight and silently shifts one day earlier in negative-offset zones. Canonical ref: `SharesView`'s `formatExpiryDate`.

When in doubt, copy the shape from `SharesView` — it was the first view written from scratch under these conventions and is the cleanest reference.

## Email-rendering conventions

The Talk + meeting invite cards we drop into outgoing mail (`ui/src/lib/inviteHtml.ts`, used by Compose for the "Insert Talk link" and "Respond with meeting" flows) have a few non-obvious rules that go beyond normal HTML. Their look is in one file, `ui/src/lib/inviteCard.html`, which the MCP server (`crates/unkai-mcp/src/invite_html.rs`) uses too:

- **The language is chosen per mail (#701).** The recipient reads the card, so it doesn't always have the language of the app: always pass a language to the functions in `inviteHtml.ts`. Compose adds cards through `newCard`, which remembers what they were made from, so that the switch above the editor can build them again. The texts are the `invite_card_*` messages; Rust reads the same files, so they can't have plural forms. "On … wrote:" and the header of a forwarded mail stay English.

- **Inline styles only.** Gmail, Outlook, Yahoo, etc. all strip `<style>` blocks from received mail; class names carry no meaning across clients. Every visual property has to live on the element via `style="..."`. No external CSS, no `@import`, no `@font-face`.
- **System font stack.** `-apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, Helvetica, Arial, sans-serif`. Crisp on every OS without a font fetch.
- **Detail-row glyphs are emoji** (📅 🕐 📍 📝 💬 🔗). Universal client support. SVG / icon fonts inside email are unreliable across Outlook desktop and conservative Gmail setups.
- **No images in the chrome.** The brand header is a typography-only wordmark in a soft pill — no `<img>`. We tried both:
  - **Remote URL** (`raw.githubusercontent.com/...`): hit "block remote images by default" in Gmail / Apple Mail / Outlook and the recipient saw a broken-icon until they trusted the sender. (Also: the original path I picked pointed at the v2 set, but storm is a v1 style — easy mistake to repeat. v2 ships `copper / forest / midnight / ocean / rose / slate / sunset`; storm lives at `logos/unkai-logo/png/storm/...`.)
  - **Inline `data:image/png;base64,…` URI**: many corporate / hardened mail filters (Outlook in particular) strip `<img src="data:…">` for security, again leaving a broken-icon.
  Both paths ate the logo. Don't reintroduce an `<img>` in the chrome unless you've solved this for the worst client your users will receive mail in.
- **Nextcloud Forms (#572) ships the shell, not the editor.** `FormsView` (rail) and Compose's "Form" button (Attach tab) both go through `unkai_nextcloud::forms` (OCS API v3, JSON bodies — unlike the form-encoded Files Sharing API). Creating a form = `POST /forms` + `PATCH` title + a `shareType: 3` link share; the public URL is `/apps/forms/s/<shareWith>` and only exists once that share does, so the list command resolves each form's detail to know whether a link exists (`ensure_nextcloud_form_link` mints one lazily for "Copy link" / "Share in mail"). Question authoring stays in the Nextcloud web editor, opened via `openExternalPopout('form', edit_url)` (window label pattern `form-*` in `src-tauri/capabilities/default.json`). Compose inserts the `form-invite` card *before* the questions exist (the link doesn't change) and deletes the form on discard — same lifecycle as the Talk room (`createdFormId`, disarmed by send / save-draft). The rail entry and the Compose button are gated on `capabilities.forms` (Forms publishes a capability block; navigation-list fallback).
- **The editor's `UnkaiBlock` extension** (`ui/src/lib/RichTextEditor.svelte`) recognises `<div data-unkai-block="…">` wrappers as atom nodes so the styled cards survive Tiptap's schema. If you add a new card kind, stamp the wrapper with that data attribute and the editor will render it via the existing NodeView path — no new extension needed.

When in doubt, render the card to a local HTML file and open it in `outlook.com`, `mail.google.com`, and Apple Mail — those three are the dominant surfaces and have the strictest sanitisers.

### Foreign HTML and the content security policy

The webview can call the backend, so script from a mail would run with the rights of the app. Two layers prevent that:

- **`ui/src/lib/mailHtml.ts` is the only place that sanitises.** Everything the app didn't write (mail bodies, drafts, quotes, notes) goes through it before it reaches `{@html}`, `innerHTML` or the editor. Plain text is always escaped, even if it looks like HTML, because the sender decides what is in it. To get the text out of HTML use `htmlToText`, never a detached `<div>`: that already runs event handlers.
- **The CSP in `src-tauri/tauri.conf.json`** only runs the app's own scripts. A new external resource (map, CDN, custom protocol) must be added there, and it only takes effect in a built app, not under `cargo tauri dev`. Remote images stay allowed because of "Show images", so the CSP doesn't block tracking images; `remoteContent.ts` does. `style-src` is excluded from Tauri's changes, as the hashes it adds would disable `'unsafe-inline'` and with it the formatting of mails.
- **Everything foreign sits in a `.foreign-html` box** (`app.css`). The inline styles of a mail stay, and `position: fixed` could otherwise draw a fake dialog over the app.
- **Compose takes `bodyHtml` or `bodyText`.** Text from a link, a note or a mail without HTML goes into `bodyText`, never into `bodyHtml` because it "looks like HTML".

### Links

- **`ui/src/lib/links.ts` handles every link.** The app is a web page, so a link that nobody handles replaces it with a website. `installLinkGuard` (in `main.ts`, so in every window) sends clicks to the browser and `mailto:` to Compose. A component that handles a link itself calls `preventDefault()`; don't call `stopPropagation()` without it. `src-tauri/src/navigation.rs` refuses to leave the app as a second line of defence: a new embedded page or external popout has to be added there.
- **Links have many forms.** `<area>`, SVG, MathML, `//host` and `https:\\host` all work in a browser. Use `linkAt` and `webAddress`, never `closest('a')` and `startsWith('http')`.
- **`MailBody.svelte` shows a mail**, with link check and warning. The caller sanitises, blocks remote content and then runs `prepareLinks`, which makes the tooltip the real address. The check follows the links in the body, and a click before it is done waits for it.

### Remote content and hostile text

- **Every view of a mail body uses `prepareMail` (`ui/src/lib/shownMail.ts`)** — it links addresses, blocks remote content, shows inline images and folds quotes, in the order that works. Whether remote content is shown is decided by `showsRemoteContent`, never by the setting or the trusted sender alone: encrypted mail needs more.
- **`ui/src/lib/remoteContent.ts` is the only place that blocks remote content** (images, CSS, video posters, SVG, ...). Every view of a mail uses it together with `RemoteImagesBanner.svelte`: the reader, opened files, the outbox and the quote in Compose. It works on a parsed document that is not on screen, because an element in the page starts loading at once. Block in the view only: the document in the editor and the sent mail keep the original addresses, and the editor's HTML comes from `currentHtml()`, never `getHTML()`, which would load the images of a quote.
- **The bytes tell what an image is**, never the type a contact or mail gives it: `unkai_core::image::media_type`. SVG is not on its list, because it can contain script.
- **IDs and links from a mail are never trusted.** `open_url` only opens `http`, `https` and `tel`; don't call `open::that` with anything else a mail or server supplied. Never act on IDs found in a mail body, not even in our own `data-unkai-*` attributes: a quote is written by a stranger. IDs in a URL path go through `unkai_core::url::path_segment`.
- **Text from strangers must be parsed in linear time.** A regular expression that can start anywhere and scan far (`<([^>]+)>`, `-{5,}x`) freezes the app on 100,000 brackets. Use `fromHeader.ts` for `Name <address>` and lists of them and `linkify.ts` for URLs in text, and add a test with huge input for new parsers.

- **Recipient fields are built with `joinAddressList` / `formatAddress` and read with `splitAddressList`**, never with `join(', ')` or `split(',')`. A sender picks their own name, and `eve@example.com, Alex` would add a recipient to every answer.

### What must survive in the reader and in Compose

- **After every `await` in MailView ask `whileOpen()`** whether the same mail is still open. Otherwise the answer for one mail changes the next one, and "Delete" hits the wrong mail. Problems with an action go into `actionError`, which leaves the mail on screen; `error` replaces it.
- **A mail moves to another Compose only through `reopenable()`** (own window, failed send). It keeps the protection, the thread, the reply context and everything made for the mail (meeting, Talk room, shares, form). New state that the send depends on belongs in there, and into the snapshot in `send()`, because the component is gone while the mail is sent.
- **A mail's thread is `ComposeInitial.threading`, its answered original is `repliedTo`.** They are separate because a reopened draft only knows its thread; `mark_answered` in Rust finds its original by `In-Reply-To` after sending, in the cache or on the server. `mailDraft.ts` builds the threading, reopens drafts (`reopenedDraft`) and builds the mail for saving and sending (`outgoingMail`), so a header added there is in both.
- **The text of an encrypted mail never goes into a calendar event.** The server stores it readable and sends it to all attendees.

### Inline body images — `cid:` (#471)

Incoming mail puts images *in* the body by attaching them with a Content-ID and pointing at them with an RFC 2392 URL (`<img src="cid:logo@example">`). The webview can't resolve that scheme, so the reader resolves it itself:

- **Backend** — `fetch_inline_images` (and `parse_eml_file_inline_images` for the `.eml` popout) pull **every** referenceable image part out of **one** raw-message fetch, base64-encoded. Never resolve cids by calling `download_email_attachment` in a loop: that command opens an IMAP connection and re-FETCHes the whole message *per part*. Extraction lives in `crates/unkai-imap/src/inline_images.rs`, with per-image (8 MB) and per-message (32 MB) ceilings; over-ceiling parts stay reachable as normal attachment chips.
- **Part ids are one index space.** `InlineImage.part_id` and `EmailAttachment.part_id` are both positions in `mime_parts::attachments` (`crates/unkai-imap/src/mime_parts.rs`), so a cid image and its attachment chip address the same bytes. The cache and mail archives store these positions: never use mail-parser's own `attachments()`, and only ever add parts at the end of the list, or stored attachments open the wrong file. The same module decides what the body is.
- **Frontend** — `ui/src/lib/inlineImages.ts` owns the matching rules (normalise the cid, match by Content-ID then by filename) and the DOM rewrite; both readers (`MailView`, `StandaloneMailFile`) call it, and the object URLs it builds are revoked when the message closes. Match logic goes in that module, not in a component, so it stays unit-tested.
- **No "Show images" gate.** Inline parts ride inside the message, so rendering them fetches nothing from the network and leaks no read receipt. The remote-content blocker deliberately skips `cid:`.

### Mail-body text contrast on the theme background — (#472)

The reader's "use the app's theme" mode (the non-white-canvas option, `mail_html_white_background = false`) renders the body straight on the theme canvas — near-black in dark mode. Senders write inline colours assuming a white page, so `ui/src/lib/emailContrast.ts` re-tints the ones that would be unreadable:

- **Only failing colours change.** The pass walks the sanitised body tracking the *effective* (background, inherited-text) pair — the app canvas, or any background the email brings along (`background-color` inline style or legacy `bgcolor=`). A colour below 4.5:1 WCAG contrast against what's actually behind it gets its lightness walked toward the readable pole, hue and saturation kept (dark navy link → light blue, not white). Colours that already clear the floor, and all backgrounds, stay exactly as the sender wrote them. A white table cell keeps its dark text; a white cell *relying* on client-default black text gets an explicit dark colour stamped so the theme's near-white inherited text doesn't vanish on it.
- **Colour math is pure and unit-tested** (`emailContrast.test.ts`, node-only — no DOM); only `ensureReadableEmailText` touches elements. It runs as the last pass of `prepareMail`, and never in white-canvas mode.
- **Theme colours are oklch**, so `getComputedStyle` strings can't be hand-parsed — MailView resolves the canvas + base text colour (and any exotic email colour syntax) by painting onto a 1×1 canvas probe and reading the pixel back.
- **Live theme flips re-tint**: a MutationObserver on `<html>`'s `data-theme`/`data-mode` bumps a version counter the `processedHtml` derived reads, so switching light/dark with a message open re-runs the pass against the new canvas.

## Development Guidelines

- Write clear, well-documented code — the team is learning as they build
- Prefer existing, well-maintained Rust crates over reimplementing protocols from scratch
- Write tests for protocol handling and data sync logic
- **Fix missing abstractions along the way.** When you touch code that exists several times or should be standardized, clean it up in the same PR if it is small and related. If it is large or unrelated, say so and suggest an issue or a separate PR instead of leaving it unmentioned. Build new features on an extensible base (a trait, a format or backend enum), not on one special case. A refactoring must keep everything working, so back it with tests.
- Use `clippy` and `rustfmt` on all Rust code
- Commit messages should explain *why*, not just *what*
- Keep the UI responsive — heavy work belongs in async background tasks, never on the UI thread
- **No other-mail-client references in code, comments, or commit messages.** Do not name Outlook, Apple Mail, Thunderbird, Gmail (as a UX comparison — the literal `gmail.com` hostname is fine in autoconfig / discovery code), Yahoo Mail, Fastmail, Spark, Airmail, Hey, ProtonMail, Tutanota, etc. Describe the *behaviour* generically ("the standard mail-client triage gesture", "the operator-prefixed search syntax") instead of comparing to a specific product. Where a comment is anchoring on a real protocol or RFC quirk, name the protocol or the RFC, not the client whose implementation first surfaced it. Applies retroactively — if you spot a leftover reference, rewrite it. Hostnames inside string literals (`gmail.com`, `[gmail]/trash`, `autoconfig.thunderbird.net`) are factual data and stay; the rule is about comments and prose.
- **No team-member names anywhere user-visible (and avoid them in code too).** Do not use `Nick`, `Jannik`, `nick@…`, `jannik@…` or any other real team-member name in: input placeholders, sample data shown in the UI, default signatures / display names, error messages, log lines, doc comments that look like example output, or test fixtures (use generic placeholders like `Alex Morgan`, `you@example.com`, `Jane Smith` instead). The rule applies to anything an end user, screenshot, or future contributor could read. The *only* places where the real names belong are project-context documents the team explicitly maintains: `CLAUDE.md` (the team-context section), `README.md` (the maintainers note), `SBOM.md` / `License.md` headers, commit / PR authorship metadata, and the GitHub repo itself. Applies retroactively — if you spot a leftover personal-name placeholder, rewrite it.
- **Localise every user-visible string via `paraglide-js` (#190).** The frontend uses [paraglide-js](https://inlang.com/m/gerre34r/library-inlang-paraglideJs) for i18n. Locales live in `ui/messages/<code>.json` (currently `en.json` + `de.json`); the compiled `ui/src/paraglide/` module is regenerated on every build by the Vite plugin. The rules:
  - Inside Svelte components, `import { m } from '../paraglide/messages'` and call `m.<key>()` (or `m.<key>({ var: value })` for interpolations) instead of inlining English strings. Doc comments and `console.warn` lines stay English — those aren't user-facing.
  - When you add or rename a key in `en.json`, also add the German translation in `de.json`. Missing keys fall back to English at runtime, but paraglide warns at compile time, and a half-translated UI is jarring on its own.
  - Texts with a number are **one key with plural forms**, never a `_one` / `_many` pair and never `count === 1 ? … : …` in the component. Copy the shape of `forms_view_submissions` (one number), `contact_import_summary` (two numbers) or `account_setup_cert_fingerprint` (special text for 0). Pass the plain number, not a formatted string; `mail_import_selected` shows how the message formats it. `messages.test.ts` checks that no form is missing.
  - A sentence is one key, also if part of it is bold: name the key `…_html` and use `{@html}`, but only for messages without `{values}`, which would not be escaped.
  - `ui/src/lib/i18n/hardCodedTexts.test.ts` fails on hard-coded texts (#701). If a text must stay as it is, put `i18n-ignore: <reason>` in a comment on the line before.
  - German texts say "Sie", never "du".

  Backend Rust strings (error variants, log lines, validation copy) stay English — wrap them on the frontend with the appropriate `m.<key>(...)` when surfacing to the user. Adding a new locale is a `messages/<code>.json` + a one-line entry in `LOCALE_LABELS` (`ui/src/lib/i18n/localeLabels.ts`) plus an entry in `ui/project.inlang/settings.json#locales`, and a variant of `Language` in `crates/unkai-mcp/src/invite_html.rs` for the invitation cards.
- **Maintain `SBOM.md` AND `License.md` on every dependency change.** Adding, removing, or upgrading a package in any `Cargo.toml` (workspace or per-crate) or in `ui/package.json` requires edits to both:
  - `SBOM.md` — list the package, its licence, what category that licence falls into (permissive / weak copyleft / strong copyleft), and update the "Last manual reconciliation" date at the bottom of the inventory section.
  - `License.md` — add the package to the section matching its licence, or create a new section if that licence isn't represented yet (and add the licence's notice text inline if so).

  `SBOM.md` is the marketing-implications document (what each licence forces our distribution model to look like); `License.md` is the legal attribution document we ship next to binaries to satisfy each upstream's notice obligations. Introducing a stronger copyleft licence than what's already in the tree (e.g. AGPL-3.0 when we currently top out at GPL-3.0) is a project-level decision — surface it explicitly to Nick / Jannik before merging, don't slip it into a routine PR.

## Build & Run

### Windows build prerequisite: Strawberry Perl

The local mail cache is encrypted at rest via **SQLCipher**, which is
built through `rusqlite`'s `bundled-sqlcipher-vendored-openssl` feature.
That feature compiles OpenSSL from source as part of `cargo build`, and
OpenSSL's build scripts require a full Perl install.

The Perl that ships with Git Bash is a stripped-down MSYS2 Perl that
fails to find its own standard modules (`Locale::Maketext::Simple`),
so we need **Strawberry Perl**:

```powershell
# One-time install (powershell)
winget install StrawberryPerl.StrawberryPerl
```

Then make sure Strawberry Perl is found *before* Git's Perl. In Git Bash:

```bash
export PATH="/c/Strawberry/perl/bin:/c/Strawberry/c/bin:$PATH"
```

Add that to your `~/.bashrc` so every shell picks it up automatically.

**End users do not need Perl or OpenSSL installed.** The `vendored-openssl`
feature statically links the compiled OpenSSL into the final `.exe`, so
the shipped binary is self-contained. Perl is a build-time tool only.

### CI

We run a **two-tier CI model** so daily dev stays fast and the heavy security suite only kicks in around release time:

| Workflow | When it runs | What it does |
|---|---|---|
| `smoke.yml` | Every PR + push to `main` | `cargo fmt --check`, `cargo check --workspace`, frontend typecheck + tests + build. ~2 min. |
| `ci.yml` (a.k.a. *Quality gate*) | `workflow_call` only — invoked from `release.yml` and `weekly-security.yml` | clippy, tests, `cargo check` on macOS and Windows, cargo-audit, cargo-deny, frontend tests, lockfile-lint + npm audit |
| `codeql.yml` / `osv-scanner.yml` / `semgrep.yml` | `workflow_call` + their own crons | Static / supply-chain scanners that publish to the Security tab |
| `release.yml` | Push of a `v*` tag (or manual dispatch for a dry-run) | Runs the full quality gate + scanners; if all green, matrix-builds Tauri installers and uploads them to a draft GitHub Release |
| `weekly-security.yml` | Sunday 06:00 UTC | Runs the full quality gate + scanners on `main` so the Security tab keeps fresh data between releases |

Actions are pinned to a commit, with the version in a comment (`uses: actions/checkout@<sha> # v7.0.1`). A tag can be moved to other code, and the release workflow has the signing key.

**What this means for daily work:**

- Push freely on any branch — only the 2-minute smoke runs.
- A red smoke means you broke `cargo check` or formatting; everything else is deferred.
- Heavy regressions surface at release time (or in the Sunday cron). For a 2-person scaffolding-phase project that's an acceptable trade-off; tighten back up once we have real users.

**How to cut a release — full recipe.** When the user says "push a new version" / "release vX.Y.Z" / "ship a new build", walk them through every step below. Do not improvise an abbreviated version of this.

> ⚠️ **The dry-run proves the gate, not the build.** The `workflow_dispatch` dry-run (and the daily smoke) run clippy / tests / scanners and compile the code on all three platforms, but **never run `tauri build` bundling** — the build matrix is gated on `refs/tags/v*`, so it only executes on a real tag. That means any *bundling* problem (missing icons, a disabled bundler, an installer-target quirk) is structurally invisible until the first tag of a new bundle config, and surfaces ~20 min into the release run. The v0.1.0 first release flushed out three of these in sequence; if you ever touch `src-tauri/tauri.conf.json`'s `bundle` block, expect the first tag to be the real test. Known requirements that bit us, all in the `bundle` block:
> - `"active": true` — Tauri 2 defaults `bundle.active` to **false**; without it `tauri build` emits only the bare binary and tauri-action fails with "No artifacts were found."
> - `"icon": [...]` — the Windows (`.ico`) and AppImage (square PNG) bundlers **hard-require** an icon; `.deb`/`.rpm`/macOS are lenient and will silently build without one, masking the gap. Point it at the existing `src-tauri/icons/` set.
> - `"targets": "all"` — emits every installer per platform (Windows `.exe`+`.msi`, macOS `.dmg`, Linux `.deb`+`.rpm`+`.AppImage`).
>
> If a tag's build fails, fix on `main` and re-tag the *same* version (the deleted tag shipped nothing) — see "If the tag pipeline fails" below.

1. **Pick the new version** — semver:
   - **patch** (`0.1.0 → 0.1.1`): bug fixes, security bumps, internal refactors. No new user-visible behaviour.
   - **minor** (`0.1.0 → 0.2.0`): new features, additive UI, new settings. Backwards-compatible.
   - **major** (`0.1.0 → 1.0.0`): breaking config-file changes, removed features, anything that requires a manual upgrade step. Pre-1.0 we're loose with this; once we ship to real users, treat it strictly.

2. **Bump the version in BOTH files** (they must stay in sync — the installer filename is built from `tauri.conf.json` while crate metadata reads from `Cargo.toml`):
   - `Cargo.toml` → `[workspace.package].version`
   - `src-tauri/tauri.conf.json` → top-level `"version"`
   - (`ui/package.json` has its own version — leave it; it's not user-visible.)

3. **Preview the auto-generated changelog** (optional but recommended — saves an "oh no, that PR didn't get a label" moment after the tag is out):

   ```bash
   gh api repos/firn-labs/unkai-mail/releases/generate-notes \
     -f tag_name=vX.Y.Z \
     -f previous_tag_name=vPREV.PREV.PREV \
     --jq .body
   ```

   If a PR ended up under "🔧 Other changes" that should have been a feature or fix, label it correctly on GitHub *before* tagging — the auto-generator runs at tag time and bakes the result.

4. **Write the update notes** in `update-notes/vX.Y.Z.txt`: a few plain-text lines about what changed for the user. Installed apps show them under Settings → Updates, without Markdown. The release workflow adds the link to the full notes and refuses to build without this file, so nobody sees a placeholder. Copy the shape of the previous file.

5. **Commit the bump and push to main:**

   ```bash
   git checkout main
   git pull origin main
   # edit Cargo.toml and src-tauri/tauri.conf.json
   git add Cargo.toml Cargo.lock src-tauri/tauri.conf.json update-notes/
   git commit -m "Bump version to vX.Y.Z"
   git push origin main
   ```

   Wait for `smoke.yml` to go green on main. If it fails, fix and re-push the bump commit before tagging — never tag a red main.

6. **Tag and push:**

   ```bash
   git tag vX.Y.Z
   git push origin vX.Y.Z
   ```

   This kicks off `release.yml`. Phase 1 runs the full quality gate (clippy / tests / audit / deny / codeql / osv / semgrep). Phase 2 only starts if every gate passed; it matrix-builds the 3-OS installers via `tauri-apps/tauri-action` and creates a *draft* GitHub Release.

7. **Watch the run** — on a cold cache it takes ~25 min. Surface any failures to the user immediately rather than leaving them to discover it on their own.

8. **Finalise the Release**:
   - Open the draft on the Releases page.
   - Replace the update notes at the top with the editorial sections from `RELEASE_NOTES_TEMPLATE.md`, and keep the auto-generated changelog below them (the template comment block explains what goes where).
   - Verify every expected installer is attached. The `productName` is `Unkai-Mail`, so assets are named `Unkai-Mail_*` (note: the bundler builds the names from `productName`, not the crate name). The full set from a green build is:
     - Windows: `Unkai-Mail_X.Y.Z_x64-setup.exe` (NSIS) + `Unkai-Mail_X.Y.Z_x64_en-US.msi` (WiX)
     - macOS (Apple Silicon only — `macos-latest` runners are arm64): `Unkai-Mail_X.Y.Z_aarch64.dmg` + `Unkai-Mail_aarch64.app.tar.gz`. There is **no Intel (x64) `.dmg`** unless we add an x64 macOS matrix entry.
     - Linux: `Unkai-Mail_X.Y.Z_amd64.deb` (Debian/Ubuntu) + `Unkai-Mail-X.Y.Z-1.x86_64.rpm` (Fedora/RHEL) + `Unkai-Mail_X.Y.Z_amd64.AppImage` (any distro).
     - In-app updater artifacts (#229): `latest.json` (the update manifest) plus a `.sig` next to each updater bundle (`…-setup.exe.sig`, `.msi.sig`, `.AppImage.sig`, `.app.tar.gz.sig`). If they're missing, the CI secrets `TAURI_SIGNING_PRIVATE_KEY` / `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` weren't available to the build — installed apps will never see this version as an update.
     - Note: tauri-action does **not** emit a `SHA256SUMS` file by default — don't promise one in the notes unless we add a hashing step.
   - Click **Publish release**. For the in-app updater this click is the actual "ship it" moment: installed apps poll `releases/latest/download/latest.json`, and GitHub's `/latest` redirect only ever points at a **published, non-prerelease** release — a draft (or a release marked pre-release) is invisible to every installed app.

**In-app updater key custody (#229).** Update bundles are signed with a minisign key pair generated via `cargo tauri signer generate`. The public key is baked into `src-tauri/tauri.conf.json` (`plugins.updater.pubkey`); the private key + password live in the repo secrets above and in the team password store. **If the private key or its password is lost, every shipped binary refuses all future updates** (they only trust the baked-in public key) and users would have to reinstall manually — treat the key like a production credential. Rotating it requires shipping one final release signed with the old key that carries the new public key.

**Windows code signing (#558).** The release signs the Windows files with Azure Artifact Signing if the GitHub environment `windows-signing` is set up, and builds unsigned ones otherwise. Tauri has to call the signing itself (`tauri.signing.conf.json` → `installer/sign.ps1`): signing the finished installers afterwards would break the updater signatures. There is no secret; Azure trusts the environment, so never let other branches than `main` or other tags than `v*` use it. After a change run the workflow *Windows signing test*. Setup: `docs/WINDOWS_SIGNING.md`.

**If the tag pipeline fails** (gate red, build matrix red, etc.):

```bash
# Delete the bad tag locally and on the remote
git tag -d vX.Y.Z
git push origin --delete vX.Y.Z
```

Then fix the underlying problem on `main` (a new commit, not an amend), and re-tag the same `vX.Y.Z` — it's fine to reuse the version number because the failed tag was deleted and no Release was published from it. The draft Release that may have been created can be left alone or deleted from the Releases UI.

**What NOT to do:**

- Don't bump only one of the two version files — you'll get installers named after the old version while crate metadata reports the new one.
- Don't tag from a branch other than `main`. The release workflow only treats `main` as canonical.
- Don't tag without pushing the bump commit first. The build will then ship the *previous* version's code under the new tag's name.
- Don't republish a tag that already shipped — bump the version instead. Mutating a published release breaks anyone who already downloaded it.

**Release notes:**

- Auto-generated changelog comes from PR titles, grouped by label. The grouping config lives in `.github/release.yml`. To route a PR into a category, label it — see the label inventory below for which labels actually exist.
- The hand-written editorial header lives in `RELEASE_NOTES_TEMPLATE.md` — paste that above the auto-changelog when finalising the release.
- Dependabot PRs are auto-routed to a "Dependency updates" bucket and excluded from the headline categories so the changelog stays human-curated.

**GitHub labels (the complete inventory — don't query GitHub for this, and don't pass a label that isn't listed here; `gh pr create --label` hard-fails on unknown labels):**

- **Changelog-routing labels** (these are what `.github/release.yml` groups by): `enhancement` (✨ New features), `bug` (🐛 Bug fixes), `documentation` (📚 Documentation), `dependencies` (📦 Dependency updates). The config also recognises `feature`, `fix`, `security`, `performance`, `refactor`, `cleanup`, `chore`, `docs`, `test`, `ci` — but those labels **don't exist in the repo yet**; create the label first if a PR genuinely needs one of those categories, otherwise use the four that exist. An unlabeled PR falls into "🔧 Other changes".
- **Area labels**: `backend` (Rust backend / protocol work), `frontend` (Svelte UI work), `nextcloud` (Nextcloud integration), `protocol` (mail/sync protocol implementation), `infrastructure` (build, CI, tooling, project setup).
- **Planning labels**: `MVP` (required for first usable version), `Backlog` (planned for future releases), `good first issue`, `help wanted`.
- **Triage labels** (rarely on PRs): `duplicate`, `invalid`, `question`, `wontfix`.
- **Dependabot's own labels** (bot-applied, don't use manually): `javascript`, `rust`, `github_actions`.

Typical PR labelling: one changelog label + the matching area label (e.g. this UI feature PR → `enhancement` + `frontend`). Keep this inventory in sync when adding or renaming labels on GitHub.

**Windows builds need Strawberry Perl** (the SQLCipher → OpenSSL → vendored-openssl chain compiles OpenSSL from source, and OpenSSL's build scripts need a real Perl). Both `smoke.yml` and `release.yml` install it via `choco install strawberryperl -y` on the Windows runner. Local Windows dev needs the same — see the section above.

### Commands

```bash
# Install frontend dependencies
cd ui && npm install

# Run in development mode (starts both Vite dev server and Tauri)
cargo tauri dev

# Build for production — produces a self-contained installer/exe
cargo tauri build

# Run Rust tests
cargo test --workspace

# Lint Rust code
cargo clippy --workspace
```

## Project Status

**Phase: Scaffolding complete**
- Rust workspace with modular crates set up
- Tauri 2 + Svelte 5 + Skeleton UI frontend in place
- Basic mail client UI shell (sidebar, mail list, reading pane)
- Repository: https://github.com/firn-labs/unkai-mail
- Next: implement first protocol (IMAP), connect backend to frontend via Tauri commands

## Development Workflow

The team follows a simple loop for every issue:

1. **Pick an issue** — choose an open GitHub issue to work on
2. **Ask Claude** — use Claude Code to implement, explain, or debug. Claude uses this `CLAUDE.md` as project context, so keep it up to date
3. **Understand & revise** — review Claude's output, make sure you understand the code, adjust as needed
4. **Push to GitHub** — commit and push when the work is solid

This means Claude should:
- Always explain *what* the code does and *why* it's written that way
- Not just produce code — teach the team as you go
- Keep `CLAUDE.md` updated when the project evolves (new decisions, status changes, tech stack updates)

## Git Branching Strategy

We use **short-lived feature branches, one per issue.** This keeps PRs focused, reviews small, and avoids the long-running merge conflicts that come with permanent personal branches.

```
main (stable, always compiles)
 ├── feature/10-contacts-view       (short-lived, deleted after merge)
 ├── feature/14-settings-panel      (short-lived, deleted after merge)
 └── feature/17-imap-idle           (short-lived, deleted after merge)
```

### Rules
- **Never push directly to `main`** — always merge via Pull Request
- **One branch per issue** — name it `feature/<issue-number>-<short-slug>` (e.g. `feature/10-contacts-view`)
- **Branch from the latest `main`** — always start a new feature branch from an up-to-date `main`:
  ```bash
  git checkout main
  git pull origin main
  git checkout -b feature/<issue-number>-<short-slug>
  ```
- **When your issue is done** — open a PR from your feature branch to `main`, the other person reviews and merges
- **After the PR is merged** — delete the branch (locally and on GitHub), then start the next issue with a fresh branch off the new `main`:
  ```bash
  git checkout main
  git pull origin main
  git branch -d feature/<old-branch>
  git push origin --delete feature/<old-branch>
  ```
- **Merge early, merge small** — if you add a shared type to `unkai-core` that the other person needs, split it into its own tiny PR first so the other feature branch can use it

### When to merge to main
- The issue is complete (or a clean slice of it is)
- A new model or type is added to `unkai-core` that other work depends on
- A crate compiles and has basic functionality or tests
- A UI component works (even with mock data)
- **Do NOT merge** broken code or half-finished functions

### Claude reminder obligations
Claude MUST proactively remind the developer in these situations:

**Before opening a PR:**
> "Ready to open a PR? Double-check: you're on a feature branch named `feature/<issue-number>-<slug>`, branched from an up-to-date `main`, and this branch covers exactly one issue. If you're on `main` or a long-lived personal branch, stop and move the commits onto a proper feature branch first."

**After an issue is merged to `main`:**
> "This is now merged to main. Delete the feature branch (`git branch -d feature/<name>` locally, `git push origin --delete feature/<name>` on GitHub), then remind the other developer (Nick/Jannik) to pull main before starting their next branch: `git pull origin main`."

Together these keep both developers starting every issue from the same clean base and avoid painful merge conflicts.

## Team Context

- **Nick** and **Jannik** — two-person team, new to building a project of this scale
- AI assistance (Claude) is a core part of the development workflow for code generation, explanation, and architectural guidance
- Expect frequent questions about Rust idioms, protocol details, and design patterns — answer thoroughly with explanations
- Project management via GitHub Issues and milestones (Phases 1–3)
