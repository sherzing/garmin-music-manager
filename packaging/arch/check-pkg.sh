#!/bin/sh
# Checks the Arch package against spec 04 on a clean Arch, as root (a
# container): what the package says and holds (WP3, WP4), no home path in the
# program (WP5), the window opens from the installed program (WP6), removing
# it leaves the config, and a newer version over it keeps the config (WP7).
#
#   sh packaging/arch/check-pkg.sh <package> <the same program as a newer package>
#
# It installs and removes packages on the system it runs on.

set -eu

pkg=${1:?usage: check-pkg.sh <package> <newer package>}
newer=${2:?usage: check-pkg.sh <package> <newer package>}
fail() { echo "check-pkg: $*" >&2; exit 1; }

[ "$(id -u)" = 0 ] || fail "run this as root on a throwaway system"
# pacman notes on stderr that a clean system has no package lists yet.
field() { LC_ALL=C pacman -Qip "$1" 2>/dev/null | sed -n "s/^$2 *: //p"; }
version=$(field "$pkg" Version)
[ "$(basename "$pkg")" = "wristband-$version-x86_64.pkg.tar.zst" ] || fail "the file's name and its version $version differ"
[ "$(field "$pkg" Name)" = wristband ] || fail "the package is not named wristband"
[ "$(field "$pkg" Architecture)" = x86_64 ] || fail "the package is not for x86_64"
field "$pkg" "Depends On" | grep -q "webkit2gtk-4.1" || fail "the package does not depend on the system's web view"
field "$pkg" "Depends On" | grep -q "gtk3" || fail "the package does not depend on the system's toolkit"
field "$pkg" "Optional Deps" | grep -q "ffmpeg" || fail "ffmpeg is not an optional dependency"
[ "$(field "$pkg" Description)" = "Music, podcasts and audiobooks for Garmin watches" ] \
    || fail "the package's line is not the app's line"

# Arch's container image is set to leave out every package's files below
# /usr/share/doc and the like. A normal Arch installs them; so does this check.
sed -i '/^NoExtract/d' /etc/pacman.conf
# A full update first: Arch does not support installing onto a half-updated system.
pacman -Syu --noconfirm --needed xorg-server-xvfb xorg-xauth desktop-file-utils >/dev/null 2>&1 \
    || fail "the check's own tools do not install"
pacman -U --noconfirm "$pkg" >/dev/null 2>&1 || fail "the package does not install"
! pacman -Q ffmpeg >/dev/null 2>&1 || fail "ffmpeg came along, so it is not optional"

for file in /usr/bin/wristband /usr/share/applications/wristband.desktop \
    /usr/share/icons/hicolor/48x48/apps/wristband.png /usr/share/icons/hicolor/scalable/apps/wristband.svg \
    /usr/share/doc/wristband/copyright /usr/share/doc/wristband/THIRD-PARTY-LICENSES.txt \
    /usr/share/doc/wristband/VERSION /usr/share/licenses/wristband/LICENSE; do
    [ -s "$file" ] || fail "the package installs no $file"
done
entry=/usr/share/applications/wristband.desktop
desktop-file-validate "$entry" || fail "the launcher entry is not valid"
grep -qx "Name=Wristband" "$entry" || fail "the launcher entry is not named Wristband"
grep -qx "Comment=Music, podcasts and audiobooks for Garmin watches" "$entry" || fail "the launcher entry lacks the app's line"
grep -q "^option-ext " /usr/share/doc/wristband/THIRD-PARTY-LICENSES.txt || fail "the notices do not list what is compiled in"
[ "$(sed -n 1p /usr/share/doc/wristband/VERSION)-${version##*-}" = "$version" ] || fail "VERSION does not say ${version%-*}"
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
pacman -R --noconfirm wristband >/dev/null 2>&1
[ ! -e /usr/bin/wristband ] || fail "removing the package leaves the program"
[ "$(cksum "$config")" = "$before" ] || fail "removing the package changed the config"

pacman -U --noconfirm "$pkg" >/dev/null 2>&1
pacman -U --noconfirm "$newer" >/dev/null 2>&1 || fail "the newer version does not install over the older"
now=$(LC_ALL=C pacman -Q wristband | cut -d' ' -f2)
[ "$now" = "$(field "$newer" Version)" ] || fail "after the upgrade the system has version $now"
[ "$(cksum "$config")" = "$before" ] || fail "the upgrade changed the config"
said=$(window 2>&1) || { echo "$said" >&2; fail "the self-check failed after the upgrade"; }

echo "arch package ok: wristband $version (commit $commit), upgrade to $now keeps the config"
echo "depends: $(field "$pkg" "Depends On")"
echo "self-check from the installed program: $seen"
