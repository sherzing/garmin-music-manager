#!/bin/sh
# Sets up garmin-music-manager for this user: run it from the unpacked
# package folder, beside the gmm program. No sudo; everything goes below the
# home folder. Safe to run again: it replaces the program and keeps the
# config. ./setup.sh --help lists the options.
#
# For tests only (not in --help):
#   GMM_SETUP_NO_LAUNCHCTL=1   write the login item but do not run launchctl
#                              or xattr.
#   GMM_SETUP_OS=macos|linux   take this operating system instead of uname's.
#   GMM_SETUP_FFMPEG_SEARCH=<folder>:<folder>
#                              look for ffmpeg only in these folders, instead
#                              of the PATH, /opt/homebrew/bin, /usr/local/bin.
# Paths follow $HOME, so a fake HOME keeps everything in a temp folder.

set -u

here=$(cd "$(dirname "$0")" && pwd)

case ${GMM_SETUP_OS:-$(uname -s)} in
    macos | Darwin) os=macos ;;
    *) os=other ;;
esac
no_launchctl=no
[ "${GMM_SETUP_NO_LAUNCHCTL:-}" = 1 ] && no_launchctl=yes

bin_dir=$HOME/.local/bin
config=$HOME/.config/garmin-music-manager/config.toml
label=local.garmin-music-manager
plist=$HOME/Library/LaunchAgents/$label.plist
log=$HOME/Library/Logs/garmin-music-manager.log

yes=no
login_item=ask
uninstall=no
# Folders per kind, one per line.
music=""
podcasts=""
audiobooks=""
playlists=""

nl='
'
# add <list> <folder>: appends a folder to the list variable named <list>.
add() {
    eval "_cur=\$$1"
    if [ -n "$_cur" ]; then _cur="$_cur$nl$2"; else _cur=$2; fi
    eval "$1=\$_cur"
}

# needs_value <option> <count of arguments left>
needs_value() {
    [ "$2" -ge 2 ] || { echo "$1 needs a folder (see ./setup.sh --help)" >&2; exit 2; }
}

usage() {
    cat <<'USAGE'
Usage: ./setup.sh [options]

Installs gmm into ~/.local/bin, writes ~/.config/garmin-music-manager/config.toml
when there is none (asking for your folders), checks for ffmpeg, and on macOS
can start the app at login. Run it again to update the program; the config is
kept. No sudo needed.

Options:
  --music <folder>       a music folder (repeat for more; default ~/Music)
  --podcasts <folder>    a podcast folder (optional, repeatable)
  --audiobooks <folder>  an audiobook folder (optional, repeatable)
  --playlists <folder>   a folder of .m3u/.m3u8 playlists (optional, repeatable)
  --yes                  ask nothing: take the defaults for what is not given
  --login-item           start the app at login (macOS; the default)
  --no-login-item        do not start the app at login
  --uninstall            remove the program and the login item; keep the
                         config, the log and your library
  --help                 show this
USAGE
}

while [ $# -gt 0 ]; do
    case $1 in
        --help | -h) usage; exit 0 ;;
        --yes | -y) yes=yes ;;
        --login-item) login_item=yes ;;
        --uninstall) uninstall=yes ;;
        --no-login-item) login_item=no ;;
        --music | --podcasts | --audiobooks | --playlists)
            needs_value "$1" $#
            add "${1#--}" "$2"
            shift
            ;;
        --music=* | --podcasts=* | --audiobooks=* | --playlists=*)
            opt=${1%%=*}
            add "${opt#--}" "${1#*=}"
            ;;
        *) echo "Unknown option: $1 (see ./setup.sh --help)" >&2; exit 2 ;;
    esac
    shift
done

# --- uninstall -----------------------------------------------------------------

if [ "$uninstall" = yes ]; then
    if [ -f "$plist" ]; then
        if [ "$no_launchctl" = no ]; then
            launchctl bootout "gui/$(id -u)" "$plist" >/dev/null 2>&1 || true
        fi
        rm -f "$plist" || exit 1
        echo "Removed the login item: $plist"
    fi
    if [ -e "$bin_dir/gmm" ]; then
        rm -f "$bin_dir/gmm" || exit 1
        echo "Removed the program: $bin_dir/gmm"
    fi
    echo "Kept your config: $config"
    echo "Kept the app's state in your library (the hidden folder .garmin-music-manager in the first music folder)."
    if [ -e "$log" ]; then
        echo "Kept the log: $log"
    fi
    echo "Delete those yourself if you want them gone."
    exit 0
