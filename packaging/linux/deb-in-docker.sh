#!/bin/sh
# Builds the Ubuntu installer in a container and checks it in clean ones:
# the one way the deb is made, here and on GitHub (spec 04 WP2, WP4 to WP7).
#
#   sh packaging/linux/deb-in-docker.sh [<dist folder, default dist>]
#
# 1. Builds the program and the deb on Ubuntu 24.04 (packaging/linux/in-docker.sh).
# 2. Runs packaging/linux/check-deb.sh in a fresh container of each Ubuntu
#    the deb is for.
# 3. Only then puts the deb into <dist>.
# Needs docker. WRISTBAND_DOCKER_CPUS limits the processors used.

set -eu

dist=${1:-dist}
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
cpus=${WRISTBAND_DOCKER_CPUS:+--cpus $WRISTBAND_DOCKER_CPUS}

mkdir -p "$dist" "$repo/target/docker-ubuntu/newer"
dist=$(cd "$dist" && pwd)
staged="$repo/target/docker-ubuntu/deb"
rm -rf "$staged"
mkdir -p "$staged"

version=$(sed -n 's/^version *= *"\(.*\)"/\1/p' "$repo/desktop/Cargo.toml" | head -n 1)
# The upgrade check needs "a newer version": the same program, packaged as <version>.1.
sh "$here/in-docker.sh" sh -ec "
    built=\$(sh packaging/build-release.sh wristband)
    sh packaging/linux/make-deb.sh \"\$built\" target/docker-ubuntu/deb >/dev/null
    sh packaging/linux/make-deb.sh \"\$built\" target/docker-ubuntu/newer $version.1 >/dev/null
"

deb="wristband_${version}_amd64.deb"
for ubuntu in ${WRISTBAND_CHECK_ON:-24.04 26.04}; do
    # shellcheck disable=SC2086
    docker run --rm $cpus \
        -v "$staged":/dist:ro -v "$repo/target/docker-ubuntu/newer":/newer:ro -v "$here":/scripts:ro \
        "ubuntu:$ubuntu" sh /scripts/check-deb.sh "/dist/$deb" "/newer/wristband_${version}.1_amd64.deb"
done
cp -f "$staged/$deb" "$dist/$deb"
echo "$dist/$deb"
