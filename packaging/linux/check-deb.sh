#!/bin/sh
# Checks the Ubuntu installer against spec 04 on a clean Ubuntu, as root (a
# container): what the package says and holds (WP2, WP4), no home path in the
# program (WP5), the window opens from the installed program (WP6), removing
# it leaves the config (WP2), and a newer version over it keeps the config
# (WP7).
#
#   sh packaging/linux/check-deb.sh <deb> <the same program as a newer version's deb>
#
# It installs and removes packages on the system it runs on.

set -eu

deb=${1:?usage: check-deb.sh <deb> <newer deb>}
newer=${2:?usage: check-deb.sh <deb> <newer deb>}
fail() { echo "check-deb: $*" >&2; exit 1; }

[ "$(id -u)" = 0 ] || fail "run this as root on a throwaway system"
field() { dpkg-deb -f "$1" "$2"; }
version=$(field "$deb" Version)
[ "$(basename "$deb")" = "wristband_${version}_amd64.deb" ] || fail "the file's name and its version $version differ"
[ "$(field "$deb" Package)" = wristband ] || fail "the package is not named wristband"
[ "$(field "$deb" Architecture)" = amd64 ] || fail "the package is not for amd64"
field "$deb" Depends | grep -q "libwebkit2gtk-4.1-0" || fail "the package does not depend on the system's web view"
field "$deb" Depends | grep -q "libgtk-3-0" || fail "the package does not depend on the system's toolkit"
field "$deb" Recommends | grep -q "ffmpeg" || fail "the package does not recommend ffmpeg"
field "$deb" Description | sed -n 1p | grep -qx "Music, podcasts and audiobooks for Garmin watches" \
    || fail "the package's line is not the app's line"

export DEBIAN_FRONTEND=noninteractive
# Ubuntu's container image is set to drop every package's files below
# /usr/share/doc except "copyright". A normal Ubuntu keeps them; so does this check.
rm -f /etc/dpkg/dpkg.cfg.d/excludes
apt-get update -q >/dev/null
# Without the recommended packages: what it depends on must be enough for the window.
apt-get install -y -q --no-install-recommends "$deb" xvfb xauth desktop-file-utils >/dev/null \
    || fail "the package does not install"

for file in /usr/bin/wristband /usr/share/applications/wristband.desktop \
    /usr/share/icons/hicolor/48x48/apps/wristband.png /usr/share/icons/hicolor/scalable/apps/wristband.svg \
    /usr/share/doc/wristband/copyright /usr/share/doc/wristband/THIRD-PARTY-LICENSES.txt /usr/share/doc/wristband/VERSION; do
    [ -s "$file" ] || fail "the package installs no $file"
done
entry=/usr/share/applications/wristband.desktop
desktop-file-validate "$entry" || fail "the launcher entry is not valid"
grep -qx "Name=Wristband" "$entry" || fail "the launcher entry is not named Wristband"
grep -qx "Comment=Music, podcasts and audiobooks for Garmin watches" "$entry" || fail "the launcher entry lacks the app's line"
grep -qx "Icon=wristband" "$entry" || fail "the launcher entry names no icon"
grep -q "^option-ext " /usr/share/doc/wristband/THIRD-PARTY-LICENSES.txt || fail "the notices do not list what is compiled in"
[ "$(sed -n 1p /usr/share/doc/wristband/VERSION)" = "$version" ] || fail "VERSION does not say $version"
commit=$(sed -n 's/^commit //p' /usr/share/doc/wristband/VERSION)
[ -n "$commit" ] || fail "VERSION names no commit"
left=$(grep -a -c -E "/Users/|/home/" /usr/bin/wristband || true)
[ "$left" = 0 ] || fail "the program holds a home path in $left places"

# The window, under a virtual screen. A container cannot give the web view
# its own sandbox (that needs rights a container lacks), so it is switched
# off for this check only; the page it loads is the app's own.
window() { WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1 xvfb-run -a wristband --self-check; }
# xvfb-run gives the program's notes and its answer on one stream; the answer is the last line.
said=$(window 2>&1) || { echo "$said" >&2; fail "the self-check failed from the installed program"; }
seen=$(echo "$said" | tail -n 1)
echo "$seen" | grep -q '"window":"Wristband"' || fail "the window is not titled Wristband: $seen"
echo "$seen" | grep -q '"title":"Wristband"' || fail "the page is not titled Wristband: $seen"
echo "$seen" | grep -q '"folders_screen":"Wristband / ' || fail "the folders screen did not open: $seen"

# The owner's config is not the package's: removing leaves it, a newer version keeps it.
config="${HOME:-/root}/.config/garmin-music-manager/config.toml"
mkdir -p "$(dirname "$config")"
printf '[library]\nmusic = ["/music"]\n' >"$config"
before=$(cksum "$config")
apt-get remove -y -q wristband >/dev/null
[ ! -e /usr/bin/wristband ] || fail "removing the package leaves the program"
[ "$(cksum "$config")" = "$before" ] || fail "removing the package changed the config"

apt-get install -y -q --no-install-recommends "$deb" >/dev/null
apt-get install -y -q --no-install-recommends "$newer" >/dev/null || fail "the newer version does not install over the older"
now=$(dpkg-query -W -f '${Version}' wristband)
[ "$now" = "$(field "$newer" Version)" ] || fail "after the upgrade the system has version $now"
[ "$(cksum "$config")" = "$before" ] || fail "the upgrade changed the config"
said=$(window 2>&1) || { echo "$said" >&2; fail "the self-check failed after the upgrade"; }

. /etc/os-release
echo "deb ok on $PRETTY_NAME: wristband $version (commit $commit), upgrade to $now keeps the config"
echo "depends: $(field "$deb" Depends)"
echo "self-check from the installed program: $seen"
