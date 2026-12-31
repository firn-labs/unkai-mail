# Design handoff

For whoever changes the UI next, people and coding agents alike.

**The design is settled.** It was built in #750, adjusted in #751 and ships as 0.9.0. From here on the job is to keep it, not to improve it. New features get the look the app already has.

## What counts as the design

1. The app itself: `ui/src/design/` and the components that use it.
2. [`UI_CONVENTIONS.md`](UI_CONVENTIONS.md): tokens, blocks, type, spacing, motion, the shape of a view.
3. `docs/screenshots/`: what it looks like (English, dark mode).

An earlier mock-up of the redesign is **not** a reference. The app differs from it on purpose. Don't "restore" anything from a mock-up or from a version before #750.

## Rules for a change

- **Do what was asked, nothing around it.** A bug fix doesn't restyle the view it is in.
- **Copy before you invent.** Find the nearest view that does something similar and use its blocks.
- **Ask first** for any of these: a new colour, font, radius, shadow or animation; a change to `design/tokens.css`, `design/unkai-theme.css` or an existing `uk-*` block; a different layout of the shell or of a view; a new UI dependency.
- **A missing block** is added to `design/components.css` and `UI_CONVENTIONS.md` in the same PR.
- **Something looks off?** Say so and propose a fix. Don't just change it.
- **No design generators.** Don't run redesign, "polish" or theme-generating skills, plugins or tools on this app. They bring their own taste, and this app has one.

## Decided, don't reopen

| Decision | Where |
|---|---|
| The logo stays the one from before the redesign | `LogoMark.svelte`, `logos/` |
| With the line of the day switched off, the page reaches the bottom edge | `App.svelte` (`uk-app flat`) |
| Compose can be resized | `resizableCorner.ts` |
| One accent colour, and "Lantern" only for unread, today and now | `design/tokens.css` |
| Atkinson Hyperlegible for text and for monospace | `design/tokens.css` |

## Fixed once, don't break again

Each of these was a real bug. Check them after touching the file.

| Must stay true | File |
|---|---|
| Opening the calendar shows the current time without scrolling | `CalendarGrid.svelte` (`startAtNow`) |
| All buttons of the Compose footer stay visible in a narrow window; below 680 px the labels of Insert, Encrypt and Sign go away | `Compose.svelte` |
| The hover actions of a mail row cover only its first line, so the button that opens the thread stays clickable | `design/components.css` (`.uk-mr .uk-qa`) |
| On Windows nothing lies under the window buttons, also with an open dialog, at 140 % and in a narrow window | `design/components.css` (`--uk-win-w`, `--uk-win-h`) |
| The app icon choices are boxes of equal size, also with a long name | `SettingsView.svelte` |

## Where things are

| Area | Start here |
|---|---|
| Shell, top bar, line of the day | `App.svelte`, `TopBar.svelte`, `DayHorizon.svelte`, `DayPanel.svelte` |
| Window buttons on Windows | `WindowFrame.svelte`, `windowFrame.ts` |
| Mail | `Sidebar.svelte`, `MailList.svelte`, `MailView.svelte`, `Compose.svelte` |
| Calendar | `CalendarView.svelte`, `CalendarGrid.svelte`, `MiniMonth.svelte`, `EventEditor.svelte` |
| Notes, contacts, tasks (list and page) | `NotesView.svelte`, `ContactsView.svelte`, `TasksView.svelte` |
| Talk and files (table) | `TalkView.svelte`, `FilesView.svelte` |
| Settings | `SettingsView.svelte`, `SettingRow.svelte`, `SettingToggle.svelte` |
| First setup, lock screen, cloud scene | `WizardShell.svelte`, `LockScreen.svelte`, `CloudScene.svelte` |
| Shared controls | `Icon.svelte`, `Select.svelte`, `SearchInput.svelte`, `Badge.svelte` |

All of them are in `ui/src/`, the components in `ui/src/lib/`.

## Before the pull request

```bash
cd ui && npm test && npm run check && npm run build
```

`designRules.test.ts` and `nativeSelect.test.ts` fail on the most common ways to leave the design. They don't see everything, so also look at the change in the running app:

- [ ] Dark and light
- [ ] German and English (German texts are longer)
- [ ] A narrow window: below 900 px the left side is a drawer, below 700 px a view shows its list or its page
- [ ] Keyboard: focus is visible, menus and dialogs close with Escape
- [ ] Empty list, empty search result, loading and error state, where the view has them
- [ ] A screenshot in the pull request if anything visible changed
