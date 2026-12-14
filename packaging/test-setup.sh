#!/bin/sh
# Tests the package (make package) and its setup script (setup.sh).
#
#   sh packaging/test-setup.sh
#
# Each case runs setup.sh from a freshly unpacked package with HOME pointed
# at a temp folder and checks what is on disk afterwards. No network, no real
# login item: launchctl and xattr are skipped (GMM_SETUP_NO_LAUNCHCTL=1).
#
# The program in the package is $GMM_TEST_BIN when set (a real gmm, which
# adds a case: the written config loads in it); else a tiny stand-in that
# answers --version and serve, so the test runs anywhere.

set -u

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/.." && pwd)
T=$(mktemp -d "${TMPDIR:-/tmp}/gmm-test-setup.XXXXXX")
trap 'rm -rf "$T"' EXIT INT TERM

pass() { echo "ok   $1"; }
fail() {
    echo "FAIL $1: $2"
    if [ -n "${3:-}" ] && [ -f "$3" ]; then
        echo "---- output:"
        cat "$3"
        echo "----"
    fi
    exit 1
}

version=$(sed -n 's/^version *= *"\(.*\)"/\1/p' "$repo/Cargo.toml" | head -n 1)

# The program to pack.
if [ -n "${GMM_TEST_BIN:-}" ]; then
    bin=$GMM_TEST_BIN
else
    bin=$T/stand-in/gmm
    mkdir -p "$T/stand-in"
    cat >"$bin" <<'EOF'
#!/bin/sh
case "${1:-}" in
    --version) echo "gmm 0.0.0-stand-in" ;;
    serve) exec sleep 1 ;;
    *) exit 2 ;;
esac
EOF
    chmod 755 "$bin"
fi

# --- the archive -----------------------------------------------------------

name="archive holds the five files under one top folder"
make -s -C "$repo" package BIN="$bin" DIST="$T/dist" >"$T/make.out" 2>&1 \
    || fail "$name" "make package failed" "$T/make.out"
set -- "$T"/dist/garmin-music-manager-"$version"-*-*.tar.gz
archive=$1
[ -f "$archive" ] || fail "$name" "no archive in $T/dist" "$T/make.out"
top=$(basename "$archive" .tar.gz)
tar -tzf "$archive" | sed 's#/$##' | sort >"$T/list"
printf '%s\n' "$top" "$top/README.txt" "$top/VERSION" "$top/config.example.toml" \
    "$top/gmm" "$top/setup.sh" | sort >"$T/want"
cmp -s "$T/list" "$T/want" || fail "$name" "archive lists: $(tr '\n' ' ' <"$T/list")"
mkdir -p "$T/unpacked"
tar -xzf "$archive" -C "$T/unpacked"
grep -q "^$version\$" "$T/unpacked/$top/VERSION" \
    || fail "$name" "VERSION does not name $version: $(cat "$T/unpacked/$top/VERSION")"
grep -q '^commit ' "$T/unpacked/$top/VERSION" \
    || fail "$name" "VERSION does not name the commit: $(cat "$T/unpacked/$top/VERSION")"
[ -x "$T/unpacked/$top/setup.sh" ] || fail "$name" "setup.sh is not executable"
[ -x "$T/unpacked/$top/gmm" ] || fail "$name" "gmm is not executable"
pass "$name"

# --- setup.sh --------------------------------------------------------------

# fresh <case>: a new temp folder with a freshly unpacked package ($pkg) and
# an empty home ($home).
n=0
fresh() {
    n=$((n + 1))
    c=$T/case$n
    mkdir -p "$c/home" "$c/pkg" "$c/no-ffmpeg"
    tar -xzf "$archive" -C "$c/pkg"
    pkg=$c/pkg/$top
    home=$c/home
    out=$c/out
}

