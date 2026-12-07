---
status: accepted 2026-12-07 (D-28)
---

# One Rust program, and the watch behind a port

The tool has to run on Linux and macOS, install as one thing, and survive watch software updates. We build it as a single Rust program that holds the core, a small HTTP server and the web UI, and we put everything that touches the watch behind one boundary, the **watch port** (list, free space, send, delete, read). The first implementation of the port uses `mtp-rs`, a pure-Rust MTP library (MIT OR Apache-2.0) that speaks USB directly and needs no system packages on either OS. A simulated watch implements the same port for tests.

## Considered options

- **The desktop's file service (gvfs) on Linux.** No USB code to write, but Linux only, slow, and it blocks when the watch hangs. macOS in slice 1 rules it out.
- **libmtp (C library).** The most proven with Garmin watches, but it needs a system package and a C toolchain on each OS, and its calls cannot be cancelled. It stays as the fallback behind the watch port if `mtp-rs` cannot write to the tactix 8.
- **A desktop app shell (Tauri, Electron).** More to install and maintain than a browser tab. A local web UI also leaves the door open for an Omarchy bar panel that talks to the same HTTP API.

## Consequences

- `mtp-rs` is young, and writing to a Garmin watch with it is unproven until our probe shows it. The watch port is what keeps a swap to libmtp cheap.
- Only one program can hold the watch at a time. The desktop's own MTP service usually grabs it first, so the app has to detect that and say so.
- Converting needs the `ffmpeg` program on the computer. It is not bundled.
- The UI is plain HTML, CSS and JavaScript embedded in the program. There is no build step for the front end.
