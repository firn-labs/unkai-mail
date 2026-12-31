# Software Bill of Materials (SBOM)

Inventory of every direct dependency Unkai Mail pulls in, the licence
each one ships under, and what that combination means for distributing
the app commercially.

> **TL;DR:** Unkai is licensed **GPL-3.0**. The strongest copyleft
> dependency in the tree (`rrule`, GPL-3.0) is what forces that choice —
> we can market and sell the app, but we must offer the source to every
> user we ship a binary to. The public GitHub repository already
> satisfies that obligation. Dropping `rrule` would let us relicense
> down to LGPL-3.0 or weaker; everything else is permissive.

---

## Licence cheat-sheet (only the marketing-relevant facts)

The list below covers only the licences that actually appear in this
project's tree. We're not exhaustive on the OSI catalogue — just the
ones that affect what we're allowed to do.

### Permissive (no commercial restrictions)

These let us do **anything**: ship binaries, sell them, embed them,
keep our own code closed, modify and redistribute. The only hard
requirement is that we preserve the licence notice and copyright
attribution somewhere users can see (typically a "Third-party licences"
screen or a `LICENSES.md` shipped with the binary).

- **MIT** — preserve copyright + permission notice.
- **Apache-2.0** — preserve copyright + permission notice + the
  `NOTICE` file if upstream ships one. Includes an explicit patent
  grant: contributors to the dep can't sue us for using their patents
  in the way the dep uses them.
- **BSD-2-Clause / BSD-3-Clause** — same shape as MIT, with the extra
  "no endorsement" clause in 3-Clause (we may not use upstream's name
  to promote derivative work without permission).
- **ISC** — functionally MIT with simpler wording.
- **0BSD / Unlicense / CC0** — public-domain equivalents. No attribution
  required at all.
- **Zlib** — permissive with one extra clause (don't claim you wrote
  the original). Treat like MIT.

- **OFL-1.1** (SIL Open Font License) — for fonts. We may bundle them with
  the app, also when we sell it. The font alone can't be sold, a changed
  font needs another name, and the licence text has to come with it. It
  says nothing about the program that contains the font.

For Unkai this means: anything pure-permissive can ship in any
distribution model we pick.

### Weak copyleft (must remain replaceable)

- **MPL-2.0** (Mozilla Public License 2.0) — file-level copyleft.
  Modifications to MPL-licensed *files* must be released under MPL,
  but new files we add ourselves stay under whatever licence we
  pick. We can ship a closed-source binary as long as the MPL files
  are dynamically replaceable (or at minimum: source is available
  for those files). Not a problem in practice — we don't modify our
  MPL deps, we just consume them.
- **LGPL-3.0** (Lesser GPL) — library-level copyleft. We can use an
  LGPL library in a closed-source app **only if** users can replace
  the LGPL library with their own modified version. For statically
  linked Rust crates that requires shipping object files or a build
  script. We currently have no LGPL-3.0 deps; flag if you add one.

### Strong copyleft (forces our app's licence)

- **GPL-3.0 / AGPL-3.0** — viral. Linking, statically or dynamically,
  to a GPL-3.0 library forces our combined work to also be distributed
  under GPL-3.0 (or a compatible licence). We can absolutely sell the
  binary commercially — there's no royalty-free clause — but every
  user we sell to has the right to a copy of the complete source
  (`src/` plus our build instructions). AGPL adds an extra trigger: if
  the software runs as a network service, anyone interacting with it
  over the network is also a "user" entitled to the source. Unkai is
  a desktop client, not a service, so AGPL would behave like GPL for
  our distribution model.

For Unkai this is what `rrule` brings in — and is why our own
licence is GPL-3.0. **Adding AGPL-3.0 anywhere in the tree would
upgrade the obligation** (network-service trigger), so flag carefully.

### Dual-licensed deps

Several Rust crates ship under `MIT OR Apache-2.0` (also written as
`MIT/Apache-2.0`) — we may pick whichever licence we prefer when
redistributing. In practice we keep both notices because they're
trivial.

A handful pick `MIT OR Apache-2.0 OR Zlib` or similar; the analysis
above still applies — pick the one that fits.

### What "GPL-3.0 forces our licence" means in practice

- ✅ We can sell Unkai binaries.
- ✅ We can run paid hosting / support / consulting around it.
- ✅ We can make the source available *only* on the GitHub repo;
  the repo URL counts as "offer to provide source".
