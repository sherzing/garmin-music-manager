#!/bin/sh
# Builds one of the programs for release so that it holds no path of the
# computer that built it (spec 04 WP5), and prints where the program is.
#
#   sh packaging/build-release.sh wristband              # the desktop app
#   sh packaging/build-release.sh garmin-music-manager   # the terminal version, gmm
#
# The compiler writes source paths into a program (for panic messages). The
# --remap-path-prefix flags replace this repository's folder, this computer's
# cargo folder and, where the toolchain brings the standard library's source
# along, that folder, with fixed names. The script then looks into the
# program and fails if a home path is still there.

set -eu

package=${1:?usage: build-release.sh <wristband | garmin-music-manager>}
case $package in
    wristband) program=wristband ;;
    garmin-music-manager) program=gmm ;;
    *) echo "build-release: no program is built from the package $package" >&2; exit 1 ;;
esac

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/.." && pwd)
cargo_home=${CARGO_HOME:-$HOME/.cargo}

commit=$(git -C "$repo" rev-parse --short HEAD 2>/dev/null || echo unknown)
if [ "$commit" != unknown ] && [ -n "$(git -C "$repo" status --porcelain 2>/dev/null)" ]; then
    commit="$commit-dirty"
fi

# The oldest macOS the program runs on: the first one for Apple silicon.
if [ "$(uname -s)" = Darwin ]; then
    export MACOSX_DEPLOYMENT_TARGET=${MACOSX_DEPLOYMENT_TARGET:-11.0}
fi

cd "$repo"
# The standard library's source, named as toolchains without it name it.
std_source="$(rustc --print sysroot)/lib/rustlib/src/rust"
std_name="/rustc/$(rustc -vV | sed -n 's/^commit-hash: //p')"
RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$repo=/src --remap-path-prefix=$cargo_home=/cargo --remap-path-prefix=$std_source=$std_name" \
WRISTBAND_COMMIT=$commit \
    cargo build --release --locked -p "$package" >&2

built="${CARGO_TARGET_DIR:-$repo/target}/release/$program"
[ -x "$built" ] || { echo "build-release: cargo built no $built" >&2; exit 1; }

# grep -a reads the program as text; -c counts the lines that hold a home path.
left=$(grep -a -c -E "/Users/|/home/" "$built" || true)
if [ "$left" != 0 ]; then
    echo "build-release: $program still holds a home path in $left places" >&2
    exit 1
fi
echo "$built"
