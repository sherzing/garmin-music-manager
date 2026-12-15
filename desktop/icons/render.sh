#!/bin/sh
# Renders wristband.svg (the app's icon) to the PNG files beside it, at the
# sizes the Mac app (its .icns) and the Linux launcher need. The PNG files
# are kept in the repository, so a build needs no renderer; run this only
# when the drawing changes.
#
#   CHROME=<a Chromium or Chrome program> sh desktop/icons/render.sh
#
# A headless browser draws the SVG at each size on a clear background.

set -eu

chrome=${CHROME:?name a Chromium or Chrome program in CHROME}
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/wristband-icons.XXXXXX")
trap 'rm -rf "$work"' EXIT INT TERM

cp -f "$here/wristband.svg" "$work/"
for size in 16 24 32 48 64 128 256 512 1024; do
    printf '<!doctype html><html><body style="margin:0;background:transparent"><img src="wristband.svg" width="%s" height="%s" style="display:block"></body></html>' \
        "$size" "$size" >"$work/page.html"
    "$chrome" --headless --no-sandbox --hide-scrollbars \
        --default-background-color=00000000 --force-device-scale-factor=1 \
        --window-size="$size,$size" --screenshot="$here/wristband-$size.png" \
        "file://$work/page.html" >/dev/null 2>&1
    [ -s "$here/wristband-$size.png" ] || { echo "render: no picture at $size px" >&2; exit 1; }
done
echo "rendered: $(ls "$here" | grep -c '\.png$') PNG files in $here"
