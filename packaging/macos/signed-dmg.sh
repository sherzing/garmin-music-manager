#!/bin/sh
# Makes the Mac installer signed with a Developer ID and notarised by Apple
# (spec 04 WR2), and checks that macOS accepts it. Prints the dmg's path.
#
#   sh packaging/macos/signed-dmg.sh [<dist folder, default dist>]
#
# Meant for the release build on GitHub, in the job that the owner approved.
# It reads from the environment (packaging/macos/signing-setup.sh puts them
# into GitHub):
#
#   MACOS_CERTIFICATE_P12        the Developer ID Application certificate with
#                                its key, a .p12 file as base64
#   MACOS_CERTIFICATE_PASSWORD   the .p12 file's password
#   NOTARY_KEY_P8                the App Store Connect API key, the .p8 file's text
#   NOTARY_KEY_ID, NOTARY_ISSUER_ID   that key's ids
#
# The certificate goes into a keychain made for this run and removed after it.

set -eu

dist=${1:-dist}
here=$(cd "$(dirname "$0")" && pwd)
fail() { echo "signed-dmg: $*" >&2; exit 1; }

[ "$(uname -s)" = Darwin ] || fail "signing is done on macOS"
for name in MACOS_CERTIFICATE_P12 MACOS_CERTIFICATE_PASSWORD NOTARY_KEY_P8 NOTARY_KEY_ID NOTARY_ISSUER_ID; do
    eval "value=\${$name:-}"
    [ -n "$value" ] || fail "$name is not set"
done

work=$(mktemp -d "${TMPDIR:-/tmp}/wristband-signing.XXXXXX")
chmod 700 "$work"
keychain="$work/signing.keychain-db"
keychain_password=$(uuidgen)
# The keychains searched before this run, to put the list back afterwards.
searched=$(security list-keychains -d user | sed 's/^ *"//; s/"$//')
tidy() {
    # shellcheck disable=SC2086
    security list-keychains -d user -s $searched >/dev/null 2>&1 || true
    security delete-keychain "$keychain" >/dev/null 2>&1 || true
    rm -rf "$work"
}
trap tidy EXIT INT TERM

printf '%s' "$MACOS_CERTIFICATE_P12" | base64 --decode >"$work/certificate.p12"
security create-keychain -p "$keychain_password" "$keychain"
security set-keychain-settings -lut 21600 "$keychain"
security unlock-keychain -p "$keychain_password" "$keychain"
security import "$work/certificate.p12" -k "$keychain" -P "$MACOS_CERTIFICATE_PASSWORD" \
    -f pkcs12 -T /usr/bin/codesign >/dev/null
# Lets codesign use the key without a question on the screen.
security set-key-partition-list -S apple-tool:,apple: -s -k "$keychain_password" "$keychain" >/dev/null
# shellcheck disable=SC2086
security list-keychains -d user -s "$keychain" $searched

identity=$(security find-identity -v -p codesigning "$keychain" \
    | sed -n 's/.*"\(Developer ID Application: [^"]*\)".*/\1/p' | head -n 1)
[ -n "$identity" ] || fail "the certificate is not a valid Developer ID Application certificate"

# Builds the app, signs app and dmg with the certificate, and runs the usual
# installer check (packaging/macos/check-dmg.sh).
dmg=$(WRISTBAND_SIGN_IDENTITY="$identity" sh "$here/make-and-check-dmg.sh" "$dist")

# The secret holds the key file's text without its last line end; put it back.
printf '%s\n' "$NOTARY_KEY_P8" >"$work/notary-key.p8"
xcrun notarytool submit "$dmg" --key "$work/notary-key.p8" --key-id "$NOTARY_KEY_ID" \
    --issuer "$NOTARY_ISSUER_ID" --wait --output-format json >"$work/notary.json" \
    || { cat "$work/notary.json" >&2; fail "Apple's notary service did not take the dmg"; }
status=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1])).get("status", ""))' "$work/notary.json")
if [ "$status" != Accepted ]; then
    id=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1])).get("id", ""))' "$work/notary.json")
    [ -z "$id" ] || xcrun notarytool log "$id" --key "$work/notary-key.p8" --key-id "$NOTARY_KEY_ID" \
        --issuer "$NOTARY_ISSUER_ID" >&2 || true
    fail "Apple did not notarise the dmg: status ${status:-unknown}"
fi

# The ticket goes into the dmg, so a Mac without a connection accepts it too.
xcrun stapler staple "$dmg" >&2
xcrun stapler validate "$dmg" >&2

# macOS's own check, as for a file that was downloaded: the dmg, then the app in it.
spctl --assess --type open --context context:primary-signature --verbose=2 "$dmg" >&2 \
    || fail "macOS does not accept the dmg"
mount="$work/volume"
mkdir -p "$mount"
hdiutil attach "$dmg" -nobrowse -readonly -mountpoint "$mount" >/dev/null
accepted=yes
spctl --assess --type execute --verbose=2 "$mount/Wristband.app" >&2 || accepted=no
hdiutil detach "$mount" -quiet || true
[ "$accepted" = yes ] || fail "macOS does not accept the app in the dmg"

echo "signed with: $identity" >&2
echo "$dmg"
