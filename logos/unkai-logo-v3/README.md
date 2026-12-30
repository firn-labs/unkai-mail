# Unkai Mail logo, version 3

A cloud rising out of an envelope. "Unkai" is the sea of clouds.

- `svg/<colour>/unkai.svg`: the quiet mark, all mail is read
- `svg/<colour>/unkai-lit.svg`: the cloud is lit, there is unread mail
- `png/<colour>/`: the same with 256 px, which the app embeds for the tray and the windows

The six colours belong to the six colours of the app (`ui/src/design/unkai-theme.css`):

| Folder | Tile | Quiet cloud |
|---|---|---|
| `unkai` | `#37568A` | `#BFD0EA` |
| `copper` | `#96481B` | `#F1CDB5` |
| `forest` | `#2F6B3C` | `#BEE0C5` |
| `ocean` | `#0D6B80` | `#B3DEE7` |
| `rose` | `#A83468` | `#F2C3D6` |
| `slate` | `#47525E` | `#CBD4DC` |

The lit cloud is `#F2B765` in every colour, the envelope is white. The tile has a corner radius of 22.5 % and the mark covers 80 % of it.

The icon of the installed app (`src-tauri/icons`) is the lit mark in `unkai`. For macOS it has the margin of 100 px at 1024 px that icons need there. `cargo tauri icon` makes all sizes from one PNG.

In the app the mark is drawn by `ui/src/lib/LogoMark.svelte`.
