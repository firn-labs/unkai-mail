# Third-Party Licenses

Unkai Mail is licensed under [**GPL-3.0**](LICENSE). The compiled
binary bundles, statically links, or otherwise relies on the
third-party software listed below. Each item is governed by its
own license, reproduced or referenced inline.

This file is the **legal attribution document** — what we ship next
to the binary so each upstream's notice obligations are met. For the
broader discussion of what each licence type forces our distribution
model to look like (sell binaries / closed-source fork / dual-licence
options), see [SBOM.md](SBOM.md).

The full direct-dependency inventory is in [SBOM.md](SBOM.md); this
file groups the same packages by licence so that each notice block
applies to every package listed underneath it.

---

## Quick index

| Licence | Where it appears |
|---|---|
| [MIT](#mit-license) | most Rust crates, all UI runtime / dev deps |
| [Apache-2.0](#apache-license-20) | dual-licensed Rust crates, OpenSSL (vendored), TypeScript |
| [BSD-3-Clause](#bsd-3-clause-license) | SQLCipher (vendored), `subtle` |
| [bzip2-1.0.6](#bzip2-license) | libbz2-rs-sys (via pgp) |
| [ISC](#isc-license) | rustls, ring (parts) |
| [MPL-2.0](#mozilla-public-license-20) | webpki-roots, webpki-root-certs, dompurify |
| [GPL-3.0](#gnu-general-public-license-v3) | rrule (and Unkai itself) |
| [OFL-1.1](#sil-open-font-license-11) | the fonts of the UI, Atkinson Hyperlegible |
| [SQLite blessing](#sqlite-blessing-public-domain) | SQLite (inside the vendored SQLCipher, via `sqlcipher-src`) |
| [CC0-1.0](#cc0-10-runtime-data-feeds) (data only) | URLhaus malicious-URL feed (#165) |
| Multi-licence components | [ring](#ring-tls-crypto-provider) (ISC + MIT + OpenSSL) |

---

## MIT License

The following packages are distributed under the MIT License:

**Rust crates**: `tokio`, `serde`, `serde_json`, `thiserror`, `anyhow`,
`tracing`, `tracing-subscriber`, `reqwest`, `chrono`, `chrono-tz`,
`dirs`, `keyring`, `rusqlite`, `r2d2`, `r2d2_sqlite`, `getrandom`,
`open`, `hex`, `async-imap`, `futures`, `async-trait`, `tokio-rustls`,
`rustls-pki-types`, `rcgen`, `tokio-util`, `sha2`, `lettre`, `mail-parser`,
`mail-builder`, `encoding_rs`, `outlook-pst` (Microsoft, patched copy in
`vendor/outlook-pst`), `quick-xml`, `base64`, `aes-gcm`,
`pbkdf2`, `hmac`, `uuid`, `hickory-resolver`, `font-kit`, `pgp` (rpgp),
`rand`, `openssl-sys`, `foreign-types`, `zeroize`, `flate2`, `dom_query`,
`axum`, `tauri`,
`tauri-build`, `tauri-plugin-notification`, `tauri-plugin-dialog`,
`tauri-plugin-autostart`, `tauri-plugin-deep-link`,
`tauri-plugin-single-instance`, `tauri-plugin-updater`, `notify-rust`,
`tauri-winrt-notification`, `windows`.

**npm packages**: `@tauri-apps/api`, `@tauri-apps/plugin-autostart`,
`@tauri-apps/plugin-dialog`, `@tauri-apps/plugin-notification`,
`@tiptap/core` and every `@tiptap/extension-*`, `@tiptap/pm`,
`@tiptap/starter-kit`, `@tiptap/suggestion`,
`svelte-tiptap`, `codemirror`, `@codemirror/lang-markdown`,
`@codemirror/state`, `@codemirror/view`, `@codemirror/commands`,
`@codemirror/language`, `@codemirror/autocomplete`, `@lezer/highlight`,
`marked`,
`@skeletonlabs/skeleton`,
`@skeletonlabs/skeleton-svelte`, `@sveltejs/vite-plugin-svelte`,
`@tailwindcss/typography`, `@tailwindcss/vite`, `@tsconfig/svelte`,
`@types/dompurify`, `@types/node`, `@inlang/paraglide-js`,
`svelte`, `svelte-check`, `tailwindcss`, `vite`, `vitest`.

**Data**: the emoji lists in `ui/src/lib/emoji/`, made from
`emojibase-data` (Copyright (c) 2017-2019 Miles Johnson).

Several of these are dual-licensed `MIT OR Apache-2.0`; we list each
package only under its first applicable section here.

```
MIT License

Permission is hereby granted, free of charge, to any person obtaining
a copy of this software and associated documentation files (the
"Software"), to deal in the Software without restriction, including
without limitation the rights to use, copy, modify, merge, publish,
distribute, sublicense, and/or sell copies of the Software, and to
permit persons to whom the Software is furnished to do so, subject to
the following conditions:

The above copyright notice and this permission notice shall be
included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS
OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

The copyright notice for each individual package is preserved in its
upstream source repository and reproduced verbatim in the package's
`LICENSE` / `LICENSE-MIT` file as fetched by Cargo / npm during
build.

---

## Apache License 2.0

The following are available under Apache-2.0 (either exclusively or as
the alternate half of an `MIT OR Apache-2.0` dual-licence — we may
choose either, and choose Apache-2.0 here for transitive compatibility
with downstream consumers who require it):

**Rust crates**: `serde`, `thiserror`, `anyhow`, `reqwest`, `chrono`,
`chrono-tz`, `dirs`, `keyring`, `r2d2`, `r2d2_sqlite`, `getrandom`,
`open`, `hex`, `async-imap`, `futures`, `rustls`, `tokio-rustls`,
`rustls-pki-types`, `rcgen`, `mail-parser`, `base64`, `aes-gcm`,
`pbkdf2`, `hmac`, `uuid`, `hickory-resolver`, `font-kit`,
`pgp` (rpgp), `rand`, `openssl`, `foreign-types`, `zeroize`, `flate2`, `rmcp`, `tauri`,
`tauri-build`,
`tauri-plugin-notification`, `tauri-plugin-dialog`,
`tauri-plugin-autostart`, `tauri-plugin-deep-link`,
`tauri-plugin-single-instance`, `tauri-plugin-updater`, `notify-rust`,
`tauri-winrt-notification`, `windows`.

**Vendored libraries**: OpenSSL (statically linked through
`rusqlite`'s `bundled-sqlcipher-vendored-openssl` feature for the
SQLCipher build, and through the `openssl` crate's `vendored` feature
for the S/MIME / CMS path added in #338).

**npm packages**: `dompurify` (alternate half of `MPL-2.0 OR
Apache-2.0`), `typescript`.

The full Apache License 2.0 text is reproduced at:
<https://www.apache.org/licenses/LICENSE-2.0.txt>

Apache-2.0 requires:
- Reproduction of the licence and any `NOTICE` file from the
  upstream package alongside the binary.
- Preservation of all copyright, patent, trademark, and attribution
  notices.
- Marking modified files with a "Modified by" notice.

When we ship a binary bundle, this `License.md` file together with
each upstream's preserved `LICENSE` / `NOTICE` text inside its source
package satisfies the reproduction requirement.

---

## BSD-3-Clause License

**Rust crates**: `subtle` (constant-time comparison for the MCP
bearer-token check, #438; copyright (c) 2016-2017 Isis Agora
Lovecruft and Henry de Valence). The licence text below is the
same BSD-3-Clause template with the respective copyright holder
substituted; `subtle`'s full notice ships in its Cargo source
package as fetched at build time.

**Vendored library**: SQLCipher Community Edition — statically linked
into the binary via `rusqlite`'s
`bundled-sqlcipher-vendored-openssl` feature. Provides the encrypted
local mail cache.

```
Copyright (c) Zetetic LLC. All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

1. Redistributions of source code must retain the above copyright
   notice, this list of conditions and the following disclaimer.
2. Redistributions in binary form must reproduce the above copyright
   notice, this list of conditions and the following disclaimer in the
   documentation and/or other materials provided with the
   distribution.
3. Neither the name of the copyright holder nor the names of its
   contributors may be used to endorse or promote products derived
   from this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

The Unkai Mail project is not affiliated with or endorsed by Zetetic
LLC. Per clause 3 of the BSD-3-Clause licence, we do not use Zetetic's
name to promote Unkai.

---

## bzip2 License

**Rust crates**: `libbz2-rs-sys` (the pure-Rust bzip2 implementation
reached transitively via `bzip2` → `pgp`, which uses it for OpenPGP
compressed-data packets).

A permissive BSD-style licence (`bzip2-1.0.6` on SPDX) — same shape as
the 4-clause BSD with attribution, no-misrepresentation, and
no-endorsement clauses. No copyleft, no commercial restriction; we just
preserve the notice below.

```
This program, the associated library "libbzip2", and all documentation,
are Copyright (C) 1996-2021 Julian R Seward, Copyright (C) 2019-2020
Federico Mena Quintero, and Copyright (C) 2021 Micah Snyder. The Rust
translation "libbzip2-rs" is Copyright (C) 2024-2025 Trifecta Tech
Foundation and contributors. All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions
are met:

1. Redistributions of source code must retain the above copyright
   notice, this list of conditions and the following disclaimer.

2. The origin of this software must not be misrepresented; you must
   not claim that you wrote the original software. If you use this
   software in a product, an acknowledgment in the product
   documentation would be appreciated but is not required.

3. Altered source versions must be plainly marked as such, and must
   not be misrepresented as being the original software.

4. The name of the author may not be used to endorse or promote
   products derived from this software without specific prior written
   permission.

THIS SOFTWARE IS PROVIDED BY THE AUTHOR ``AS IS'' AND ANY EXPRESS OR
IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR ANY DIRECT,
INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
(INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION)
HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT,
STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING
IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
POSSIBILITY OF SUCH DAMAGE.

Julian Seward, jseward@acm.org
```

---

## ISC License

**Rust crates**: `rustls` (alternate half of `Apache-2.0 OR ISC OR
MIT`).

The ISC licence is functionally identical to the simplified BSD /
MIT permissive model with abbreviated wording.

```
Permission to use, copy, modify, and/or distribute this software for
any purpose with or without fee is hereby granted, provided that the
above copyright notice and this permission notice appear in all
copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL
WARRANTIES WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED
WARRANTIES OF MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE
AUTHOR BE LIABLE FOR ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL
DAMAGES OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR
PROFITS, WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER
TORTIOUS ACTION, ARISING OUT OF OR IN CONNECTION WITH THE USE OR
PERFORMANCE OF THIS SOFTWARE.
```

---

## Mozilla Public License 2.0

The following are governed by MPL-2.0:

- **`webpki-roots`** (Rust crate) — Mozilla's curated list of trusted
  root CAs, bundled into the rustls trust store. Source:
  <https://github.com/rustls/webpki-roots>
- **`webpki-root-certs`** (Rust crate) — the same Mozilla root CA list
  as `webpki-roots`, but as full self-signed DER certificates, fed into
  an OpenSSL `X509Store` for S/MIME signature chain validation (#338).
  Source: <https://github.com/rustls/webpki-roots>
- **`dompurify`** (npm package) — HTML sanitiser used by the mail
  reader. Available as `MPL-2.0 OR Apache-2.0`; we honour the MPL-2.0
  obligations as the more conservative choice. Source:
  <https://github.com/cure53/DOMPurify>

MPL-2.0 is **file-level weak copyleft**. Modifications to MPL-licensed
*files* must be released under MPL, but new files we add ourselves
stay under our own licence. We do not modify any of these
dependencies — we consume them as published — so we do not generate
any source obligations beyond preserving the original licence headers,
which Cargo / npm already do at install time.

If you ship a binary built from this repository, you must:
- Make the source of the MPL-licensed files available on request.
- Preserve every copyright notice in the upstream source archive.

The full MPL-2.0 text is at: <https://www.mozilla.org/en-US/MPL/2.0/>

---

## GNU General Public License v3

- **`rrule`** (Rust crate) — RFC 5545 recurrence-rule expansion engine,
  used by `unkai-caldav` to materialise recurring calendar events
  into concrete occurrences. Source:
  <https://github.com/fmeringdal/rust-rrule>
- **Unkai Mail itself** is licensed under GPL-3.0 (see [LICENSE](LICENSE)
  in the repository root). The presence of `rrule` in the dependency
  tree is the load-bearing reason — every binary we distribute must be
  accompanied by source under GPL-3.0 or a compatible licence.

GPL-3.0 is **strong viral copyleft**. Distributing a binary that
links to GPL-3.0 code requires:
- Distributing the complete corresponding source, or making it
  available via a written offer that any recipient can act on for at
  least three years. Our public GitHub repository at
  <https://github.com/firn-labs/unkai-mail> serves as that
  availability.
- Preserving copyright notices.
- Licensing any work that combines with GPL-3.0 code under GPL-3.0
  itself.

The full GPL-3.0 text is in the repository root [LICENSE](LICENSE)
file and at <https://www.gnu.org/licenses/gpl-3.0.txt>.

---

## SIL Open Font License 1.1

**npm packages**: `@fontsource-variable/atkinson-hyperlegible-next`,
`@fontsource-variable/atkinson-hyperlegible-mono` (the fonts of the UI,
unchanged).

```
Copyright 2020-2024 The Atkinson Hyperlegible Next Project Authors (https://github.com/googlefonts/atkinson-hyperlegible-next)
Copyright 2020-2024 The Atkinson Hyperlegible Mono Project Authors (https://github.com/googlefonts/atkinson-hyperlegible-next-mono)

This Font Software is licensed under the SIL Open Font License, Version 1.1.
This license is copied below, and is also available with a FAQ at:
https://openfontlicense.org


-----------------------------------------------------------
SIL OPEN FONT LICENSE Version 1.1 - 26 February 2007
-----------------------------------------------------------

PREAMBLE
The goals of the Open Font License (OFL) are to stimulate worldwide
development of collaborative font projects, to support the font creation
efforts of academic and linguistic communities, and to provide a free and
open framework in which fonts may be shared and improved in partnership
with others.

The OFL allows the licensed fonts to be used, studied, modified and
redistributed freely as long as they are not sold by themselves. The
fonts, including any derivative works, can be bundled, embedded, 
redistributed and/or sold with any software provided that any reserved
names are not used by derivative works. The fonts and derivatives,
however, cannot be released under any other type of license. The
requirement for fonts to remain under this license does not apply
to any document created using the fonts or their derivatives.

DEFINITIONS
"Font Software" refers to the set of files released by the Copyright
Holder(s) under this license and clearly marked as such. This may
include source files, build scripts and documentation.

"Reserved Font Name" refers to any names specified as such after the
copyright statement(s).

"Original Version" refers to the collection of Font Software components as
distributed by the Copyright Holder(s).

"Modified Version" refers to any derivative made by adding to, deleting,
or substituting -- in part or in whole -- any of the components of the
Original Version, by changing formats or by porting the Font Software to a
new environment.

"Author" refers to any designer, engineer, programmer, technical
writer or other person who contributed to the Font Software.

PERMISSION & CONDITIONS
Permission is hereby granted, free of charge, to any person obtaining
a copy of the Font Software, to use, study, copy, merge, embed, modify,
redistribute, and sell modified and unmodified copies of the Font
Software, subject to the following conditions:

1) Neither the Font Software nor any of its individual components,
in Original or Modified Versions, may be sold by itself.

2) Original or Modified Versions of the Font Software may be bundled,
redistributed and/or sold with any software, provided that each copy
contains the above copyright notice and this license. These can be
included either as stand-alone text files, human-readable headers or
in the appropriate machine-readable metadata fields within text or
binary files as long as those fields can be easily viewed by the user.

3) No Modified Version of the Font Software may use the Reserved Font
Name(s) unless explicit written permission is granted by the corresponding
Copyright Holder. This restriction only applies to the primary font name as
presented to the users.

4) The name(s) of the Copyright Holder(s) or the Author(s) of the Font
Software shall not be used to promote, endorse or advertise any
Modified Version, except to acknowledge the contribution(s) of the
Copyright Holder(s) and the Author(s) or with their explicit written
permission.

5) The Font Software, modified or unmodified, in part or in whole,
must be distributed entirely under this license, and must not be
distributed under any other license. The requirement for fonts to
remain under this license does not apply to any document created
using the Font Software.

TERMINATION
This license becomes null and void if any of the above conditions are
not met.

DISCLAIMER
THE FONT SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO ANY WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT
OF COPYRIGHT, PATENT, TRADEMARK, OR OTHER RIGHT. IN NO EVENT SHALL THE
COPYRIGHT HOLDER BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY,
INCLUDING ANY GENERAL, SPECIAL, INDIRECT, INCIDENTAL, OR CONSEQUENTIAL
DAMAGES, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
FROM, OUT OF THE USE OR INABILITY TO USE THE FONT SOFTWARE OR FROM
OTHER DEALINGS IN THE FONT SOFTWARE.
```

---

## SQLite blessing (public domain)

SQLite, compiled into our binary as part of the vendored SQLCipher
(`sqlcipher-src`, via `rusqlite`'s `bundled-sqlcipher-vendored-openssl`
feature), is dedicated to the public domain. Since SQLCipher 4.20 the
`sqlcipher-src` crate declares this with the SPDX id `blessing`. It
imposes no reproduction or notice obligation and no copyleft. The
blessing that replaces a licence notice in SQLite's source:

> May you do good and not evil.
> May you find forgiveness for yourself and forgive others.
> May you share freely, never taking more than you give.

---

## CC0-1.0 (runtime data feeds)

The link-safety check (#165) consumes the **URLhaus** malicious-URL
feed published by [abuse.ch](https://urlhaus.abuse.ch/), downloaded
with each user's own free abuse.ch Auth-Key. The data
itself is dedicated to the public domain under
[CC0-1.0](https://creativecommons.org/publicdomain/zero/1.0/) — no
attribution clause forces redistribution semantics, and no
copyleft pressure spreads to the rest of Unkai. We still credit
abuse.ch in the Settings UI as a goodwill gesture: the project
runs on community contributions and a visible "powered by" link
helps them keep funding the work.

The CC0-1.0 dedication does not impose any reproduction or notice
obligation. Reproduced here for completeness:

> CC0 1.0 Universal — The person who associated a work with this
> deed has dedicated the work to the public domain by waiving all
> of his or her rights to the work worldwide under copyright law,
> including all related and neighboring rights, to the extent
> allowed by law.

Full text: <https://creativecommons.org/publicdomain/zero/1.0/legalcode>

---

## ring (TLS crypto provider)

`ring` is the cryptographic primitives library backing `rustls` (our
TLS implementation). It carries a custom multi-licence notice:

> ISC-style license with portions under Apache-2.0, BSD-style, and the
> OpenSSL Project's licence (the latter inherited from BoringSSL
> code).

The full notice is reproduced in the `ring` source archive at
<https://github.com/briansmith/ring/blob/main/LICENSE> and is shipped
inside the package's source distribution. By transitively including
all the constituent licences (ISC / BSD / Apache-2.0 / OpenSSL / SSLeay)
we satisfy the attribution obligation; none of these licences are
copyleft, so they impose no licence pressure on Unkai beyond
attribution preservation.

---

## How attribution is shipped

For source distribution (this repository) the relevant licence text
travels with each package's source under `~/.cargo/registry/src/...`
or `node_modules/...` after `cargo build` / `npm install`. No
additional bundling is required.

For binary releases (`cargo tauri build`), this `License.md` file
plus the per-package licences extracted by Cargo / npm at build time
are bundled inside the installer's `licenses/` directory (TODO when
the release pipeline is set up). The combined result satisfies every
upstream's reproduction-of-notice requirement.

---

## Updating this file

Whenever a dependency is added, removed, or upgraded:

1. Update [SBOM.md](SBOM.md) (the inventory + marketing-implications
   document — see the maintenance rule there).
2. Update this file: add the package to the appropriate licence
   section above, or create a new section if the licence isn't
   represented yet.
3. If the new dependency introduces a stronger copyleft licence than
   what's already present (e.g. AGPL-3.0), surface that as a project-
   level decision before merging — it changes our distribution model.
