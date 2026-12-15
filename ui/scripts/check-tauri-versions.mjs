// Fail fast when the Tauri npm packages and Rust crates drift apart.
//
// `tauri build` refuses to bundle when an `@tauri-apps/*` package and
// its Rust crate are on different major.minor releases. Smoke never
// runs `tauri build` (bundling only happens on a `v*` tag), so a
// lockfile refresh that moves one side and not the other passes every
// PR check and then breaks the release build. v0.6.0's first tag hit
// exactly that. This script runs the same comparison in smoke.
//
// Pairs: `@tauri-apps/api` ↔ `tauri`, `@tauri-apps/plugin-<x>` ↔
// `tauri-plugin-<x>`. Versions come from the two lockfiles, i.e. what
// CI actually installs.
//
// Usage (from ui/): node scripts/check-tauri-versions.mjs

import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'

const uiDir = join(dirname(fileURLToPath(import.meta.url)), '..')

/** crate name → locked versions (a crate can appear more than once). */
function cargoVersions() {
  const lock = readFileSync(join(uiDir, '..', 'Cargo.lock'), 'utf8')
  const versions = new Map()
  for (const m of lock.matchAll(/^name = "([^"]+)"\r?\nversion = "([^"]+)"/gm)) {
    const list = versions.get(m[1]) ?? []
    list.push(m[2])
    versions.set(m[1], list)
  }
  return versions
}

/** `@tauri-apps/*` package → installed version, top-level only. */
function npmVersions() {
  const lock = JSON.parse(readFileSync(join(uiDir, 'package-lock.json'), 'utf8'))
  const out = new Map()
  for (const [path, info] of Object.entries(lock.packages ?? {})) {
    const m = /^node_modules\/(@tauri-apps\/(?:api|plugin-[a-z-]+))$/.exec(path)
    if (m) out.set(m[1], info.version)
  }
  return out
}

const majorMinor = (v) => v.split('.').slice(0, 2).join('.')

const crates = cargoVersions()
const mismatches = []
let checked = 0
for (const [pkg, npmVersion] of npmVersions()) {
  const crate = pkg === '@tauri-apps/api' ? 'tauri' : pkg.replace('@tauri-apps/plugin-', 'tauri-plugin-')
  const crateVersions = crates.get(crate)
  if (!crateVersions) continue // JS-only package with no Rust twin
  checked++
  if (!crateVersions.some((v) => majorMinor(v) === majorMinor(npmVersion))) {
    mismatches.push(`  ${crate} (${crateVersions.join(', ')}) : ${pkg} (${npmVersion})`)
  }
}

if (mismatches.length > 0) {
  console.error(
    'Tauri npm packages and Rust crates are on different major.minor releases;\n' +
      '`tauri build` will refuse to bundle. Align them (cargo update / npm install):\n' +
      mismatches.join('\n'),
  )
  process.exit(1)
}
console.log(`Tauri npm/Rust versions aligned (${checked} pairs checked).`)
