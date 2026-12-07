# garmin-music-manager

See what audio is on a Garmin watch, browse your own music library, and copy what you pick onto the watch over the USB cable. One program for Linux and macOS that serves a local web UI. No Garmin account and no Garmin desktop software.

**Status: early build.** Nothing here copies to a watch yet. The first slice is specified and being built:

- [What it is and what it is measured against](docs/product/overview.md)
- [Spec for slice 01](docs/sdlc/01-copy-to-watch/spec.md)
- [Why one Rust program with the watch behind a port](docs/product/adr/001-one-rust-program-with-a-watch-port.md)
- [Decisions so far](docs/product/decided.md)

Target watches: tactix 8, and anything from the fēnix 8 generation on. It handles local files only: what streaming providers store on the watch cannot be reached over the cable.

## Licence

[MIT](LICENSE). This is an independent project and is not affiliated with Garmin.
