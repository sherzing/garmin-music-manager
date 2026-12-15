#!/bin/sh
# Makes the Ubuntu installer: <dist>/wristband_<version>_amd64.deb (spec 04
# WP2, WP4). Prints the deb's path.
#
#   sh packaging/linux/make-deb.sh <wristband program> [<dist folder, default dist> [<version>]]
#
# Run it on the oldest Ubuntu the package is for: the libraries the package
# depends on are read off the program with dpkg-shlibdeps, which names the
# versions of the system it runs on. <version> overrides the one in
# desktop/Cargo.toml (the installer check uses that to try an upgrade).
# Needs dpkg-dev, python3 and cargo.

set -eu

bin=${1:?usage: make-deb.sh <wristband program> [<dist folder> [<version>]]}
dist=${2:-dist}
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)

version=${3:-$(sed -n 's/^version *= *"\(.*\)"/\1/p' "$repo/desktop/Cargo.toml" | head -n 1)}
[ -n "$version" ] || { echo "make-deb: no version in desktop/Cargo.toml" >&2; exit 1; }

stage=$(mktemp -d "${TMPDIR:-/tmp}/wristband-deb.XXXXXX")
trap 'rm -rf "$stage"' EXIT INT TERM
root="$stage/wristband_${version}_amd64"

sh "$here/install-tree.sh" "$bin" "$root"

# dpkg-shlibdeps wants to stand in a source package; an empty debian/control
# is enough for it. It prints "shlibs:Depends=<the list>".
mkdir -p "$stage/shlibs/debian"
: >"$stage/shlibs/debian/control"
depends=$(cd "$stage/shlibs" && dpkg-shlibdeps -O "$root/usr/bin/wristband" 2>/dev/null | sed -n 's/^shlibs:Depends=//p')
[ -n "$depends" ] || { echo "make-deb: dpkg-shlibdeps names no library the program needs" >&2; exit 1; }

mkdir -p "$root/DEBIAN"
cat >"$root/DEBIAN/control" <<CONTROL
Package: wristband
Version: $version
Architecture: amd64
Maintainer: Wristband maintainers <8349202+sherzing@users.noreply.github.com>
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Depends: $depends
Recommends: ffmpeg
Section: sound
Priority: optional
Homepage: https://github.com/sherzing/garmin-music-manager
Description: Music, podcasts and audiobooks for Garmin watches
 Shows what audio is on a Garmin watch plugged in over USB, browses a local
 library, and copies picked items to the watch or removes them again.
 .
 ffmpeg is used to convert files the watch cannot play as they are.
CONTROL

mkdir -p "$dist"
dist=$(cd "$dist" && pwd)
deb="$dist/wristband_${version}_amd64.deb"
dpkg-deb --root-owner-group --build "$root" "$deb" >/dev/null
echo "$deb"
