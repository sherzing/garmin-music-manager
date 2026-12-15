#!/bin/sh
# Runs a command in the Ubuntu build container (packaging/linux/Dockerfile),
# with this repository at /src, as you: nothing in the repository ends up
# owned by root.
#
#   sh packaging/linux/in-docker.sh make check-desktop
#   sh packaging/linux/in-docker.sh sh packaging/build-release.sh wristband
#
# What it builds goes to target/docker-ubuntu, apart from this computer's own
# target folder. Needs docker. WRISTBAND_DOCKER_CPUS limits the processors used.
#
# A container cannot give the web view its own sandbox (that needs rights a
# container lacks), so it is switched off in here; the only page loaded is the
# app's own. GitHub's Ubuntu runner checks the window with the sandbox on.

set -eu

[ $# -gt 0 ] || { echo "usage: in-docker.sh <command> [<argument>...]" >&2; exit 1; }
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
image=wristband-build-ubuntu
cpus=${WRISTBAND_DOCKER_CPUS:+--cpus $WRISTBAND_DOCKER_CPUS}

mkdir -p "$repo/target/docker-ubuntu/cache"
docker build -q -t "$image" -f "$here/Dockerfile" "$here" >/dev/null

# shellcheck disable=SC2086
exec docker run --rm $cpus --user "$(id -u):$(id -g)" \
    -e HOME=/tmp -e CARGO_HOME=/src/target/docker-ubuntu/cache/cargo \
    -e CARGO_TARGET_DIR=/src/target/docker-ubuntu \
    -e WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1 \
    -v "$repo":/src -w /src "$image" "$@"
