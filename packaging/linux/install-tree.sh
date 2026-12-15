#!/bin/sh
# Lays out what a Linux package of Wristband holds, below <root>: the same
# files for the Ubuntu package and the Arch package (spec 04 WP2 to WP4).
#
#   sh packaging/linux/install-tree.sh <wristband program> <root>
#
#   usr/bin/wristband
#   usr/share/applications/wristband.desktop      the launcher entry
#   usr/share/icons/hicolor/<size>/apps/…         the icon, PNG sizes and SVG
#   usr/share/doc/wristband/copyright             the licence
#   usr/share/doc/wristband/THIRD-PARTY-LICENSES.txt
#   usr/share/doc/wristband/VERSION               the version and its commit
#
# Needs python3 and cargo for the third-party licence notices.

set -eu

bin=${1:?usage: install-tree.sh <wristband program> <root>}
root=${2:?usage: install-tree.sh <wristband program> <root>}
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)

[ -f "$bin" ] || { echo "install-tree: no program at $bin" >&2; exit 1; }

version=$(sed -n 's/^version *= *"\(.*\)"/\1/p' "$repo/desktop/Cargo.toml" | head -n 1)
commit=$(git -C "$repo" rev-parse --short HEAD 2>/dev/null || echo unknown)
if [ "$commit" != unknown ] && [ -n "$(git -C "$repo" status --porcelain 2>/dev/null)" ]; then
    commit="$commit-dirty"
fi

install -D -m 755 "$bin" "$root/usr/bin/wristband"
install -D -m 644 "$here/wristband.desktop" "$root/usr/share/applications/wristband.desktop"
for size in 16 24 32 48 64 128 256 512; do
    install -D -m 644 "$repo/desktop/icons/wristband-$size.png" \
        "$root/usr/share/icons/hicolor/${size}x${size}/apps/wristband.png"
done
install -D -m 644 "$repo/desktop/icons/wristband.svg" \
    "$root/usr/share/icons/hicolor/scalable/apps/wristband.svg"

doc="$root/usr/share/doc/wristband"
install -D -m 644 "$repo/LICENSE" "$doc/copyright"
(cd "$repo" && python3 packaging/third-party-licenses.py --package wristband --target x86_64-unknown-linux-gnu) \
    >"$doc/THIRD-PARTY-LICENSES.txt"
printf '%s\ncommit %s\n' "$version" "$commit" >"$doc/VERSION"
chmod 644 "$doc/THIRD-PARTY-LICENSES.txt" "$doc/VERSION"