# setup [VAR=value ...] -- <args>: runs setup.sh from $pkg with the fake home,
# no input (or the file $input), no launchctl, as on Linux unless GMM_SETUP_OS says otherwise, and
# ffmpeg looked for only where GMM_SETUP_FFMPEG_SEARCH says. Output in $out.
setup() {
    vars=""
    while [ $# -gt 0 ] && [ "$1" != "--" ]; do vars="$vars $1"; shift; done
    [ $# -gt 0 ] && shift
    # shellcheck disable=SC2086
    env HOME="$home" GMM_SETUP_NO_LAUNCHCTL=1 GMM_SETUP_OS=linux \
        GMM_SETUP_FFMPEG_SEARCH="$c/no-ffmpeg" $vars \
        "$pkg/setup.sh" "$@" <"${input:-/dev/null}" >"$out" 2>&1
}

config_of() { echo "$1/.config/garmin-music-manager/config.toml"; }

name="fresh install with --yes"
fresh
setup -- --yes || fail "$name" "setup.sh failed" "$out"
[ -x "$home/.local/bin/gmm" ] || fail "$name" "no program at ~/.local/bin/gmm" "$out"
cmp -s "$pkg/gmm" "$home/.local/bin/gmm" || fail "$name" "installed program differs" "$out"
cfg=$(config_of "$home")
[ -f "$cfg" ] || fail "$name" "no config written" "$out"
grep -q '^\[library\]$' "$cfg" || fail "$name" "no [library] in config" "$cfg"
grep -q '^music = \["~/Music"\]$' "$cfg" || fail "$name" "music is not the default ~/Music" "$cfg"
pass "$name"

name="flags give the folders, each under its key"
fresh
setup -- --yes --music "~/Music/Music" --music "/Volumes/My Disk/Music" \
    --podcasts "~/Podcasts" --audiobooks "~/Audiobooks" --playlists "~/Playlists" \
    || fail "$name" "setup.sh failed" "$out"
cfg=$(config_of "$home")
grep -q '^music = \["~/Music/Music", "/Volumes/My Disk/Music"\]$' "$cfg" || fail "$name" "music" "$cfg"
grep -q '^podcasts = \["~/Podcasts"\]$' "$cfg" || fail "$name" "podcasts" "$cfg"
grep -q '^audiobooks = \["~/Audiobooks"\]$' "$cfg" || fail "$name" "audiobooks" "$cfg"
grep -q '^playlists = \["~/Playlists"\]$' "$cfg" || fail "$name" "playlists" "$cfg"
pass "$name"

name="answers typed in give the folders; an empty answer gives none"
fresh
printf '%s\n' "~/Music/Music" "" "~/Books" "" >"$c/answers"
input=$c/answers setup -- || fail "$name" "setup.sh failed" "$out"
cfg=$(config_of "$home")
grep -q '^music = \["~/Music/Music"\]$' "$cfg" || fail "$name" "music" "$cfg"
grep -q '^audiobooks = \["~/Books"\]$' "$cfg" || fail "$name" "audiobooks" "$cfg"
! grep -q '^podcasts' "$cfg" || fail "$name" "podcasts written for an empty answer" "$cfg"
! grep -q '^playlists' "$cfg" || fail "$name" "playlists written for an empty answer" "$cfg"
pass "$name"

name="an existing config is left byte for byte"
fresh
cfg=$(config_of "$home")
mkdir -p "$(dirname "$cfg")"
printf '# mine\n[library]\nmusic = ["/somewhere/else"]   # no newline at the end' >"$cfg"
cp -f "$cfg" "$c/before"
setup -- --yes --music "~/Other" || fail "$name" "setup.sh failed" "$out"
cmp -s "$c/before" "$cfg" || fail "$name" "config changed" "$cfg"
grep -q "$cfg" "$out" || fail "$name" "does not say where the config is" "$out"
pass "$name"

name="a gmm that does not run here gives the clear line and installs nothing"
fresh
# The start of a Mach-O arm64 program: not something this test can run.
printf '\317\372\355\376\014\000\000\001' >"$pkg/gmm"
chmod 755 "$pkg/gmm"
if setup -- --yes; then fail "$name" "setup.sh succeeded" "$out"; fi
grep -q "Apple-silicon Mac" "$out" || fail "$name" "no clear line" "$out"
[ ! -e "$home/.local/bin/gmm" ] || fail "$name" "program installed anyway" "$out"
[ ! -e "$(config_of "$home")" ] || fail "$name" "config written anyway" "$out"
pass "$name"

name="ffmpeg missing: says what that means and how to get it"
fresh
setup -- --yes || fail "$name" "setup.sh failed" "$out"
grep -q "not be copied" "$out" || fail "$name" "does not say what is not copied" "$out"
grep -q "brew install ffmpeg" "$out" || fail "$name" "does not say brew install ffmpeg" "$out"
pass "$name"

name="ffmpeg found: says where"
fresh
mkdir -p "$c/ff"
printf '#!/bin/sh\nexit 0\n' >"$c/ff/ffmpeg"
chmod 755 "$c/ff/ffmpeg"
setup GMM_SETUP_FFMPEG_SEARCH="$c/no-ffmpeg:$c/ff" -- --yes || fail "$name" "setup.sh failed" "$out"
grep -q "ffmpeg: $c/ff/ffmpeg" "$out" || fail "$name" "does not say where ffmpeg is" "$out"
! grep -q "brew install" "$out" || fail "$name" "asks to install ffmpeg although found" "$out"
pass "$name"

plist_of() { echo "$1/Library/LaunchAgents/local.garmin-music-manager.plist"; }

# well_formed <plist>: plutil where there is one (macOS), else Python's
# plistlib, else a simple check.
well_formed() {
    if command -v plutil >/dev/null 2>&1; then
        plutil -lint "$1" >/dev/null
    elif command -v python3 >/dev/null 2>&1; then
        python3 -I -c 'import plistlib,sys; plistlib.load(open(sys.argv[1],"rb"))' "$1"
    else
        head -n 1 "$1" | grep -q '^<?xml' && tail -n 1 "$1" | grep -q '^</plist>$'
    fi
}

name="login item: the plist runs the program, logs, and has a PATH with ffmpeg's folder"
fresh
mkdir -p "$c/ff"
printf '#!/bin/sh\nexit 0\n' >"$c/ff/ffmpeg"
chmod 755 "$c/ff/ffmpeg"
setup GMM_SETUP_OS=macos GMM_SETUP_FFMPEG_SEARCH="$c/ff" -- --yes || fail "$name" "setup.sh failed" "$out"
plist=$(plist_of "$home")
[ -f "$plist" ] || fail "$name" "no plist at $plist" "$out"
well_formed "$plist" || fail "$name" "plist is not well formed" "$plist"
grep -q "<string>local.garmin-music-manager</string>" "$plist" || fail "$name" "label" "$plist"
grep -q "<string>$home/.local/bin/gmm</string>" "$plist" || fail "$name" "program path" "$plist"
grep -q "<string>serve</string>" "$plist" || fail "$name" "serve" "$plist"
[ "$(grep -c "<string>$home/Library/Logs/garmin-music-manager.log</string>" "$plist")" = 2 ] \
    || fail "$name" "log path for stdout and stderr" "$plist"
grep -q "<string>$c/ff:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin</string>" "$plist" \
    || fail "$name" "PATH" "$plist"
tr -d ' \t\n' <"$plist" >"$c/flat"
grep -q '<key>RunAtLoad</key><true/>' "$c/flat" || fail "$name" "RunAtLoad" "$plist"
grep -q '<key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>' "$c/flat" \
    || fail "$name" "KeepAlive only after a crash" "$plist"
grep -q '<key>ThrottleInterval</key><integer>10</integer>' "$c/flat" || fail "$name" "ThrottleInterval" "$plist"
[ -d "$home/Library/Logs" ] || fail "$name" "no log folder" "$out"
pass "$name"

name="login item: --no-login-item writes none; on Linux there is none and it says how to start"
fresh
setup GMM_SETUP_OS=macos -- --yes --no-login-item || fail "$name" "setup.sh failed" "$out"
[ ! -e "$(plist_of "$home")" ] || fail "$name" "plist written with --no-login-item" "$out"
fresh
setup -- --yes --login-item || fail "$name" "setup.sh failed" "$out"
[ ! -e "$(plist_of "$home")" ] || fail "$name" "plist written on Linux" "$out"
grep -q "gmm serve" "$out" || fail "$name" "does not say how to start" "$out"
pass "$name"

name="the end names the page, the config, the log and what the watch needs"
fresh
setup GMM_SETUP_OS=macos -- --yes || fail "$name" "setup.sh failed" "$out"
grep -q "http://127.0.0.1:8377/" "$out" || fail "$name" "default address" "$out"
grep -q "$home/Library/Logs/garmin-music-manager.log" "$out" || fail "$name" "log" "$out"
grep -q "MTP" "$out" || fail "$name" "USB mode MTP" "$out"
grep -q "Garmin Express" "$out" || fail "$name" "Garmin Express" "$out"
grep -q 'export PATH="$HOME/.local/bin:$PATH"' "$out" || fail "$name" "no PATH line although not on PATH" "$out"
fresh
cfg=$(config_of "$home")
mkdir -p "$(dirname "$cfg")"
printf '[library]\nmusic = ["~/Music"]\n\n[server]\naddress = "127.0.0.2"\nport = 9123  # mine\n' >"$cfg"
setup PATH="$home/.local/bin:$PATH" -- --yes || fail "$name" "setup.sh failed" "$out"
grep -q "http://127.0.0.2:9123/" "$out" || fail "$name" "address from the config" "$out"
! grep -q 'export PATH=' "$out" || fail "$name" "PATH line although on PATH" "$out"
pass "$name"

# snapshot <file>: what is under the fake home, with a checksum of each file.
snapshot() {
    (cd "$home" && find . -type f | sort | while read -r f; do
        printf '%s %s\n' "$(cksum <"$f")" "$f"
    done) >"$1"
}

name="a second run changes nothing but the program"
fresh
setup GMM_SETUP_OS=macos -- --yes || fail "$name" "first run failed" "$out"
snapshot "$c/first"
setup GMM_SETUP_OS=macos -- --yes --music "~/Elsewhere" || fail "$name" "second run failed" "$out"
snapshot "$c/second"
cmp -s "$c/first" "$c/second" || fail "$name" "the home changed: $(diff "$c/first" "$c/second" | tr '\n' ' ')"
# A newer package: only the program changes.
printf '\n# newer\n' >>"$pkg/gmm"
setup GMM_SETUP_OS=macos -- --yes || fail "$name" "run with a newer program failed" "$out"
cmp -s "$pkg/gmm" "$home/.local/bin/gmm" || fail "$name" "program not replaced" "$out"
snapshot "$c/third"
[ "$(diff "$c/second" "$c/third" | grep -c '^[<>]')" = 2 ] \
    && diff "$c/second" "$c/third" | grep '^[<>]' | grep -q '\./\.local/bin/gmm$' \
    || fail "$name" "more than the program changed: $(diff "$c/second" "$c/third" | tr '\n' ' ')"
pass "$name"

name="--uninstall removes the program and the login item and keeps the config"
fresh
setup GMM_SETUP_OS=macos -- --yes || fail "$name" "setup failed" "$out"
cfg=$(config_of "$home")
cp -f "$cfg" "$c/before"
setup GMM_SETUP_OS=macos -- --uninstall || fail "$name" "--uninstall failed" "$out"
[ ! -e "$home/.local/bin/gmm" ] || fail "$name" "program still there" "$out"
[ ! -e "$(plist_of "$home")" ] || fail "$name" "login item still there" "$out"
cmp -s "$c/before" "$cfg" || fail "$name" "config changed or gone" "$out"
grep -q "$cfg" "$out" || fail "$name" "does not say where the config is" "$out"
setup GMM_SETUP_OS=macos -- --uninstall || fail "$name" "a second --uninstall failed" "$out"
pass "$name"

name="--help lists the flags, and changes nothing"
fresh
setup -- --help || fail "$name" "--help failed" "$out"
for flag in --music --podcasts --audiobooks --playlists --yes --login-item --no-login-item --uninstall --help; do
    grep -q -- "$flag" "$out" || fail "$name" "$flag not listed" "$out"
done
! grep -q GMM_SETUP "$out" || fail "$name" "test variables listed" "$out"
[ -z "$(ls -A "$home")" ] || fail "$name" "the home changed" "$out"
pass "$name"

# --- the written config loads in the real program ------------------------------

name="the written config loads in the program"
if [ -z "${GMM_TEST_BIN:-}" ]; then
    echo "skip $name (no GMM_TEST_BIN)"
elif ! command -v curl >/dev/null 2>&1 || ! command -v python3 >/dev/null 2>&1; then
    echo "skip $name (needs curl and python3)"
else
    fresh
    mkdir -p "$home/Music" "$home/My Podcasts" "$home/Books" "$home/Lists"
    setup -- --yes --music "~/Music" --podcasts "~/My Podcasts" \
        --audiobooks "$home/Books" --playlists "~/Lists" || fail "$name" "setup failed" "$out"
    # The app takes its port only from the config, and 8377 may be in use:
    # a copy of the written config with a free port added.
    port=$(python3 -I -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])')
    cp -f "$(config_of "$home")" "$c/config.toml"
    printf '\n[server]\nport = %s\n' "$port" >>"$c/config.toml"
    env HOME="$home" XDG_CACHE_HOME="$home/.cache" "$home/.local/bin/gmm" serve \
        --config "$c/config.toml" --simulated-watch "$c/watch" >"$c/serve.out" 2>&1 &
    pid=$!
    up=no
    i=0
    while [ $i -lt 100 ]; do
        if curl -sf "http://127.0.0.1:$port/api/status" >"$c/status" 2>/dev/null; then up=yes; break; fi
        kill -0 "$pid" 2>/dev/null || break
        sleep 0.1
        i=$((i + 1))
    done
    kill "$pid" 2>/dev/null
    wait "$pid" 2>/dev/null
    [ "$up" = yes ] || fail "$name" "the app did not serve with the written config" "$c/serve.out"
    pass "$name"
fi

echo "all cases passed"