fi

# --- the program -------------------------------------------------------------

# A downloaded or copied package is marked by macOS as from elsewhere, and
# such a program is refused. Take the mark off this folder's files.
if [ "$os" = macos ] && [ "$no_launchctl" = no ]; then
    xattr -dr com.apple.quarantine "$here" 2>/dev/null || true
    echo "Removed the macOS download mark (quarantine) from the package files."
fi

if ! "$here/gmm" --version >/dev/null 2>&1; then
    echo "The program in this package does not run on this computer: the package is for Apple-silicon Macs."
    exit 1
fi

mkdir -p "$bin_dir" || exit 1
cp -f "$here/gmm" "$bin_dir/.gmm.new" && chmod 755 "$bin_dir/.gmm.new" \
    && mv -f "$bin_dir/.gmm.new" "$bin_dir/gmm" || { echo "Could not install $bin_dir/gmm"; exit 1; }
echo "Installed the program: $bin_dir/gmm"

# --- the config --------------------------------------------------------------

# toml_list <folder>...: a TOML list of strings, one per line in $1.
toml_list() {
    printf '%s\n' "$1" | awk '
        BEGIN { printf "[" }
        NF {
            gsub(/\\/, "\\\\"); gsub(/"/, "\\\"")
            printf "%s\"%s\"", (n++ ? ", " : ""), $0
        }
        END { printf "]" }'
}

# ask <question> <default>: prints the answer, or the default for an empty
# answer or no input. With --yes it asks nothing.
ask() {
    if [ "$yes" = yes ]; then
        printf '%s\n' "$2"
        return
    fi
    if [ -n "$2" ]; then printf '%s [%s]: ' "$1" "$2" >&2; else printf '%s: ' "$1" >&2; fi
    _ans=""
    read -r _ans || true
    [ -t 0 ] || echo >&2
    if [ -n "$_ans" ]; then printf '%s\n' "$_ans"; else printf '%s\n' "$2"; fi
}

if [ -f "$config" ]; then
    echo "Kept your config: $config"
else
    if [ -z "$music$podcasts$audiobooks$playlists" ] && [ "$yes" = no ]; then
        echo "Where is your library? Press Return for the default; leave a folder empty for none."
        music=$(ask "Music folder" "~/Music")
        podcasts=$(ask "Podcast folder (optional)" "")
        audiobooks=$(ask "Audiobook folder (optional)" "")
        playlists=$(ask "Playlist folder (optional)" "")
    fi
    [ -n "$music" ] || music="~/Music"
    mkdir -p "$(dirname "$config")" || exit 1
    {
        echo "# Written by setup.sh. Folders may start with ~ (your home folder)."
        echo "# More options: config.example.toml in the package."
        echo ""
        echo "[library]"
        echo "music = $(toml_list "$music")"
        [ -z "$podcasts" ] || echo "podcasts = $(toml_list "$podcasts")"
        [ -z "$audiobooks" ] || echo "audiobooks = $(toml_list "$audiobooks")"
        [ -z "$playlists" ] || echo "playlists = $(toml_list "$playlists")"
    }>"$config.new" && mv -f "$config.new" "$config" || { echo "Could not write $config"; exit 1; }
    echo "Wrote your config: $config"
fi

# --- ffmpeg --------------------------------------------------------------------

# Looked for where the app looks: the PATH, then /opt/homebrew/bin and
# /usr/local/bin (a login item gets neither the shell's PATH nor Homebrew's).
ffmpeg=""
search=${GMM_SETUP_FFMPEG_SEARCH:-$PATH:/opt/homebrew/bin:/usr/local/bin}
_ifs=$IFS
IFS=:
for dir in $search; do
    [ -n "$dir" ] || continue
    if [ -f "$dir/ffmpeg" ] && [ -x "$dir/ffmpeg" ]; then
        ffmpeg=$dir/ffmpeg
        break
    fi
done
IFS=$_ifs
if [ -n "$ffmpeg" ]; then
    echo "Found ffmpeg: $ffmpeg"
else
    echo "ffmpeg was not found. Files the watch cannot play (FLAC, Ogg, Opus, ...) will not be copied until it is there. Get it with:"
    echo "    brew install ffmpeg"
fi

# --- start at login (macOS) ------------------------------------------------------

