#!/bin/sh
# Flatpak entry point (#604).
#
# The sandbox's /tmp is invisible to the rest of the system, but the
# notification icon and attachments opened in another app are handed
# over as paths to temp files.  This directory exists at the same path
# on both sides and is cleared at logout.
export TMPDIR="$XDG_RUNTIME_DIR/app/$FLATPAK_ID"
exec /app/bin/unkai-app "$@"
