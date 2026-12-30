/**
 * Theme application helper.
 *
 * The Rust `AppSettings` struct stores two preferences:
 *   - `theme_name` — which Skeleton theme to use (cerberus, pine, …)
 *     OR a user-imported theme id (#132 tier 2).
 *   - `theme_mode` — `"system" | "light" | "dark"`
 *
 * This module turns those into the `data-theme` and `data-mode`
 * attributes on `<html>` that Skeleton's CSS variables and the
 * Tailwind `dark:` variant (overridden in `app.css`) react to.
 *
 * `system` mode means "follow the OS". We don't hand that string to
 * the CSS — instead this module reads `prefers-color-scheme` and sets
 * `data-mode="light"` or `"dark"` itself, then keeps doing so as the
 * OS preference changes. That way the CSS only ever has to look at a
 * concrete `light` / `dark` value and never branches on "system".
 *
 * Issue #132 adds tier-2 imported themes: a CSS file the user picked
 * via the Settings → Design "Import theme…" flow.  The backend hands
 * out its text, which goes into a `<style>` element — Skeleton's
 * variables match against `data-theme` regardless of where they come
 * from, so the rest of the app works unchanged.
 */

import * as api from './api'
import { m } from '../paraglide/messages'

export type ThemeMode = 'system' | 'light' | 'dark'

export interface ThemeOption {
  /** Skeleton theme slug for stock themes — matches the file name
      under `@skeletonlabs/skeleton/themes/<slug>.css`.  For custom
      themes (#132) this is the slug declared in the imported CSS's
      `[data-theme="…"]` selector. */
  id: string
  /** Human-readable label for the picker. */
  label: string
  /** One-line description shown next to the label so the user knows
      what they're picking without trying it first. */
  description: string
  /** True for tier-2 user-imported themes — drives the "Custom"
      tag and Remove button in the picker.  Stock themes leave this
      undefined. */
  custom?: boolean
}

/** The app's own themes: one design in six colours. */
export const UNKAI_THEMES: { id: string; label: () => string; color: string }[] = [
  { id: 'unkai', label: m.theme_color_unkai, color: '#37568a' },
  { id: 'unkai-copper', label: m.theme_color_copper, color: '#96481b' },
  { id: 'unkai-forest', label: m.theme_color_forest, color: '#2f6b3c' },
  { id: 'unkai-ocean', label: m.theme_color_ocean, color: '#0d6b80' },
  { id: 'unkai-rose', label: m.theme_color_rose, color: '#a83468' },
  { id: 'unkai-slate', label: m.theme_color_slate, color: '#47525e' },
]

export function isUnkaiTheme(id: string): boolean {
  return UNKAI_THEMES.some((t) => t.id === id)
}

/** The app icons.  The backend knows them by the same names (`tray.rs`). */
export const LOGO_STYLES: { id: string; label: () => string }[] = [
  { id: 'storm', label: m.settings_design_icon_storm },
  { id: 'dawn', label: m.settings_design_icon_dawn },
  { id: 'mint', label: m.settings_design_icon_mint },
  { id: 'sky', label: m.settings_design_icon_sky },
  { id: 'twilight', label: m.settings_design_icon_twilight },
  { id: 'copper', label: m.settings_design_icon_copper },
  { id: 'forest', label: m.settings_design_icon_forest },
  { id: 'midnight', label: m.settings_design_icon_midnight },
  { id: 'ocean', label: m.settings_design_icon_ocean },
  { id: 'rose', label: m.settings_design_icon_rose },
  { id: 'slate', label: m.settings_design_icon_slate },
  { id: 'sunset', label: m.settings_design_icon_sunset },
  { id: 'monochrome-black', label: m.settings_design_icon_monochrome_black },
  { id: 'monochrome-white', label: m.settings_design_icon_monochrome_white },
]

/** The Skeleton themes and what the picker says about them. */
const STOCK_DESCRIPTIONS: Record<string, () => string> = {
  cerberus: m.theme_description_cerberus,
  modern: m.theme_description_modern,
  pine: m.theme_description_pine,
  rose: m.theme_description_rose,
  vintage: m.theme_description_vintage,
  catppuccin: m.theme_description_catppuccin,
  concord: m.theme_description_concord,
  crimson: m.theme_description_crimson,
  fennec: m.theme_description_fennec,
  hamlindigo: m.theme_description_hamlindigo,
  legacy: m.theme_description_legacy,
  mint: m.theme_description_mint,
  mona: m.theme_description_mona,
  nosh: m.theme_description_nosh,
  nouveau: m.theme_description_nouveau,
  reign: m.theme_description_reign,
  rocket: m.theme_description_rocket,
  sahara: m.theme_description_sahara,
  seafoam: m.theme_description_seafoam,
  terminus: m.theme_description_terminus,
  vox: m.theme_description_vox,
  wintry: m.theme_description_wintry,
}

