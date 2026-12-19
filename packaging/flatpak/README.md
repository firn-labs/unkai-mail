# Flatpak

Unkai Mail as `io.github.firn_labs.unkai_mail`, served from our own signed
repository at https://firn-labs.github.io/packages/unkai/ (#604).

| File | Purpose |
|---|---|
| `io.github.firn_labs.unkai_mail.yml` | manifest; repacks the release `.deb` on the GNOME runtime |
| `unkai-mail.sh` | entry point in the sandbox; puts temp files where the host can read them |
| `metainfo.xml.in` | AppStream metadata, version and date filled in by `build.sh` |
| `build.sh` | `.deb` → single-file `.flatpak` bundle |
| `check.sh` | installs a bundle and checks libraries and exported files |

## How a release gets out

1. `release.yml` builds the installers, then calls `flatpak.yml`, which
   attaches `Unkai-Mail_X.Y.Z_x86_64.flatpak` to the draft release.
2. Publishing the release triggers `firn-labs/packages`. It imports the
   bundle, signs it with the packaging key and deploys the repository.

## Build locally

Needs `flatpak`, `flatpak-builder`, `git` and the Flathub remote:

```sh
gh release download vX.Y.Z -p '*_amd64.deb'
packaging/flatpak/build.sh Unkai-Mail_X.Y.Z_amd64.deb
packaging/flatpak/check.sh Unkai-Mail_X.Y.Z_x86_64.flatpak
flatpak run io.github.firn_labs.unkai_mail
```

In Docker, use `--privileged`.

## Maintenance

GNOME runtimes are supported for about a year. To move to a new one, change
`runtime-version` in the manifest, the container tag in `flatpak.yml` and
the `shared_modules` commit in `build.sh` together.

The code that adapts the app to the sandbox is in
`src-tauri/src/flatpak.rs`.

## Not on Flathub

Flathub's [generative AI policy](https://docs.flathub.org/docs/for-app-authors/requirements#generative-ai-policy)
(checked 2026-12-19) doesn't allow AI-generated or AI-assisted manifests, or
submission pull requests opened or written by AI tools. This manifest was
written with AI assistance, so **don't submit it there**. A Flathub
submission needs a manifest written by hand, and has to disclose the
AI-generated parts of the app.
