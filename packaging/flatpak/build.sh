#!/usr/bin/env bash
# Build a single-file Flatpak bundle from a release .deb (#604).
#
#   packaging/flatpak/build.sh Unkai-Mail_X.Y.Z_amd64.deb [out.flatpak]
#
# Needs flatpak, flatpak-builder, git and the `flathub` remote (the
# GNOME runtime + SDK are installed from there if missing).  The bundle
# is unsigned: firn-labs/packages signs the commit when it imports the
# bundle into the Flatpak repository.
set -euo pipefail

deb="$(realpath "${1:?usage: build.sh <Unkai-Mail_X.Y.Z_amd64.deb> [out.flatpak]}")"
version="$(basename "$deb" | sed -nE 's/^Unkai-Mail_(.+)_amd64\.deb$/\1/p')"
[ -n "$version" ] || { echo "can't read a version from $(basename "$deb")" >&2; exit 1; }
out="$(realpath -m "${2:-Unkai-Mail_${version}_x86_64.flatpak}")"

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
app_id="io.github.firn_labs.unkai_mail"
# https://github.com/flathub/shared-modules — bump by hand together
# with the runtime version in the manifest.
shared_modules="34add58f536223b780a3c9f077980cdaa51fc81f"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

cp "$here/$app_id.yml" "$here/unkai-mail.sh" "$here/../../LICENSE" "$here/../../License.md" "$work/"
cp "$deb" "$work/unkai-mail.deb"
sed -e "s/@VERSION@/$version/g" -e "s/@DATE@/$(date -u +%F)/g" \
  "$here/metainfo.xml.in" > "$work/metainfo.xml"

git init -q "$work/shared-modules"
git -C "$work/shared-modules" fetch -q --depth 1 \
  https://github.com/flathub/shared-modules "$shared_modules"
git -C "$work/shared-modules" checkout -q FETCH_HEAD

cd "$work"
flatpak-builder --disable-rofiles-fuse --install-deps-from=flathub \
  --repo=repo build "$app_id.yml"
flatpak build-bundle repo "$out" "$app_id" stable \
  --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo

echo "built $out (version $version)" >&2
