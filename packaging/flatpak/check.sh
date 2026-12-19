#!/usr/bin/env bash
# Install a bundle and check it from inside the sandbox (#604).
#
#   packaging/flatpak/check.sh Unkai-Mail_X.Y.Z_x86_64.flatpak
set -euo pipefail

bundle="${1:?usage: check.sh <bundle.flatpak>}"
app_id="io.github.firn_labs.unkai_mail"

flatpak install -y --noninteractive --reinstall "$bundle"

# The tray library is loaded with dlopen, so ldd on the binary alone
# would miss it.
flatpak run --command=sh "$app_id" -ec '
  for f in /app/bin/unkai-app /app/lib/libayatana-appindicator3.so.1 $(find /app/lib/Unkai-Mail -name "*.so"); do
    libs=$(ldd "$f")
    if echo "$libs" | grep "not found"; then
      echo "$f has missing libraries" >&2
      exit 1
    fi
  done
  test -x /app/bin/unkai-mail
  test -f "/app/share/metainfo/$FLATPAK_ID.metainfo.xml"
  grep -q "^Icon=$FLATPAK_ID$" "/app/share/applications/$FLATPAK_ID.desktop"
  grep -q "x-scheme-handler/mailto" "/app/share/applications/$FLATPAK_ID.desktop"
'
echo "bundle ok" >&2
