#!/bin/sh
# Builds the desktop app for release, makes the Mac installer and checks it:
# the one way the dmg is made, on a Mac here and on GitHub (spec 04 WP1,
# WP4 to WP6). Prints the dmg's path.
#
#   sh packaging/macos/make-and-check-dmg.sh [<dist folder, default dist>]
#
# The dmg lands in <dist> only after its check passed.

set -eu

dist=${1:-dist}
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)

staged="$repo/target/dmg"
mkdir -p "$staged" "$dist"

built=$(sh "$repo/packaging/build-release.sh" wristband)
dmg=$(sh "$here/make-dmg.sh" "$built" "$staged")
sh "$here/check-dmg.sh" "$dmg" >&2
cp -f "$dmg" "$dist/"
echo "$(cd "$dist" && pwd)/$(basename "$dmg")"
