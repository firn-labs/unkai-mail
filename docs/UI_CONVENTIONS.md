# Unkai UI Conventions — the hard rules

**Audience:** AI agents and human contributors touching anything under `ui/src/`.
**Changing something?** [`DESIGN_HANDOFF.md`](DESIGN_HANDOFF.md) says what is settled and when to ask first.  
**Status:** Authoritative for everything you can see. When this document and existing code disagree, this document wins. `CLAUDE.md` has the behaviour: menus, anchoring, dismissal, saving.

Read this before writing or editing any Svelte component. The companion spec for icons is [`icons/ICON_DESIGN_REFERENCE.md`](../icons/ICON_DESIGN_REFERENCE.md).

> **Rule 0 — Consistency beats improvement.** Before styling anything, find the block for it in `ui/src/design/components.css` and the nearest view that uses it, and copy that. If a new pattern is needed, add it there and here first, then use it.

## The design in one paragraph

*Unkai* is a sea of clouds. The window is quiet, in blue-grey (`chrome`), and one page (`sheet`) lies on it. The top bar holds the areas as icons, the open one as a tab that is part of the page (`uk-tab`), the left side what belongs to the open tab, the bottom edge the day: meetings, due tasks and reminders of today on one line. Who prefers it can have the day at the right of the mail instead, as the calendar shows it (`uk-day`). There is one accent colour, used for the main button and the selection, and one warm colour, "Lantern", for what is new and for now. The picture of mountain and clouds appears where there is nothing to read: no mail open, start, lock, setup. Text is Atkinson Hyperlegible, made to be easy to read.

## Where it is defined

| File | What is in it |
|---|---|
| `design/tokens.css` | Every colour, font and curve as `--uk-*`, mixed from the scales of the active Skeleton theme, and the same as Tailwind colours (`bg-sheet`, `text-muted`) |
| `design/unkai-theme.css` | The app's own themes (`unkai`, `unkai-copper`, …) with exact values |
| `design/components.css` | The blocks: buttons, fields, rows, lists, menus, dialogs, settings, tables |
| `design/scene.css` | The mountain and the clouds (`CloudScene`) |

The blocks are in the layer `components`, so a Tailwind utility at the call site wins. Use utilities for layout (width, gap, alignment), not to change the look of a block.

## Hard rules

### 1. Colour: tokens only

- Use `--uk-*` tokens or their Tailwind names: `chrome`, `sheet`, `ink`, `ink2`, `muted`, `line`, `accent-text`, `new`, `ok`, `warn`, `err` and their `-bg`. Never a hex value, never a Tailwind palette name (`red-500`), and no `surface-*` / `primary-*` steps in a component: every theme, also an imported one, has to work.
- `muted` is the weakest text. Nothing goes below it.
- The accent (`--uk-acc`) is for the main action, the selection and focus. "Lantern" (`--uk-new`) is for unread, for today and for the line that shows now. Neither is decoration.
- `ok`, `warn` and `err` mean something. A colour never carries a meaning alone: there is an icon or a word next to it.
- No gradients outside `scene.css`, no glow, no transparency with blur.
- Literal colours are right where the user or a server chose them (calendars, lists), in the logo tiles, in mail and invitation cards, and in `FileTypeIcon`, where the colour stands for the kind of file.

### 2. Surfaces

- Three levels: `chrome` for the window, `sheet` for the page on it, `--uk-raised` for a quiet area inside the page. No card inside a card.
- What floats uses `.uk-menu` (menus, pickers), `.uk-dlg` in `.uk-veil.dim` (dialogs) or `.uk-toast`, the corner button `.uk-fab`, and the bar of a selection `.uk-sel`. They bring their shadow; nothing else has one.
- Lines are `--uk-line`, drawn as an inset shadow or by the block. A border around a whole area is `.uk-card`, used for an account in the settings and similar.
- HTML mail lies on `.uk-paper` when it is shown on white.

### 3. Radius

The blocks set it: dialogs 16, pages and cards 14, menus 13, notes 11, rows 10, buttons and fields 9, small things 4–8. In a utility use `rounded-lg` for a small area and `rounded-full` for a round one.

### 4. Type

- 14 px with 20 px line height is the text of the app, `.uk-sm` (13 px) the second line, `text-xs` the smallest. A mail is read at 16 px (`.uk-body`).
- Titles are `.uk-h2`. Inside a view there is one.
- Weight 400 for text, 600 for what is unread, selected or a title. No capitals as a style, no wide spacing.
- `.uk-mono` is for fingerprints, addresses of servers, tokens and keys.
- Figures below each other use `tabular-nums`.

### 5. Buttons

| Class | For |
|---|---|
| `uk-btn pri` | The one main action of a view or dialog. Says what happens ("Send", "New event") |
| `uk-btn` | Every other button with a text |
| `uk-btn q` | Quiet: Cancel, and actions in a bar |
| `uk-btn dng` | Deletes or removes |
| `uk-ib t` | Icon only, with `title` and `aria-label`. For actions everybody knows from the icon, and next to others of their kind |
| `uk-sel` | The actions for several selected rows, icon only, at the lower edge of the list (`SelectionBar.svelte`). The header and the filters of the list stay as they are. The list gets `uk-sel-room`. In a narrow list only the number is left of the text; an icon more has to fit at 280 px |
| `uk-fab` | The main action of a page, icon only, in the lower right corner of its `uk-sheet`. The mail view has one ("Compose"), because Compose opens there |

