#!/bin/sh
# Makes the package: <dist>/garmin-music-manager-<version>-<os>-<arch>.tar.gz
# with one top folder of the same name holding gmm, setup.sh,
# config.example.toml, README.txt and VERSION.
#
#   sh packaging/package.sh <gmm program> [<dist folder, default dist>]
#
# Called by `make package`. Portable shell; BSD and GNU tar.

set -eu

bin=${1:?usage: package.sh <gmm program> [<dist folder>]}
dist=${2:-dist}
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/.." && pwd)

[ -f "$bin" ] || { echo "package: no program at $bin" >&2; exit 1; }

version=$(sed -n 's/^version *= *"\(.*\)"/\1/p' "$repo/Cargo.toml" | head -n 1)
[ -n "$version" ] || { echo "package: no version in Cargo.toml" >&2; exit 1; }

case $(uname -s) in
    Darwin) os=macos ;;
    Linux) os=linux ;;
    *) os=$(uname -s | tr '[:upper:]' '[:lower:]') ;;
esac
arch=$(uname -m)

commit=$(git -C "$repo" rev-parse --short HEAD 2>/dev/null || echo unknown)
if [ "$commit" != unknown ] && [ -n "$(git -C "$repo" status --porcelain 2>/dev/null)" ]; then
    commit="$commit-dirty"
fi

name="garmin-music-manager-$version-$os-$arch"
stage=$(mktemp -d "${TMPDIR:-/tmp}/gmm-package.XXXXXX")
trap 'rm -rf "$stage"' EXIT INT TERM

mkdir -p "$stage/$name"
cp -f "$bin" "$stage/$name/gmm"
cp -f "$here/setup.sh" "$here/config.example.toml" "$here/README.txt" "$stage/$name/"
printf '%s\ncommit %s\n' "$version" "$commit" >"$stage/$name/VERSION"
chmod 755 "$stage/$name/gmm" "$stage/$name/setup.sh"
chmod 644 "$stage/$name/config.example.toml" "$stage/$name/README.txt" "$stage/$name/VERSION"

mkdir -p "$dist"
dist=$(cd "$dist" && pwd)
# COPYFILE_DISABLE keeps macOS tar from adding ._ files for extended attributes.
COPYFILE_DISABLE=1 tar -czf "$dist/$name.tar.gz" -C "$stage" "$name"
echo "$dist/$name.tar.gz"
