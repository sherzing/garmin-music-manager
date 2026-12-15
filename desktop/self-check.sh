#!/bin/sh
# Runs the desktop app's self-check (spec 04 WA8) and prints what the page
# showed: the app opens its window against a simulated watch and a small
# library it makes itself, and exits 0 when the page came up.
#
#   sh desktop/self-check.sh <wristband program>
#
# Where there is no screen (Linux without DISPLAY and WAYLAND_DISPLAY) the
# app runs under a virtual one (xvfb-run).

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
exec "$bin" --self-check
