#!/bin/sh
# Makes the Mac installer: <dist>/Wristband-<version>-macos-arm64.dmg, holding
# Wristband.app and a link to Applications (spec 04 WP1, WP4).
#
#   sh packaging/macos/make-dmg.sh <wristband program> [<dist folder, default dist>]
#
# Build the program first with packaging/build-release.sh wristband. Needs
# macOS's own tools only (iconutil, codesign, hdiutil), plus python3 and cargo
# for the third-party licence notices. Prints the dmg's path.
#
# Signing: with no WRISTBAND_SIGN_IDENTITY the app gets an ad hoc signature
# (it runs, but macOS asks before the first open of a downloaded copy). With
# the name of a Developer ID Application certificate in WRISTBAND_SIGN_IDENTITY
# the app and the dmg are signed with it.

set -eu

bin=${1:?usage: make-dmg.sh <wristband program> [<dist folder>]}
dist=${2:-dist}
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
identity=${WRISTBAND_SIGN_IDENTITY:--}

[ "$(uname -s)" = Darwin ] || { echo "make-dmg: a dmg is made on macOS" >&2; exit 1; }
[ -f "$bin" ] || { echo "make-dmg: no program at $bin" >&2; exit 1; }
archs=$(lipo -archs "$bin")
[ "$archs" = arm64 ] || { echo "make-dmg: the program is built for $archs, not for arm64" >&2; exit 1; }

version=$(sed -n 's/^version *= *"\(.*\)"/\1/p' "$repo/desktop/Cargo.toml" | head -n 1)
[ -n "$version" ] || { echo "make-dmg: no version in desktop/Cargo.toml" >&2; exit 1; }

commit=$(git -C "$repo" rev-parse --short HEAD 2>/dev/null || echo unknown)
if [ "$commit" != unknown ] && [ -n "$(git -C "$repo" status --porcelain 2>/dev/null)" ]; then
    commit="$commit-dirty"
fi

stage=$(mktemp -d "${TMPDIR:-/tmp}/wristband-dmg.XXXXXX")
trap 'rm -rf "$stage"' EXIT INT TERM

app="$stage/dmg/Wristband.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp -f "$bin" "$app/Contents/MacOS/wristband"
chmod 755 "$app/Contents/MacOS/wristband"

# The icon: macOS wants one .icns made from a folder of PNG files with these
# names. "@2x" is the same slot at twice the pixels.
icons="$repo/desktop/icons"
set="$stage/Wristband.iconset"
mkdir -p "$set"
for slot in 16 32 128 256 512; do
    cp -f "$icons/wristband-$slot.png" "$set/icon_${slot}x${slot}.png"
    cp -f "$icons/wristband-$((slot * 2)).png" "$set/icon_${slot}x${slot}@2x.png"
done
iconutil -c icns -o "$app/Contents/Resources/Wristband.icns" "$set"

cp -f "$repo/LICENSE" "$app/Contents/Resources/LICENSE.txt"
(cd "$repo" && python3 packaging/third-party-licenses.py --package wristband --target aarch64-apple-darwin) \
    >"$app/Contents/Resources/THIRD-PARTY-LICENSES.txt"
printf '%s\ncommit %s\n' "$version" "$commit" >"$app/Contents/Resources/VERSION"

# NSAllowsLocalNetworking lets the window load the page from this computer
# (http://localhost) and nothing else in the clear.
cat >"$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleDisplayName</key>
    <string>Wristband</string>
    <key>CFBundleExecutable</key>
    <string>wristband</string>
    <key>CFBundleIconFile</key>
    <string>Wristband</string>
    <key>CFBundleIdentifier</key>
    <string>io.github.sherzing.wristband</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>Wristband</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>$version</string>
    <key>CFBundleVersion</key>
    <string>$version</string>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.music</string>
    <key>LSMinimumSystemVersion</key>
    <string>11.0</string>
    <key>NSAppTransportSecurity</key>
    <dict>
        <key>NSAllowsLocalNetworking</key>
        <true/>
    </dict>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSHumanReadableCopyright</key>
    <string>MIT licence. Third-party notices are in the app's Resources folder.</string>
    <key>WristbandCommit</key>
    <string>$commit</string>
</dict>
</plist>
PLIST
plutil -lint "$app/Contents/Info.plist" >/dev/null

# The hardened runtime (--options runtime) is what notarising asks for; the
# ad hoc signature uses it too, so both kinds of build run the same way.
if [ "$identity" = - ]; then
    codesign --force --options runtime --sign - "$app" 2>/dev/null
else
    codesign --force --options runtime --timestamp --sign "$identity" "$app"
fi
codesign --verify --strict "$app"

ln -s /Applications "$stage/dmg/Applications"

mkdir -p "$dist"
dist=$(cd "$dist" && pwd)
dmg="$dist/Wristband-$version-macos-arm64.dmg"
rm -f "$dmg"
hdiutil create -volname Wristband -srcfolder "$stage/dmg" -fs HFS+ -format UDZO -ov "$dmg" >/dev/null
if [ "$identity" != - ]; then
    codesign --force --timestamp --sign "$identity" "$dmg"
fi
echo "$dmg"