`sml` makes a text button smaller, for settings and rows. While something runs, the icon becomes `loading` and the button stays as wide as it is. In a dialog the buttons are at the right, Cancel first; a question before deleting is `DeleteDialog.svelte`. `dng` is never combined with `pri`. A disabled button is grey and doesn't react to the pointer; the blocks do that. A dangerous action is never the default: the safe one is `pri` (see the dialog for dangerous links).

### 6. Fields

- `uk-fld` for a field with a frame, `uk-bare` for one that is part of a page (title of a note, subject of a mail). `uk-lab` puts the label above it. A label is always visible, a placeholder is only an example.
- `Select` for every dropdown, `DateField`, `TimeField` and `DateTimeField` for dates and times, `EmojiPicker` for emojis, `PasswordInput` for passwords, `uk-cb` / `uk-rb` / `uk-sw` for boxes, radios and switches, `uk-seg` for two to four choices that are always visible.
- A mistake is shown at the field or in `.uk-note.err` above the buttons, never only in a message that goes away.

### 7. Notes and empty places

- `.uk-note` says something about what is on screen, with an icon, a text (`.uk-tx`) and at most two buttons. `err`, `warn` and `ok` change the colour.
- An empty list says whether there is nothing yet or whether the search found nothing. Two texts, two branches.
- No emoji, no exclamation marks.
- A small status on a row or a title is a `Badge`.

### 8. Icons

- Every icon comes from `Icon.svelte` (24×24, line 1.6, round ends, `currentColor`): 18 px next to text, 16 px in small buttons. Characters such as `✕` or `▸` are not icons, and neither are emoji. An emoji is only right where the user picked it for a folder, list, account or profile.
- The logo is `LogoMark`. It shows the app icon the user picked.

### 9. Motion

- 140 ms with `--uk-ease` for colours, and named properties only. Never `transition-all`, never a size that animates. The one exception is the name of the open tab at the top (`uk-tab-l`), or the other tabs would jump.
- What the user opens may fade in. Nothing moves on its own, except what is running.
- `prefers-reduced-motion` switches all of it off.

### 10. Space and size

- Steps of 4 px. Rows are 32–36 px high, rows with two lines 56 px, the click area of an icon button at least 30 px.
- The app has to work in a narrow window too. Below 900 px the left side becomes a drawer behind the menu button (`uk-only-s`), below 700 px a view shows its list or its page, not both. The day at the right of the mail (`uk-day`) needs more room and is a drawer below 1330 px (`uk-only-d`).
- These widths are what is left at the interface size the user picked. Write `:where([data-narrow~='900']) { … }` in `components.css` (`watchNarrow` in `uiScale.ts` sets it), not `@media (max-width: …)`, which only knows the window.

### 11. The window buttons on Windows

- On Windows the app has no system title bar. `WindowFrame.svelte` (`uk-win`) draws minimise, maximise and close in the upper right corner of every window, over dialogs too. `main.ts` mounts it; no view does. A button takes clicks over its whole height, its hover is as large as at `uk-ib`.
- `--uk-win-w` and `--uk-win-h` are the room it takes, and 0 on macOS and Linux. Whatever reaches the upper edge of the window without being below the top bar keeps clear of it, as `uk-veil` and `WizardShell` do.
- A dialog with a height of its own is limited by `--uk-dlg-h`: `max-h-[min(80vh,var(--uk-dlg-h))]`. `100vh` alone is too much when the interface is enlarged; `--uk-h` is the real height.
- The free area of the top bar moves the window (`dragRegion` in `windowFrame.ts`). Where there is no top bar, or a dialog lies over it, `uk-win-drag` does. A popout has a strip of 40 px above its content for it, so its root is `h-full`, never `h-screen`.
- The top bar has less room than the window, so its rules ask `data-narrow-bar` instead of `data-narrow`.

## The shape of a view

```svelte
<aside class="uk-side">            <!-- main button (in mail it is the uk-fab), then rows -->
  <button class="uk-btn pri">…</button>
  <button class="uk-nr" aria-current={…}>…</button>
  <div class="uk-nh">Heading <button class="uk-ib t">+</button></div>
</aside>
<main class="uk-sheet">            <!-- "uk-rd" while something is open -->
  <section class="uk-list">        <!-- uk-lh with title and actions, uk-scr with the rows -->
  <article class="uk-read">        <!-- uk-bar with actions, then the content -->
</main>
```

A view with a table instead of a list has `uk-bar`, then `uk-scr uk-tw` with a `table.uk-tb`. Notes, contacts and tasks are the references for the first shape, Talk and files for the second.

Settings are `uk-set` sections made of `SettingRow` and `SettingToggle`: name and one short sentence at the left, the control at the right. What belongs to a switch is only there while the switch is on.

## Grep-able ban list

If any of these matches inside `ui/src/` (tests and the exemptions above aside), it's a violation. `designRules.test.ts` and `nativeSelect.test.ts` in `ui/src/lib/` check it; keep them in step with this list:

```
bg-gradient- | bg-linear- | bg-clip-text | transition-all | hover:scale- | backdrop-blur
rounded-md | rounded-3xl | uppercase (but `first-letter:uppercase` is fine) | tracking-wide
(bg|text|border|ring)-(red|blue|green|purple|violet|indigo|pink|rose|cyan|sky|slate|emerald|orange|yellow|gray|zinc|neutral|stone|amber|lime|teal|fuchsia)-
(bg|text|border|ring)-(surface|primary|secondary|tertiary|success|warning|error)-[0-9]
<select | preset- | glass-
```
