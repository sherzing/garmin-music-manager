# garmin-music-manager

See what audio is on a Garmin watch, browse your own music library, and copy what you pick onto the watch over the USB cable. One program for Linux and macOS that serves a local web UI. No Garmin account and no Garmin desktop software.

**Status: early build.** Nothing here copies to a watch yet. The first slice is specified and being built:

- [What it is and what it is measured against](docs/product/overview.md)
- [Spec for slice 01](docs/sdlc/01-copy-to-watch/spec.md)
- [Why one Rust program with the watch behind a port](docs/product/adr/001-one-rust-program-with-a-watch-port.md)
- [Decisions so far](docs/product/decided.md)

Target watches: tactix 8, and anything from the fēnix 8 generation on. It handles local files only: what streaming providers store on the watch cannot be reached over the cable.

## Build and run

Needs Rust 1.90 or newer (cargo). Checking also needs ffmpeg (`apt install ffmpeg`, `brew install ffmpeg`): the tests convert audio with it. And it needs Chromium or Google Chrome: the browser tests drive the page in a headless browser. They find Google Chrome or Chromium in the usual places; name another one with `GMM_CHROME=<path to the browser program>`.

```sh
make check            # format check, lint, tests
cargo run -- serve    # serves the UI on http://127.0.0.1:8377/
```

The config file is `~/.config/garmin-music-manager/config.toml` (or `--config <file>`, or `GMM_CONFIG`). Without it the app starts with an empty library. Example:

```toml
[library]
music = ["<library folder>/Music"]
podcasts = ["<library folder>/Podcasts"]
audiobooks = ["<library folder>/Audiobooks"]

[convert]
ffmpeg = "ffmpeg"       # optional: the ffmpeg program, a name or a path

[server]
address = "127.0.0.1"   # one specific address; 0.0.0.0 and :: are refused
port = 8377
names = []              # host names the UI is reached by, besides the address,
                        # localhost and this computer's name, e.g. ["<name on your private network>"]
```

The app has no login, so it answers only requests whose host name is one of those, and it changes something only for its own page (a JSON request, from no other origin). A request from anywhere else gets a one-line 403.

No real watch is built in yet, so the app reports "no watch". To try the watch side, run it with a simulated watch kept in a folder of your choice (it makes `Music/`, `Podcasts/`, `Audiobooks/` and `GARMIN/` there; audio files you put in those folders show as on the watch):

```sh
cargo run -- serve --simulated-watch <folder>
```

Files the watch cannot play (FLAC, Ogg Vorbis, Opus, WMA, Apple Lossless) are converted to MP3 during a copy with the ffmpeg program, keeping their tags and cover art; the library files are never changed. The app finds ffmpeg on the PATH, in `/opt/homebrew/bin` or in `/usr/local/bin`, or uses the program named under `[convert] ffmpeg`. Without ffmpeg everything else still copies, and the files that need converting are named as not copied.

A library folder may start with `~` (your home folder) and may hold `*` in a folder name, such as `"<library folder>/*/Podcasts"`. Where library folders nest, the deepest one decides the kind. An unknown key (say `podcast` for `podcasts`) is an error that names the key.

The app never writes into a library folder. It keeps an index of the last scan in `$XDG_CACHE_HOME/garmin-music-manager/` (else `~/.cache/garmin-music-manager/`), on Linux and macOS alike, so a later start shows the library at once and picks up changes in the background.

## Licence

[MIT](LICENSE). This is an independent project and is not affiliated with Garmin.
