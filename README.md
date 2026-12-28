# garmin-music-manager

See what audio is on a Garmin watch, browse your own music library, and copy what you pick onto the watch over the USB cable. For Linux and macOS, two ways from the same code: `gmm serve`, which you use in a browser, and **Wristband**, the same thing as a desktop app with its own window. No Garmin account and no Garmin desktop software.

**Status: copies to a real watch and removes from it.** Browsing, search, filters, the listening state, and the whole copy (plan, convert, copy, check, cancel, retry) are built and tested on Linux and macOS. The connection to a real watch over USB (MTP) is built and has copied to a tactix 8 from a Mac. From Linux (Ubuntu) it lists, sends, reads back and deletes on the same watch; a whole copy through the app from Linux has not been done yet. Playlists are built and show in the watch's playlist menu. Removing from the watch is built; on the real watch it has run with test files only so far.

- [What it is and what it is measured against](docs/product/overview.md)
- [How it is built](docs/product/architecture.md)
- [Spec for slice 01](docs/sdlc/01-copy-to-watch/spec.md)
- [Spec for slice 02, playlists](docs/sdlc/02-playlists/spec.md)
- [Spec for slice 03, remove from the watch](docs/sdlc/03-remove-from-watch/spec.md)
- [Spec for slice 04, the desktop app](docs/sdlc/04-desktop-app/spec.md)
- [Decisions so far](docs/product/decided.md)

Target watches: tactix 8, and anything from the fēnix 8 generation on. It handles local files only: what streaming providers store on the watch cannot be reached over the cable.

## Install

You need Rust 1.90 or newer and ffmpeg. ffmpeg is used to convert files the watch cannot play; without it everything else still works.

Linux (Ubuntu shown; on Arch use `pacman -S rust ffmpeg`):

```sh
sudo apt install ffmpeg
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh    # Rust, if you have none
git clone https://github.com/sherzing/garmin-music-manager.git
cd garmin-music-manager
make install          # puts `gmm` into ~/.cargo/bin
```

