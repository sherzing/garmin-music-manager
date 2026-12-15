#!/bin/sh
# Builds the Arch package in a container with makepkg and checks it in a clean
# one: the one way the package is made, here and on GitHub (spec 04 WP3 to WP7).
#
#   sh packaging/arch/pkg-in-docker.sh [<dist folder, default dist>]
#
# Needs docker. The build runs as you (makepkg refuses to run as root, and
# nothing in the repository ends up owned by root). WRISTBAND_DOCKER_CPUS
# limits the processors used.

set -eu

dist=${1:-dist}
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
image=wristband-build-arch
cpus=${WRISTBAND_DOCKER_CPUS:+--cpus $WRISTBAND_DOCKER_CPUS}

mkdir -p "$dist" "$repo/target/docker-arch/cache" "$repo/target/docker-arch/newer"
dist=$(cd "$dist" && pwd)

docker build -q -t "$image" -f "$here/Dockerfile" "$here" >/dev/null

version=$(sed -n 's/^pkgver=//p' "$here/PKGBUILD")
# The upgrade check needs "a newer version": the same program as release 2.
# shellcheck disable=SC2086
docker run --rm $cpus --user "$(id -u):$(id -g)" \
    -e HOME=/tmp -e CARGO_HOME=/src/target/docker-arch/cache/cargo \
    -e CARGO_TARGET_DIR=/src/target/docker-arch \
    -e BUILDDIR=/tmp/makepkg -e PKGEXT=.pkg.tar.zst \
    -v "$repo":/src -v "$dist":/dist -w /src/packaging/arch "$image" sh -ec "
        PKGDEST=/dist makepkg -f >/tmp/makepkg.log 2>&1 || { cat /tmp/makepkg.log >&2; exit 1; }
        WRISTBAND_PKGREL=2 PKGDEST=/src/target/docker-arch/newer makepkg -f >/tmp/makepkg.log 2>&1 || { cat /tmp/makepkg.log >&2; exit 1; }
    "

pkg="wristband-$version-1-x86_64.pkg.tar.zst"
# shellcheck disable=SC2086
docker run --rm $cpus \
    -v "$dist":/dist:ro -v "$repo/target/docker-arch/newer":/newer:ro -v "$here":/scripts:ro \
    archlinux:base sh /scripts/check-pkg.sh "/dist/$pkg" "/newer/wristband-$version-2-x86_64.pkg.tar.zst"
echo "$dist/$pkg"
