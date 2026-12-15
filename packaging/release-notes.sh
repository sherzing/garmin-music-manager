#!/bin/sh
# Prints the text of a release: what the files are and how to install each.
#
#   sh packaging/release-notes.sh <version> <commit> <signed | unsigned>
#
# "unsigned": the dmg is not signed with a Developer ID, and the text says
# what macOS then asks (spec 04 WR2).

set -eu

version=${1:?usage: release-notes.sh <version> <commit> <signed | unsigned>}
commit=${2:?usage: release-notes.sh <version> <commit> <signed | unsigned>}
signing=${3:?usage: release-notes.sh <version> <commit> <signed | unsigned>}

cat <<NOTES
Wristband $version (commit $commit): music, podcasts and audiobooks for Garmin watches, over the USB cable.

| System | File | Install |
|---|---|---|
| macOS, Apple silicon | \`Wristband-$version-macos-arm64.dmg\` | Open the dmg and drag Wristband to Applications. |
| Ubuntu 24.04 and 26.04, x86_64 | \`wristband_${version}_amd64.deb\` | \`sudo apt install ./wristband_${version}_amd64.deb\` |
| Arch (Omarchy), x86_64 | \`wristband-$version-1-x86_64.pkg.tar.zst\` | \`sudo pacman -U wristband-$version-1-x86_64.pkg.tar.zst\` |

\`SHA256SUMS.txt\` holds the checksums: \`sha256sum -c SHA256SUMS.txt\` (macOS: \`shasum -a 256 -c SHA256SUMS.txt\`).

NOTES

if [ "$signing" = signed ]; then
    cat <<NOTES
The Mac app and the dmg are signed with a Developer ID and notarised by Apple.
NOTES
else
    cat <<NOTES
**The Mac app is not signed with a Developer ID.** At the first open macOS says it cannot check the app. Then: System Settings, Privacy & Security, scroll to "Wristband was blocked", "Open Anyway". Once is enough.
NOTES
fi

cat <<NOTES

On Linux, ffmpeg converts files the watch cannot play as they are; the packages recommend it but work without.
Each installer carries the licence and the third-party licence notices.
NOTES