macOS, with [Homebrew](https://brew.sh):

```sh
brew install rust ffmpeg
git clone https://github.com/sherzing/garmin-music-manager.git
cd garmin-music-manager
make install          # puts `gmm` into ~/.cargo/bin
```

If your shell does not find `gmm` afterwards, add `~/.cargo/bin` to your `PATH`.

## Install on another Mac

A Mac without Rust can take a package made on a Mac of the same kind (Apple silicon):

```sh
make package          # on the Mac with Rust: dist/garmin-music-manager-<version>-macos-arm64.tar.gz
```

Copy the archive over, then on the other Mac:

```sh
tar -xzf garmin-music-manager-<version>-macos-arm64.tar.gz
cd garmin-music-manager-<version>-macos-arm64
./setup.sh
```

`setup.sh` needs no sudo. It puts `gmm` into `~/.local/bin`, writes the config below from your answers when there is none, says whether it found ffmpeg, and can start the app at login (a LaunchAgent, logging to `~/Library/Logs/garmin-music-manager.log`). To update, run the new package's `setup.sh`: the config is kept. `./setup.sh --uninstall` removes the program and the login item and keeps the config and your library. `./setup.sh --help` lists the options for a run without questions.

## Wristband, the desktop app

Wristband shows the same page in its own window and needs no config file to start: on a first start it asks where your music is, and "Folders" changes that later. It uses the same config file as `gmm serve`, so the two can be used on the same computer; when `gmm serve` already runs, Wristband shows that one instead of starting a second.

There is no public download yet. The installers are built from this repository:

```sh
make dmg              # on a Mac (Apple silicon): dist/Wristband-<version>-macos-arm64.dmg
make deb              # Ubuntu 24.04 and newer:    dist/wristband_<version>_amd64.deb
make arch-package     # Arch:                      dist/wristband-<version>-1-x86_64.pkg.tar.zst
```

`make dmg` needs Rust on the Mac. `make deb` and `make arch-package` build and check in containers and need Docker, nothing else. Each target installs what it built on a clean system and opens the window there before it says it is done.

```sh
sudo apt install ./dist/wristband_<version>_amd64.deb       # Ubuntu
sudo pacman -U dist/wristband-<version>-1-x86_64.pkg.tar.zst   # Arch
```

On a Mac, open the dmg and drag Wristband to Applications. The dmg from `make dmg` is not signed with an Apple developer certificate: a copy that was downloaded has to be allowed once under System Settings, Privacy & Security, "Open Anyway".

On Linux the installers use the system's web view (WebKitGTK 4.1) and GTK 3; ffmpeg is recommended, not required. Removing Wristband leaves your config and your library's state.

## Say where your library is

Wristband writes this file for you (first start, "Folders"). For `gmm serve`, or to change other settings, edit it by hand.


Write `~/.config/garmin-music-manager/config.toml`, on Linux and macOS alike (or pass `--config <file>`, or set `GMM_CONFIG`). Without it the app starts with an empty library and says where to create it.

```toml
[library]
music = ["<library folder>/Music"]
podcasts = ["<library folder>/Podcasts"]
audiobooks = ["<library folder>/Audiobooks"]
playlists = ["<library folder>/Playlists"]   # optional

[convert]
ffmpeg = "ffmpeg"       # optional: the ffmpeg program, a name or a path

[server]
address = "127.0.0.1"   # one specific address; 0.0.0.0 and :: are refused
port = 8377
names = []              # host names the UI is reached by, besides the address,
                        # localhost and this computer's name, e.g. ["<name on your private network>"]
```

A library folder may start with `~` (your home folder) and may hold `*` in a folder name, such as `"<library folder>/*/Podcasts"`. Where library folders nest, the deepest one decides the kind. On a Mac, the Music app keeps its files in `~/Music/Music`. An unknown key (say `podcast` for `podcasts`) is an error that names the key.

## Run

```sh
gmm serve                               # then open http://127.0.0.1:8377/
gmm serve --simulated-watch <folder>    # the same, with a simulated watch
```

Plain `gmm serve` looks for a Garmin watch on the USB cable. On the watch, USB Mode must be MTP (on a tactix 8: Watch Settings → System → Advanced → USB Mode), and no other program may hold it: on macOS quit Garmin Express and Android File Transfer; on Linux the user needs access to the USB device (a udev rule for vendor `091e`). After a copy, unplug the watch so it can index the new files.

On a Mac laptop the system asks before a USB accessory new to it may connect ("Allow accessory to connect?"). The watch joins USB twice, first in Garmin's own mode and about a minute later as its music storage, so the first time the question comes twice. Until it is allowed the app says "No watch found". If the watch does not show after the second Allow, unplug it and plug it in again (seen once, on a Mac new to the watch).

On a Linux desktop two more things can be in the way (seen on Ubuntu 26.04):

- **The file manager takes the watch** as soon as it appears. The app then says "Another program holds the watch". Eject the watch in the file manager, or run `gio mount -l` to find its `mtp://` entry and `gio mount -u <that entry>`, then press Retry.
- **The watch may not offer its storage at all**: the app says "No watch found" although the watch is plugged in, and `lsusb` shows it as `091e:0003`. `usbreset 091e:0003` (from `usbutils`, no sudo needed with the udev rule) made it switch within 15 seconds.

With `--simulated-watch` the app treats the folder as the watch: it makes `Music/`, `Podcasts/`, `Audiobooks/` and `GARMIN/` there, shows audio files in them as on the watch, and copies into them. The page marks the watch as simulated.

To keep it running on Linux, a systemd user unit does it (`~/.config/systemd/user/gmm.service`, then `systemctl --user enable --now gmm`):

```ini
[Unit]
Description=garmin-music-manager

[Service]
ExecStart=%h/.cargo/bin/gmm serve
Restart=on-failure

[Install]
WantedBy=default.target
```

## What to know

- **Playlists.** Every `.m3u` and `.m3u8` file in or below a playlist folder is a playlist, named after the file. Each line names one audio file, by a path relative to the playlist file or a full path. Pick a playlist and its tracks are copied first, then the playlist itself, so it shows in the watch's playlist menu with the tracks in your order. Lines whose file is not there are named and left out; podcast episodes and audiobooks are left out too. A playlist on the watch that this app did not put there is never changed. Playlist files inside the music, podcast and audiobook folders (album track lists, for example) are not taken as playlists. Built and tested against a simulated watch and, for the parts that talk to the watch, against a tactix 8; the first copy of a real playlist is still to be confirmed on the watch.
- **Removing.** Tick what is on the watch (the place filter "On the watch" lists it; every file in the watch pane has a tick too; an album, a show's episodes or a book's files are one row there that opens, with one tick for all of it) and the tray shows what would go and how much room that makes; an album, show or book ticked whole in the watch pane is one line there. "Remove from the watch" asks once more before anything goes. Only what you ticked is removed, and the library is never touched. What exists only on the watch is listed apart and goes only with its own tick. A playlist the app wrote is written again without a track you remove; copying the playlist again brings the track back. "Pick all finished on the watch" ticks every finished episode and book in one step.
- **No login.** The app answers only requests whose host name is its own address, `localhost`, this computer's name or one of `[server] names`, and it changes something only for its own page (a JSON request, from no other origin). A request from anywhere else gets a one-line 403. By default it listens on this computer only.
- **Converting.** Files the watch cannot play (FLAC, Ogg Vorbis, Opus, WMA, Apple Lossless) are converted to MP3 during a copy, keeping their tags and cover art. The app finds ffmpeg on the PATH, in `/opt/homebrew/bin` or in `/usr/local/bin`, or uses the program named under `[convert] ffmpeg`. Without ffmpeg those files are named as not copied and the rest still copies.
- **Your library is only read.** The one thing the app writes into it is a hidden folder, `.garmin-music-manager`, in the first music folder: it holds the listening state and the record of what was copied, so every computer that uses the same library sees the same state. If that folder cannot be written, the state is kept next to the config file.
- **A shaky cable.** When the connection to the watch breaks for a moment, the app takes the watch again by itself. A copy that was cut waits for the watch, up to two minutes, and goes on with what is left, at most three times; its result says how often that happened.
- **Cache.** An index of the last scan is kept in `$XDG_CACHE_HOME/garmin-music-manager/` (else `~/.cache/garmin-music-manager/`), so a later start shows the library at once and picks up changes in the background. It is safe to delete.

## Develop

```sh
make check                              # format check, lint, all tests, licence check
make check-remote REMOTE=<ssh host>     # the same on another computer, for the other operating system
make check-desktop                      # the same for Wristband's window program (needs the window libraries)
make check-desktop-linux                # that check in a container, for a Linux computer without them
cargo run -- serve --simulated-watch <folder>
```

`make check` needs ffmpeg (the tests convert audio with it) and Chromium or Google Chrome (the browser tests drive the page in a headless browser). The tests find the browser in the usual places; name another one with `GMM_CHROME=<path to the browser program>`. Tests fail, never skip, when either is missing. The same checks run on GitHub for Linux and macOS.

## Licence

[MIT](LICENSE). This is an independent project and is not affiliated with Garmin.

The installers carry the licence notices of every package compiled in (`THIRD-PARTY-LICENSES.txt`). Those are MIT, Apache-2.0 or BSD licensed, plus one unchanged package under the Mozilla Public License 2.0; `make check` fails on anything else.