/**
 * Stock Skeleton themes available in every build (#132 tier 1).
 * Adding more is two steps:
 *   1. Add an `@import` for the theme in `app.css`.
 *   2. Add its description above.
 *
 * The label is the theme's own name, the same in every language.  The
 * description is a getter, so it is read in the current language and not
 * in the one that was set when this module loaded.
 */
export const STOCK_THEMES: ThemeOption[] = Object.entries(STOCK_DESCRIPTIONS).map(([id, describe]) => ({
  id,
  label: id[0].toUpperCase() + id.slice(1),
  get description() {
    return describe()
  },
}))

/** Live list of imported themes — refreshed by App.svelte after
 *  every `import_custom_theme` / `remove_custom_theme` IPC.  Empty in
 *  the popout windows. */
let customThemes: ThemeOption[] = []

/** Replace the runtime catalogue of imported themes. */
export function setCustomThemes(list: ThemeOption[]): void {
  customThemes = list.map((t) => ({ ...t, custom: true }))
}

/** The themes next to the app's own — stock first, then any
 *  user-imported ones flagged with `custom: true`. */
export function listThemes(): ThemeOption[] {
  return [...STOCK_THEMES, ...customThemes]
}

/** Back-compat shim — older callers read `THEMES` directly.  Proxy
 *  resolves to the live `listThemes()` snapshot on every access so
 *  imports don't need to refactor. */
export const THEMES = new Proxy([] as ThemeOption[], {
  get(_target, prop, _receiver) {
    const live = listThemes()
    return Reflect.get(live, prop, live)
  },
})

/** Fallback if a saved `theme_name` no longer exists in the live
    list (e.g. a removed custom theme, or a build downgrade). */
export const DEFAULT_THEME_ID = 'unkai'

const DARK_MEDIA = '(prefers-color-scheme: dark)'

const CUSTOM_STYLE_ID = 'unkai-custom-theme'

/** The latest `applyTheme` call, so a slow answer for an earlier one is
 *  dropped. */
let latestApply = 0

async function applyImportedTheme(id: string, call: number): Promise<void> {
  let css: string
  try {
    css = await api.settings.getCustomThemeCss({ id })
  } catch (e) {
    console.warn(`theme '${id}' can't be loaded`, e)
    if (call === latestApply) applyStockTheme(DEFAULT_THEME_ID)
    return
  }
  if (call !== latestApply) return
  let style = document.getElementById(CUSTOM_STYLE_ID)
  if (!style) {
    style = document.createElement('style')
    style.id = CUSTOM_STYLE_ID
    document.head.appendChild(style)
  }
  if (style.textContent !== css) style.textContent = css
  document.documentElement.dataset.theme = id
}

function applyStockTheme(id: string): void {
  document.getElementById(CUSTOM_STYLE_ID)?.remove()
  document.documentElement.dataset.theme = id
}

/**
 * Apply a theme + mode to the document. Idempotent — safe to call
 * on every settings change without diffing.
 *
 * An imported theme shows up a moment later, once its style sheet is
 * here.
 *
 * For `system` mode this resolves the OS preference once and writes
 * a concrete `light`/`dark` value. The matchMedia listener installed
 * by `installSystemModeListener` takes care of the live updates as
 * the OS preference flips later.
 */
export function applyTheme(name: string, mode: ThemeMode): void {
  const call = ++latestApply
  if (isUnkaiTheme(name) || STOCK_THEMES.some((t) => t.id === name)) applyStockTheme(name)
  else void applyImportedTheme(name, call)

  const concreteMode: 'light' | 'dark' =
    mode === 'system' ? (prefersDark() ? 'dark' : 'light') : mode
  document.documentElement.dataset.mode = concreteMode
}

/**
 * Subscribe to OS theme changes so `system` mode follows them live.
 * Returns an unsubscribe function. Caller owns the lifecycle — the
 * App-level `$effect` in `App.svelte` re-installs whenever the user
 * switches mode (tearing down the old listener for `light`/`dark`).
 *
 * For non-system modes this is a no-op subscription that just hands
 * back a no-op cleanup, so callers don't have to branch.
 */
export function installSystemModeListener(
  mode: ThemeMode,
  themeName: string,
): () => void {
  if (mode !== 'system' || !window.matchMedia) return () => {}

  const mql = window.matchMedia(DARK_MEDIA)
  const handler = () => applyTheme(themeName, 'system')
  mql.addEventListener('change', handler)
  return () => mql.removeEventListener('change', handler)
}

function prefersDark(): boolean {
  return !!window.matchMedia && window.matchMedia(DARK_MEDIA).matches
}