- ❌ We cannot ship a closed-source proprietary fork.
- ❌ We cannot dual-license Unkai under a non-GPL licence without
  swapping or relicensing every GPL dep first.
- ❌ We cannot add code under a licence incompatible with GPL-3.0
  (e.g. older GPL-2.0-only, BUSL, SSPL).

---

## Maintenance rule

This file must be updated **every time a dependency is added, removed,
or upgraded** — both in `Cargo.toml` (workspace + per-crate) and in
`ui/package.json`. The companion file [`License.md`](License.md) must
be updated in lockstep: it carries the actual licence-notice text for
attribution when we ship binaries.

Any new dependency must have its licence verified; introducing a
strong-copyleft licence stronger than what we already have (e.g.
AGPL-3.0) is a project-level decision, not a routine PR. See
[CLAUDE.md](CLAUDE.md) for the AI-assistant version of this rule.

Last manual reconciliation: 2026-12-31 (`emoji-picker-element` removed: the emoji picker is our own now. It came with a download of `emoji-picker-element-data` (Apache-2.0) from cdn.jsdelivr.net at runtime, which is gone too. The lists of the new picker are made from `emojibase-data` 18.0.0, MIT, and checked in. No new licence category and no change to our distribution model. Previously: 2026-12-30 (`@fontsource-variable/atkinson-hyperlegible-next` and `-mono` 6 added as the fonts of the UI. They are OFL-1.1, a licence new to the app: permissive for bundling, its text is in License.md. `@lezer/highlight` 1 (MIT) promoted from transitive to direct dependency for the notes editor. No change to our distribution model. Previously: 2026-12-29 (`openssl-sys` 0.9 and `foreign-types` 0.3 promoted from transitive to direct dependencies of `unkai-crypto`, to open PKCS#12 files with old encryption in an OpenSSL context of their own. MIT and MIT/Apache-2.0, both already shipped through `openssl`, so no new licence category and no change to our distribution model. Previously: 2026-12-29 (vendored OpenSSL 3.6.3 replaced by 4.0.4: `openssl` 0.10.83, `openssl-sys` 0.9.119, `openssl-src` 400.0.3. Still Apache-2.0, no new package and no change to our distribution model. Previously: 2026-12-25 (`anyhow` left the inventory: nothing of ours used it, it is still in the tree through other crates. `base64` is now also used by `unkai-core`. No licence change and no change to our distribution model. Previously: 2026-12-25 (`dom_query` 0.30 added as a direct dependency of `unkai-mcp`; it was in the tree already through `tauri-utils`. MIT, so no new licence category and no change to our distribution model. Previously: 2026-12-25 (`ical` removed: `unkai_core::content_line` reads iCalendar and vCard now. Its clarification in deny.toml went too. Nothing added, no change to our distribution model. Previously: 2026-12-24 (`rcgen` 0.14 added as a dev-dependency of `unkai-core` and `unkai-smtp`: it creates the certificates for the TLS tests and never ships. MIT OR Apache-2.0. New transitive crates, also only for tests: `yasna` (MIT OR Apache-2.0); `Cargo.lock` additionally lists its unused optional `x509-parser` with that crate's own dependencies (`asn1-rs*`, `der-parser`, `oid-registry`, `rusticata-macros`, `num-bigint`, `minimal-lexical`, `nom` 7, all MIT and/or Apache-2.0), which are not compiled. `unkai-smtp` no longer uses `rustls` and `rustls-pki-types` directly, and `tokio-rustls` only in its tests; all three stay in the app through other crates. No new licence category and no change to our distribution model. Previously: 2026-12-22 (`mail-parser` 0.11→1.0 with the `full_encoding` feature for Chinese, Japanese and Korean character sets. It uses `encoding_rs`, `encodify`, `memchr` and `simdutf8`, which were all in the tree already, so no new package. Licences unchanged, no License.md change and no change to our distribution model. Previously: 2026-12-22 (major-version updates from Dependabot, no new direct dependencies: `async-imap` 0.11→0.12 with `imap-proto` 0.17, `dirs` 6→7, and the build-time `@inlang/paraglide-js` 2→3. Licences unchanged; the inventory listed `@inlang/paraglide-js` as Apache-2.0, but the package is MIT. New npm packages under it, `dotenv` (BSD-2-Clause) and `semver` (ISC), are build-time only and never ship. No change to our distribution model. Previously: 2026-12-22 (`async-trait` 0.1 added to the inventory. It became a direct dependency with the mail backend trait, #658, and was already present transitively. MIT OR Apache-2.0, so no new licence category and no change to our distribution model. Previously: 2026-12-19 (`flate2` 1 promoted from transitive to direct dependency to decode the gzip-compressed URLhaus export. MIT OR Apache-2.0, permissive, already shipped, so no new licence category and no change to our distribution model. Previously: 2026-12-15 (Tauri stack aligned with the npm side for the v0.6.0 build: `tauri` 2.12→2.13, `tauri-build` 2.7→2.8, `tauri-plugin-dialog` 2.8→2.9, and the direct Linux-only `gtk` binding 0.18→0.19, which must match the series Tauri links. Transitively `wry` 0.58, `muda` 0.22, `tray-icon` 0.27, `webkit2gtk` 3, `rfd` 0.18. One new transitive crate, `objc2-uniform-type-identifiers` (Zlib OR Apache-2.0 OR MIT); `proc-macro-error`, `softbuffer`, `bs58` and `jiff-tzdb*` drop out. Licences unchanged, no License.md change. Previously: 2026-12-15 (`vitest` 4→5, dev-only test runner, MIT, licence unchanged, no shipped code. Previously: 2026-12-15 (`rusqlite` 0.32→0.43 and `r2d2_sqlite` 0.25→0.38 to move the bundled SQLCipher from 4.5.7 (SQLite 3.45) to 4.20.0 (SQLite 3.54.1), clearing RUSTSEC-2026-0459 / CVE-2026-119375 in the bundled SQLite. Same crates, same licences (MIT for rusqlite/r2d2_sqlite/libsqlite3-sys; SQLCipher BSD-3-Clause, SQLite public domain). New transitive crates `rsqlite-vfs` and `sqlite-wasm-rs` (MIT, wasm-only targets — not compiled into desktop builds) and `sqlcipher-src` (the vendored SQLCipher source). `sqlcipher-src` declares `MIT AND BSD-3-Clause AND blessing AND WTFPL`; `blessing` is SQLite's public-domain dedication, which already shipped but had no SPDX id before. It is a new allow-list entry in deny.toml and a new License.md section, with no obligations and no change to our distribution model. SQLCipher stays on the v4 file format; a database written by 4.5.7 was verified to open under 4.20.0.) Previously: 2026-12-15 (security sweep — lockfile-only `cargo update` + `npm update`, no direct-dependency changes: clears the open advisories for `zip` (via `tauri-plugin-updater`), `lettre`, `rustls`, `cookie`, `quinn-proto`, `rmcp`, `url`, `serde_json`, `xattr`, `dompurify`, `vite`, `vitest`, `devalue`, `source-map-js`, and `postcss-selector-parser` (npm `overrides` entry under `@tailwindcss/typography`). New transitive Rust crates (`typed-path`, `zbus_utils`, `zocket`, `zruntime`, `nix`, `os_info`, `smappservice-rs`, `objc2-security`, `objc2-service-management`, `static_vcruntime`, `link-section`, `array-const-fn-init`, `constant_time_eq`, `utf_types`, `unicode-general-category`, `unicode-normalization`) are all MIT / Apache-2.0 / Zlib / CC0 dual- or multi-licensed; `unicode-normalization` additionally carries Unicode-3.0, which already ships via the `icu_*` crates under `url`. New npm packages (`@bytecodealliance/jco-*`, `binaryen`, `oxc-minify`, …) arrive under paraglide's build-time tooling and never ship. No new licence category, no License.md change, no change to our distribution model. Previously: 2026-08-30 (`tauri-plugin-updater` 2 added for the in-app updater, #229 — fetches the `latest.json` manifest tauri-action attaches to each GitHub Release and verifies every update bundle against our minisign public key before install. MIT OR Apache-2.0, the same dual licence as the rest of the Tauri plugin stack; its notable transitive additions (`minisign-verify`, `zip`) are likewise permissive (MIT / MIT OR Apache-2.0), so no new licence category, no new obligations beyond the notices License.md already carries for this stack, and no change to our distribution model. Note the operational dependency this creates: the minisign private key + password (repo secrets `TAURI_SIGNING_PRIVATE_KEY` / `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`) must never be lost — shipped binaries only accept updates signed by that key. Previously: 2026-08-28 (feature-only change, no dependency added or removed: the existing Windows-only `windows` crate gains the property-system / structured-storage feature flags (`Win32_Foundation`, `Win32_UI_Shell_PropertiesSystem`, `Win32_System_Com`, `Win32_System_Com_StructuredStorage`, `Win32_System_Variant`) so profile windows can carry their own AppUserModelID for per-profile taskbar grouping, #536. Same crate, same version, same licence — no inventory or License.md change. Previously: 2026-08-25 (security-advisory lockfile bumps, no new direct dependencies and no new crates: `h2` 0.4.13→0.4.19 (RUSTSEC-2026-0258, unbounded empty DATA frames — low-severity DoS; h2 is transitive via hyper under the localhost-only MCP server) and `nanoid` 3.3.17→3.3.18 (CVE-2026-67213, zero-size custom-generator loop; transitive dev-tooling dependency in the frontend build). Both keep their existing licences, so no SBOM inventory or License.md change. Previously: 2026-08-25, pre-release Dependabot batch, no new direct dependencies: major-version bumps `base64` 0.22→0.23, `aes-gcm` 0.10→0.11, `rmcp` 2.2→3.1, `tauri-winrt-notification` 0.7→0.8, plus the cargo and npm minor/patch groups and three GitHub Actions bumps. All licences unchanged. The `aes-gcm` bump pulls the RustCrypto 0.6-generation stack in parallel with the old one (`aead`/`aes`/`cipher`/`ctr`/`ghash`/`inout`/`polyval`/`universal-hash` at two versions each) and one genuinely new transitive crate, `cpubits` — all MIT OR Apache-2.0, licence categories already represented, so no new obligations, no License.md change, and no change to our distribution model. The rmcp major bump only required adapting `call_tool` to the new `CallToolResponse` envelope; feature selection is unchanged (server-side only, no second TLS stack). Previously: 2026-08-03, security-advisory dependency bumps, no new direct dependencies: `quick-xml` 0.40→0.41 (workspace), plus lockfile-only updates to `quinn-proto`, `serde_with`, `crossbeam-epoch`, `event-listener`, `dompurify`, `postcss`, `vite`. Two new transitive crates arrive via the bumps — `bs58` and `rand_pcg`, both MIT OR Apache-2.0 — licence categories already represented, so no new obligations, no License.md change, and no change to our distribution model. Previously: 2026-07-24, `rmcp` 2.2 + `axum` 0.8 + `subtle` 2 added for the local MCP server foundation, #438. `rmcp` is Apache-2.0 and `axum` MIT — both licence categories already represented, no new obligations. `subtle` is BSD-3-Clause, previously present only as the vendored SQLCipher licence and transitively via the RustCrypto stack; it now appears as a direct dependency, with its notice added to License.md. The feature selection matters more than the crates: rmcp is built with server-side features only (no `reqwest`, no TLS backend), so the MCP server adds no second TLS stack and no new network-client surface — it binds plain HTTP on 127.0.0.1 exclusively. No change to our distribution model. Previously: 2026-07-22, `tauri-winrt-notification` 0.7 added as a Windows-only direct dependency so new-mail / reminder toasts can carry an activation callback — clicking a toast now focuses the window and deep-links to the referenced message, #415. MIT OR Apache-2.0, the same dual licence as the rest of the Tauri notification stack, and the crate was already in the binary transitively via `notify-rust` inside `tauri-plugin-notification` — so no new licence category, no new shipped code of note, and no change to our distribution model. Previously: 2026-06-10, `sha2` 0.10→0.11, `pbkdf2` 0.12→0.13, `hmac` 0.12→0.13 — moved the workspace's direct hashing stack to the RustCrypto `digest 0.11` generation, #391. All three crates remain MIT OR Apache-2.0, and the new transitive crates this pulls in (`digest 0.11`, `crypto-common 0.2`, `block-buffer 0.12`, `hybrid-array`) are the same permissive RustCrypto stack already represented in the tree, so no new licence category and no change to our distribution model. Previously: 2026-06-03, `bzip2-1.0.6` added to the licence allow-list. `pgp`/`rpgp` now reaches a pure-Rust bzip2 compression backend transitively — `bzip2 0.6` → `libbz2-rs-sys 0.2.5` — for OpenPGP compressed-data packets. `libbz2-rs-sys` declares the `bzip2-1.0.6` licence, a permissive BSD-style licence not previously represented in the tree. No copyleft and no commercial restriction, so no change to our distribution model; the only obligation is preserving the notice, which License.md now ships. No direct-dependency change — this is a new licence category reached transitively. Previously: 2026-05-29, `webpki-root-certs` added so the S/MIME trust model can chain-validate signing certificates against the bundled Mozilla roots via an OpenSSL `X509Store`, #338 Chunk 7. MPL-2.0 — same licence/source as the `webpki-roots` already in the tree, so no new licence category and no new distribution pressure; file-level weak copyleft, shipped unmodified. Previously: 2026-05-29, `base64` added to `unkai-smtp`'s manifest so the S/MIME send path can base64-encode the raw CMS DER — EnvelopedData / detached SignedData — into the `application/pkcs7-mime` / `application/pkcs7-signature` body parts, #338. No inventory change: `base64` is already a workspace dependency and already ships in the binary (MIT OR Apache-2.0, no licence pressure); this only adds a new per-crate consumer. Previously: 2026-05-29, `zeroize` promoted from transitive to direct dependency so we can scrub our own cleartext passphrase / private-key buffers on drop, #370 — MIT OR Apache-2.0, no licence pressure, already in the tree via `rpgp` so no binary change. Previously: 2026-05-27, `openssl` added so Unkai can sign / encrypt / decrypt / verify S/MIME mail (RFC 8551 / RFC 5652 CMS) and import PKCS#12 `.p12` identities, #338 — Apache-2.0, no licence pressure. The underlying OpenSSL library was already vendored into our binary via `rusqlite`'s `bundled-sqlcipher-vendored-openssl` feature; the `openssl` crate adds only the thin Rust binding layer. Previously: 2026-05-22, `pgp` (rpgp) + `rand` for OpenPGP — both MIT OR Apache-2.0, no licence pressure; rpgp's transitive crypto tree is the RustCrypto stack, also entirely permissive, #57).

---

## Rust dependencies (workspace)

Direct dependencies declared in the workspace `Cargo.toml`. Transitive
deps are governed by the strongest licence reached in the chain — for
us, that's GPL-3.0 via `rrule`.

| Package | Licence | Notes |
|---|---|---|
| `tokio` | MIT | Async runtime. |
| `serde` / `serde_json` | MIT OR Apache-2.0 | Serialization. |
| `thiserror` | MIT OR Apache-2.0 | Error-derive macro. |
| `tracing` / `tracing-subscriber` | MIT | Structured logging. |
| `reqwest` | MIT OR Apache-2.0 | HTTP client. |
| `chrono` | MIT OR Apache-2.0 | Date / time. |
| `chrono-tz` | MIT OR Apache-2.0 | IANA tz database (bundled). |
| **`rrule`** | **GPL-3.0** | **RFC 5545 recurrence-rule engine.** This is the dep that forces our project licence. |
| `dirs` | MIT OR Apache-2.0 | Per-OS config / data paths. |
| `keyring` | MIT OR Apache-2.0 | OS keychain access. |
| `rusqlite` | MIT | SQLite bindings (bundled SQLCipher build). |
| `r2d2` / `r2d2_sqlite` | MIT OR Apache-2.0 | Connection pool. |
| `getrandom` | MIT OR Apache-2.0 | OS-cryptographic RNG. |
| `open` | MIT OR Apache-2.0 | "Open in default app" cross-platform. |
| `hex` | MIT OR Apache-2.0 | Hex encoding. |
| `async-imap` | Apache-2.0 OR MIT | Async IMAP client. |
| `futures` | MIT OR Apache-2.0 | Async primitives. |
| `async-trait` | MIT OR Apache-2.0 | Async methods in the mail backend trait (#658). |
| `rustls` | Apache-2.0 OR ISC OR MIT | TLS (ring backend). |
| `tokio-rustls` | MIT OR Apache-2.0 | Tokio adapter for rustls. |
| `webpki-roots` | MPL-2.0 | Mozilla root CA bundle (trust-anchor form, for TLS). File-level copyleft; we don't modify it. |
| `webpki-root-certs` | MPL-2.0 | Mozilla root CA bundle in full self-signed DER form, fed into an OpenSSL `X509Store` for S/MIME signature chain validation (#338). Same source/data as `webpki-roots`; file-level copyleft, unmodified. |
| `rustls-pki-types` | MIT OR Apache-2.0 | TLS type primitives. |
| `rcgen` | MIT OR Apache-2.0 | Creates certificates for the TLS tests. Dev-only, never ships. |
| `tokio-util` | MIT | Tokio compat shims. |
| `sha2` | MIT OR Apache-2.0 | SHA-256 (cert fingerprint display). |
| `lettre` | MIT OR Apache-2.0 | SMTP client. |
| `mail-parser` | Apache-2.0 OR MIT | RFC 5322 / MIME parser. |
| `mail-builder` | Apache-2.0 OR MIT | Writes MIME for mails read from Outlook data files. |
| `dom_query` | MIT | HTML with CSS selectors. The MCP server uses it to leave hidden text out of mails. Already in the tree through `tauri-utils`. |
| `encoding_rs` | (Apache-2.0 OR MIT) AND BSD-3-Clause | Legacy character sets in mails and Outlook data files. |
| `outlook-pst` | MIT | Microsoft's PST parser, patched copy in `vendor/outlook-pst`. |
| `quick-xml` | MIT | XML parser (CalDAV / CardDAV). |
| `base64` | MIT OR Apache-2.0 | Base64 codec. |
| `aes-gcm` | MIT OR Apache-2.0 | AES-256-GCM (encrypted cache). |
| `pbkdf2` | MIT OR Apache-2.0 | Key derivation. |
| `hmac` | MIT OR Apache-2.0 | HMAC primitive. |
| `uuid` | MIT OR Apache-2.0 | UUID generation. |
| `hickory-resolver` | MIT OR Apache-2.0 | DNS resolver (autoconfig SRV lookup). |
| `font-kit` | MIT OR Apache-2.0 | System font enumeration. |
| `pgp` (rpgp) | MIT OR Apache-2.0 | OpenPGP (RFC 4880 / 9580). Pure-Rust crypto for end-to-end mail encryption (#57). Crate name `pgp` on crates.io, renamed to `rpgp` in `unkai-crypto`'s manifest to disambiguate from "PGP" the protocol family. Pulls in the RustCrypto stack transitively (`rsa`, `aes`, `ed25519-dalek`, `curve25519-dalek`, `p256`/`p384`/`p521`, `dsa`, `ripemd`, `md-5`, etc.) — all permissive. Also pulls in a pure-Rust bzip2 compression backend (`bzip2` → `libbz2-rs-sys`) for OpenPGP compressed-data packets; `libbz2-rs-sys` carries the **bzip2-1.0.6** licence — a permissive BSD-style licence, no new distribution pressure (see License.md). |
| `rand` | MIT OR Apache-2.0 | CSPRNG passed to `rpgp` for session-key generation, signature nonces, and key generation when encrypting / signing (#57). |
| `openssl` | Apache-2.0 | S/MIME (RFC 8551 / RFC 5652 CMS) sign / verify / encrypt / decrypt and PKCS#12 import (#338). Rust bindings around the C OpenSSL library — its CMS implementation is the reference S/MIME implementation everyone else interops against. We enable the `vendored` feature so the build is reproducible across OSes (no system-OpenSSL dependency on Windows). Note: OpenSSL itself is **already statically vendored** into our binary via `rusqlite`'s `bundled-sqlcipher-vendored-openssl` feature; this crate links a second copy through its `vendored` feature. The resulting binary contains two OpenSSL statics — acceptable for now, future cleanup could share one. |
| `openssl-sys` | MIT | Raw bindings under `openssl`. Used directly for one function `openssl` doesn't wrap: it opens PKCS#12 files in an OpenSSL context of their own, so that old encryption stays limited to them. Already present through `openssl`. |
| `foreign-types` | MIT OR Apache-2.0 | Pointer traits of `openssl`, needed for the same call. Already present through `openssl`. |
| `flate2` | MIT OR Apache-2.0 | Decodes the gzip-compressed URLhaus export (#165). Already present transitively; promoted to a direct dependency. |
| `zeroize` | MIT OR Apache-2.0 | Scrubs cleartext secret buffers (passphrases, the private-key armor) from memory on drop (#370). Already present transitively via `pgp`/`rpgp`; promoted to a direct dependency so `unkai-crypto` and the Tauri command layer can wrap their own secret buffers in `Zeroizing`. No new code path in the binary beyond what `rpgp` already linked. |
| `rmcp` | Apache-2.0 | Official Rust SDK for the Model Context Protocol, backing the localhost-only MCP server the app hosts when the user opts into AI integration (#438). Server + streamable-HTTP-server features only — no client half, and no `reqwest`/TLS features, so it adds **no second TLS stack** next to the vendored OpenSSL build. Permissive, no distribution pressure. |
| `axum` | MIT | HTTP framework the MCP endpoint is mounted in (#438). rmcp's transport is a tower `Service`; axum is the thin router + middleware layer around it (bearer auth, Host/Origin validation, vault-locked gate). Shares the hyper 1.x stack rmcp brings in anyway. |
| `subtle` | BSD-3-Clause | Constant-time byte comparison for the MCP bearer-token check (#438), from the dalek-cryptography team. Already in the binary transitively via the RustCrypto stack (`aes-gcm` → `subtle`); promoting it to a direct dependency adds no new shipped code. New *direct-dependency* licence category (BSD-3-Clause was previously vendored-only via SQLCipher) but permissive — notice preserved in License.md, no distribution change. |

### Tauri shell (`src-tauri/Cargo.toml`)

| Package | Licence | Notes |
|---|---|---|
| `tauri` (v2) | MIT OR Apache-2.0 | Desktop shell framework. |
| `tauri-build` | MIT OR Apache-2.0 | Build-time helper. |
| `tauri-plugin-notification` | MIT OR Apache-2.0 | OS notifications. |
| `tauri-plugin-dialog` | MIT OR Apache-2.0 | Native file dialogs. |
| `tauri-plugin-autostart` | MIT OR Apache-2.0 | Run-on-login registration. |
| `tauri-plugin-deep-link` | MIT OR Apache-2.0 | `mailto:` protocol-handler registration (#294). |
| `tauri-plugin-single-instance` | MIT OR Apache-2.0 | Forwards a second-launch `mailto:` argv to the running instance (#294). |
| `tauri-plugin-updater` | MIT OR Apache-2.0 | In-app updater — fetches the signed release manifest and installs verified update bundles (#229). |
| `notify-rust` | MIT OR Apache-2.0 | Cross-platform desktop notifications. |
| `tauri-winrt-notification` | MIT OR Apache-2.0 | Windows toast notifications with click callbacks (#415). |
| `windows` (winapi) | MIT OR Apache-2.0 | Windows API bindings (taskbar overlay, toast AUMID, per-window profile AUMID #536). |

**Indirect / vendored**:
- **SQLCipher** (community edition, vendored through `rusqlite`'s
  `bundled-sqlcipher-vendored-openssl` feature) — **BSD-3-Clause**.
  Permissive, no impact on our licence.
- **OpenSSL** 4.0 (vendored) — **Apache-2.0**. Same.
- **ring** (TLS crypto provider) — **ISC + MIT + OpenSSL** (their
  custom mix). Permissive enough that no obligation flows back.

---

## UI dependencies (`ui/package.json`)

### Runtime (`dependencies`)

| Package | Licence | Notes |
|---|---|---|
| `@tauri-apps/api` | MIT OR Apache-2.0 | Tauri JS bridge. |
| `@tauri-apps/plugin-autostart` | MIT OR Apache-2.0 | JS side of the autostart plugin. |
| `@tauri-apps/plugin-dialog` | MIT OR Apache-2.0 | JS side of the dialog plugin. |
| `@tauri-apps/plugin-notification` | MIT OR Apache-2.0 | JS side of the notification plugin. |
| `@tiptap/core` and `@tiptap/extension-*` | MIT | Rich-text editor (we use ~15 extensions). |
| `@tiptap/pm` | MIT | ProseMirror runtime bundled by Tiptap. |
| `@tiptap/starter-kit` | MIT | Default Tiptap node bundle. |
| `@tiptap/suggestion` | MIT | Mention / autocomplete plugin. |
| `codemirror` and `@codemirror/*` | MIT | Notes markdown editor (#138) — meta package + grammar / state / view / autocomplete sub-packages. |
| `@lezer/highlight` | MIT | Colours for headings, links and code in the notes editor. Already in the tree through `@codemirror/language`. |
| `@fontsource-variable/atkinson-hyperlegible-next` | OFL-1.1 | The font of the UI, bundled so that nothing is loaded from the network. |
| `@fontsource-variable/atkinson-hyperlegible-mono` | OFL-1.1 | Its fixed-width sibling, for fingerprints, tokens and code. |
| `marked` | MIT | Markdown → HTML renderer for the Notes preview pane (#138). |
| `dompurify` | MPL-2.0 OR Apache-2.0 | HTML sanitiser for inbound mail bodies. We can pick MPL or Apache; either way no licence pressure on our app. |
| `emojibase-data` (data only, not installed) | MIT | Names, search words and groups of the emojis. `ui/scripts/build-emoji-data.mjs` made the lists in `ui/src/lib/emoji/` from version 18.0.0; they are checked in and ship with the app. |
| `svelte-tiptap` | MIT | Svelte wrapper around Tiptap. |
| `@inlang/paraglide-js` | MIT | i18n compiler (#190). Generates per-locale message modules at build time; the runtime helper that ships in the bundle is a small selection-only function. |

### Build / type-check (`devDependencies`)

These run at build time but don't ship in the binary, so their licences
don't affect distribution. Still worth knowing what's in the toolchain:

| Package | Licence | Notes |
|---|---|---|
| `@skeletonlabs/skeleton` | MIT | Skeleton UI core. |
| `@skeletonlabs/skeleton-svelte` | MIT | Skeleton's Svelte adapter. |
| `@sveltejs/vite-plugin-svelte` | MIT | Vite ↔ Svelte glue. |
| `@tailwindcss/typography` | MIT | Tailwind prose plugin. |
| `@tailwindcss/vite` | MIT | Tailwind Vite integration. |
| `@tsconfig/svelte` | MIT | Stock TS config for Svelte. |
| `@types/dompurify` | MIT | TS types. |
| `@types/node` | MIT | TS types for Node. |
| `svelte` | MIT | Svelte compiler / runtime. |
| `svelte-check` | MIT | Type-check tool. |
| `tailwindcss` | MIT | CSS framework. |
| `typescript` | Apache-2.0 | TS compiler. |
| `vite` | MIT | Build tool / dev server. |
| `vitest` | MIT | Frontend unit-test runner (#295). Runs pure-function tests via `npm test`; not wired into CI yet — local-only smoke for now. |

---

## Runtime data feeds

Not a code dependency — **data** consumed at runtime. Each feed
needs the same kind of attention as a code dep when its licence
or terms change.

| Source | Licence | Notes |
|---|---|---|
| URLhaus by abuse.ch (`urlhaus-api.abuse.ch/v2/files/exports/<Auth-Key>/recent.csv`) | CC0-1.0 | Malicious-URL feed for the link-safety check (#165). Fetched once an hour over HTTPS with the user's own free abuse.ch Auth-Key (OS keychain; we never ship a key), stored in the machine-level `shared.db`. Public domain — no attribution clause forces redistribution semantics, but we still credit abuse.ch in the Settings UI as a goodwill gesture. |

---

## Distribution implications, summarised

| Distribution model | Permitted today | Why |
|---|---|---|
| Sell binaries, GitHub repo public | ✅ | GPL-3.0 binary + source available = compliant. |
| Free download from GitHub releases | ✅ | Same. |
| Bundle into a paid SaaS / hosted offering | ⚠️ | Allowed under GPL-3.0, but if we add an AGPL-3.0 dep we'd also have to expose source via the running service. |
| Closed-source proprietary fork | ❌ | GPL-3.0 from `rrule` blocks this. |
| Dual-licence under e.g. commercial + GPL | ❌ | Same. Would need to swap `rrule` for an MIT/Apache RRULE expander. |
| Ship in a closed-source company-internal tool only | ✅ | GPL-3.0's redistribution clause only triggers on distribution. Internal use is unrestricted. |

If at some point we want the option of relicensing Unkai to a
permissive licence (MIT / Apache / a commercial dual-licence), the
single hard blocker is `rrule`. It would need replacing — either by
forking it under a permissive licence (which is itself a GPL violation
unless the upstream rights-holders agree) or by writing / sourcing an
RFC 5545 expander under MIT / Apache. None of the other deps in the
tree force anything stronger than weak copyleft.
