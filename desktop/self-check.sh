#!/bin/sh
# Runs the desktop app's self-check (spec 04 WA8) and prints what the page
# showed: the app opens its window against a simulated watch and a small
# library it makes itself, and exits 0 when the page came up.
#
#   sh desktop/self-check.sh <wristband program>
#
# Where there is no screen (Linux without DISPLAY and WAYLAND_DISPLAY) the
# app runs under a virtual one (xvfb-run). A Mac that gives this user no
# screen (its login window is up, or the user is not the one at its screen)
# cannot open a window at all: the check says so and stops.

set -eu

bin=${1:?usage: self-check.sh <wristband program>}
[ -x "$bin" ] || { echo "self-check: no program at $bin" >&2; exit 1; }

if [ "$(uname -s)" = Linux ] && [ -z "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
    command -v xvfb-run >/dev/null 2>&1 || {
        echo "self-check: there is no screen here and no xvfb-run to stand in for one" >&2
        exit 1
    }
    exec xvfb-run -a "$bin" --self-check
fi
if [ "$(uname -s)" = Darwin ]; then
    # Only a clear "0" stops the check; if the question itself fails, go on.
    screens=$(osascript -l JavaScript -e 'ObjC.import("AppKit"); $.NSScreen.screens.count' 2>/dev/null || true)
    if [ "$screens" = 0 ]; then
        echo "self-check: this Mac gives this user no screen (its login window is up, or someone else is at its screen), so the window cannot open. Log in at the Mac's screen and run this again." >&2
        exit 1
    fi
fi
exec "$bin" --self-check