# xml <text>: the text with &, < and > escaped.
xml() { printf '%s' "$1" | sed -e 's/&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g'; }

# The PATH the app gets at login: ffmpeg's folder first, then Homebrew's and
# the system's.
login_path=/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin
if [ -n "$ffmpeg" ]; then
    ff_dir=$(dirname "$ffmpeg")
    case ":$login_path:" in
        *":$ff_dir:"*) ;;
        *) login_path=$ff_dir:$login_path ;;
    esac
fi

write_plist() {
    mkdir -p "$(dirname "$plist")" "$(dirname "$log")" || return 1
    cat >"$plist.new" <<PLIST || return 1
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>$label</string>
    <key>ProgramArguments</key>
    <array>
        <string>$(xml "$bin_dir/gmm")</string>
        <string>serve</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <dict>
        <key>SuccessfulExit</key>
        <false/>
    </dict>
    <key>ThrottleInterval</key>
    <integer>10</integer>
    <key>StandardOutPath</key>
    <string>$(xml "$log")</string>
    <key>StandardErrorPath</key>
    <string>$(xml "$log")</string>
    <key>EnvironmentVariables</key>
    <dict>
        <key>PATH</key>
        <string>$(xml "$login_path")</string>
    </dict>
</dict>
</plist>
PLIST
    mv -f "$plist.new" "$plist"
}

# Loads the login item, or reloads it so it runs the new program.
load_plist() {
    [ "$no_launchctl" = no ] || return 0
    domain=gui/$(id -u)
    launchctl bootout "$domain" "$plist" >/dev/null 2>&1 || true
    # Right after a bootout, bootstrap can fail for a moment: try a few times.
    _try=1
    while ! launchctl bootstrap "$domain" "$plist" 2>/dev/null; do
        [ $_try -lt 5 ] || return 1
        _try=$((_try + 1))
        sleep 1
    done
}

started=no
if [ "$os" = macos ]; then
    if [ "$login_item" = ask ]; then
        case $(ask "Start the app at login? (y/n)" "y") in
            [nN]*) login_item=no ;;
            *) login_item=yes ;;
        esac
    fi
    if [ "$login_item" = yes ]; then
        write_plist || { echo "Could not write $plist"; exit 1; }
        echo "Login item: $plist"
        if load_plist; then
            started=yes
            [ "$no_launchctl" = yes ] || echo "Started the app (it starts again at every login)."
        else
            echo "Could not start the login item. Try: launchctl bootstrap gui/$(id -u) $plist"
        fi
    fi
fi

# --- the end -----------------------------------------------------------------------

# server_value <key>: the value of <key> under [server] in the config,
# without quotes or a comment; empty when it is not set there.
server_value() {
    awk -v key="$1" '
        /^[ \t]*\[/ { in_server = ($0 ~ /^[ \t]*\[server\][ \t]*(#.*)?$/); next }
        in_server {
            line = $0
            sub(/^[ \t]+/, "", line)
            if (index(line, key) != 1) next
            rest = substr(line, length(key) + 1)
            if (rest !~ /^[ \t]*=/) next
            sub(/^[ \t]*=[ \t]*/, "", rest)
            if (rest ~ /^"/) { sub(/^"/, "", rest); sub(/".*$/, "", rest) }
            else { sub(/[ \t]*#.*$/, "", rest); sub(/[ \t]+$/, "", rest) }
            print rest
            exit
        }' "$config" 2>/dev/null
}
address=$(server_value address)
port=$(server_value port)
[ -n "$address" ] || address=127.0.0.1
[ -n "$port" ] || port=8377
case $address in *:*) address="[$address]" ;; esac

echo ""
case ":$PATH:" in
    *":$bin_dir:"*) ;;
    *)
        echo "$bin_dir is not on your PATH. To run gmm by name, add this line to ~/.zshrc (or your shell's profile):"
        echo '    export PATH="$HOME/.local/bin:$PATH"'
        ;;
esac
if [ "$started" = no ]; then
    case ":$PATH:" in
        *":$bin_dir:"*) echo "Start the app with:  gmm serve" ;;
        *) echo "Start the app with:  $bin_dir/gmm serve" ;;
    esac
fi
echo "The page:  http://$address:$port/"
echo "Config:    $config"
if [ "$os" = macos ]; then
    echo "Log:       $log"
fi
echo "On the watch, set USB Mode to MTP."
echo "Quit Garmin Express (and Android File Transfer): only one program can hold the watch."
