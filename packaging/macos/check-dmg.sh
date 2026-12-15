#!/bin/sh
# Checks a Wristband dmg against spec 04: what it holds (WP1, WP4), that the
# program holds no path of the computer that built it (WP5), and that the
# app, copied out of the dmg as an install would, opens its window and shows
# the page (WP6, the self-check).
#
#   sh packaging/macos/check-dmg.sh <dmg>
#
# Needs macOS. Exits 0 when everything holds, else 1 with the first thing
# that does not.

set -eu

dmg=${1:?usage: check-dmg.sh <dmg>}
fail() { echo "check-dmg: $*" >&2; exit 1; }

[ "$(uname -s)" = Darwin ] || fail "a dmg is checked on macOS"
[ -f "$dmg" ] || fail "no dmg at $dmg"
case $(basename "$dmg") in
    Wristband-*-macos-arm64.dmg) ;;
    *) fail "the dmg should be named Wristband-<version>-macos-arm64.dmg, not $(basename "$dmg")" ;;
esac
version=$(basename "$dmg" | sed 's/^Wristband-\(.*\)-macos-arm64\.dmg$/\1/')

work=$(mktemp -d "${TMPDIR:-/tmp}/wristband-check.XXXXXX")
mount="$work/volume"
mkdir -p "$mount" "$work/Applications"
attached=no
tidy() {
    [ "$attached" = yes ] && hdiutil detach "$mount" -quiet 2>/dev/null || true
    rm -rf "$work"
}
trap tidy EXIT INT TERM

hdiutil attach "$dmg" -nobrowse -readonly -mountpoint "$mount" >/dev/null || fail "the dmg does not open"
attached=yes

app="$mount/Wristband.app"
[ -d "$app" ] || fail "the dmg holds no Wristband.app"
[ -L "$mount/Applications" ] && [ "$(readlink "$mount/Applications")" = /Applications ] \
    || fail "the dmg holds no link to /Applications"

plist="$app/Contents/Info.plist"
value() { /usr/libexec/PlistBuddy -c "Print :$1" "$plist" 2>/dev/null || true; }
[ "$(value CFBundleName)" = Wristband ] || fail "the app is not named Wristband"
[ "$(value CFBundleShortVersionString)" = "$version" ] \
    || fail "the app says version $(value CFBundleShortVersionString), the dmg's name says $version"
[ "$(value NSAppTransportSecurity:NSAllowsLocalNetworking)" = true ] \
    || fail "the app does not allow itself plain connections to this computer"
[ -z "$(value NSAppTransportSecurity:NSAllowsArbitraryLoads)" ] \
    || fail "the app allows itself plain connections to anywhere"

resources="$app/Contents/Resources"
[ -s "$resources/$(value CFBundleIconFile).icns" ] || fail "the app has no icon"
[ -s "$resources/LICENSE.txt" ] || fail "the app carries no licence"
grep -q "^option-ext " "$resources/THIRD-PARTY-LICENSES.txt" 2>/dev/null \
    || fail "the app carries no third-party licence notices"
[ "$(sed -n 1p "$resources/VERSION")" = "$version" ] || fail "VERSION does not say $version"
commit=$(sed -n 's/^commit //p' "$resources/VERSION")
[ -n "$commit" ] || fail "VERSION names no commit"

program="$app/Contents/MacOS/$(value CFBundleExecutable)"
[ -x "$program" ] || fail "the app holds no program"
[ "$(lipo -archs "$program")" = arm64 ] || fail "the program is not built for arm64"
left=$(grep -a -c -E "/Users/|/home/" "$program" || true)
[ "$left" = 0 ] || fail "the program holds a home path in $left places"
codesign --verify --strict "$app" 2>/dev/null || fail "the app's signature does not hold"

# As an install does: the app is copied out, the dmg is put away, then it runs.
cp -R "$app" "$work/Applications/"
hdiutil detach "$mount" -quiet
attached=no
seen=$("$work/Applications/Wristband.app/Contents/MacOS/wristband" --self-check 2>"$work/self-check.err") || {
    cat "$work/self-check.err" >&2
    fail "the self-check failed from the installed app"
}
echo "$seen" | grep -q '"window":"Wristband"' || fail "the window is not titled Wristband: $seen"
echo "$seen" | grep -q '"title":"Wristband"' || fail "the page is not titled Wristband: $seen"
echo "$seen" | grep -q '"folders_screen":"Wristband / ' || fail "the folders screen did not open: $seen"

echo "dmg ok: Wristband $version (commit $commit), $(du -k "$dmg" | cut -f1) KB"
echo "self-check from the installed app: $seen"
