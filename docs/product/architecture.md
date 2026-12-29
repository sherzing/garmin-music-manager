# Architecture

_Living doc: the structure as built, updated at every slice fold-back. Last update: 2026-12-15, with slice 04 (the desktop app) built._

## One core, two programs

`gmm` is one Rust package: the library `garmin_music_manager` and the binary `gmm`. `gmm serve` reads the dotfile, scans the library in the background, holds the watch, and serves one page plus a JSON API on this computer (default `127.0.0.1:8377`). The page is plain HTML, CSS and JavaScript in `ui/`, embedded into the binary when it is built; there is no build step for it. The only outside program is `ffmpeg`, called to convert files the watch cannot play. Why this shape: [ADR 001](adr/001-one-rust-program-with-a-watch-port.md).

```
page (ui/)  ⇄  HTTP API (api, copy_api) behind the guard
                 │
                 ├─ listing ── library index + what is on the watch + listening state
                 ├─ scanner ── library (walk → tags → group → cache)
                 └─ copy ───── convert (ffmpeg, kind tag) ── watch keeper ── watch port
                                                                              ├─ simulated watch (a folder)
                                                                              └─ real watch over USB (MTP)
```

The same core runs in two programs:

- **The terminal version**, `gmm serve`: the core plus nothing; the page is opened in a browser. It listens where the dotfile says.
- **The desktop app**, `wristband` (the app "Wristband", in `desktop/`): the core plus its own window, which shows the same page in the system's web view (WKWebView on macOS, WebKitGTK on Linux). It always listens on this computer only, on port 8377 when that is free, else on a free port.

`wristband` is a second package in the same workspace. The default build and `make check` leave it out, so the core and `gmm` build on a computer without the window libraries.

## Parts

| Part | Files | Job |
|---|---|---|
| Dotfile | `src/config.rs` | Reads `~/.config/garmin-music-manager/config.toml`: library folders per kind, playlist folders, listen address and port, the ffmpeg program. A missing file means an empty library and a note saying where to create it. |
| Library | `src/library/`, `src/scanner.rs` | Walks the folders, reads tags, groups files into pick units (album, track, show with episodes, book), and searches them. The index is cached, so a later start shows the last scan at once. The scan publishes its growth every few seconds. Playlist folders are read as well (`src/library/playlist.rs`): every `.m3u` and `.m3u8` file is a playlist, and each entry is matched to a library file (exact path, else without regard to case when one file fits), is a track from outside the music folders taken by its tags, is left out (not music), or is not found. |
| Watch port | `src/watch/mod.rs` | The one boundary to the watch: open, name, space, list, create folder, send, delete, read. Everything else in the program talks to the watch only through it. It also gives the lists in the watch's music folder, each read into its tracks (`src/watch/playlist.rs`). |
| Real watch | `src/watch/mtp.rs` | The watch port over MTP, on the `mtp-rs` library. Finds the watch in the system's own USB listing, which opens nothing, by its USB vendor and an interface that speaks MTP, never by a model list, and opens only that one device. Holds the watch with one session and lets go of all of it when the session ends. Refuses a name that is already in a folder before sending, without regard to case. Never lists or reads below `GARMIN/` and never keeps the serial number. It looks for the watch in the system's own USB listing, which opens nothing: a watch just plugged in is a plain Garmin device for its first seconds, and opening it then keeps it from switching to MTP. A Garmin device that shows no MTP is never opened; it is reported as a watch not offering its music storage (a calm waiting line for the first 90 s: the real watch took 47 s from plugging in to offering MTP). A wake resets that device's USB connection and nothing else. `gmm serve` uses it unless told to simulate. A list is sent as an M3U playlist object (format `0xBA11`). |
| Simulated watch | `src/watch/simulated.rs` | A watch port backed by a folder, with switches for the failures a real watch shows: unplugged, held by another program, stops answering, drops a file, refuses a reused name. Tests run against it, and `gmm serve --simulated-watch <folder>` uses it. It treats a list as the real watch does: rewrites it into the watch's own form after the first read, drops entries whose file is missing, and lists each track of a list a second time until it is unplugged. |
| Watch keeper | `src/watch/keeper.rs` | One thread owns the watch: it keeps looking for it, holds the one session, polls free space, and runs each copy and each removal, one at a time. Nothing else touches the watch. A held watch lost as unplugged is taken again at once, and for up to 2.5 seconds, before anything is shown, so a break of a moment at the plug is ridden out. |
| On the watch | `src/on_watch.rs` | Decides whether a library file is on the watch: by the copy record, else by tags, else by file name and size. Also decides whether a playlist is on the watch: a list of its name with the same tracks in the same order. A list of that name the tool did not write means "name taken". |
| Listing | `src/listing.rs` | Joins library, watch and listening state into what the page shows, with the kind, place and listening filters. |
| State | `src/store.rs` | The state file: listening state per episode and book, the record of what this tool copied, the lists it wrote, names that must not be used again, and the send under way. Written only on a change, through a temp file and a rename. |
| Copy | `src/copy.rs`, `src/copy_api.rs` | Plans a copy (what fits, what is already there, what needs converting), then runs it file by file: convert if needed, send, check by listing, record. Supports cancel and retry, and cleans up its own half-sent file the next time it sees the watch. A copy the watch went away from waits up to two minutes for it and goes on with what is left, at most three times per copy. A picked playlist brings its tracks first and then its list: written into the watch's music folder, read back until the watch's own form is seen, and compared with what was sent. |
| Remove | `src/remove.rs`, `src/remove_api.rs` | Plans a removal of what is ticked (what goes by name, the space that comes free, what the watch holds as the only copy, the lists touched) and gives the plan a key. A watch folder ticked whole in the watch pane is one named item in the plan, as an album ticked in the list is; the rule for what a watch folder is stands here and in the page's watch pane. The run looks at the watch afresh and removes nothing when the key no longer fits. Then: lists this tool wrote are written again without a track that goes, files are deleted one by one and each is looked for by listing, folders left empty go last. A removed name is noted as never to be used again before the delete is issued. A break ends a removal; it does not go on by itself. |
| Convert | `src/convert.rs` | Finds and runs ffmpeg, writes the Podcast or Audiobook genre on the copy that is sent, and removes every temp file. |
| API | `src/api.rs`, `src/copy_api.rs`, `src/remove_api.rs` | The JSON endpoints and the embedded page. The list of endpoints is in `AGENTS.md`. The page's files carry a build (a hash of the three files) in their addresses and in the status. |
| Guard | `src/guard.rs` | Refuses requests that do not come from the page itself: the `Host` must be this computer, and a change must be a same-origin JSON request. |
| Page | `ui/` | In the desktop app, the folders screen (the first-start screen, and "Folders" in the library pane) in place of the panes while it shows. Two panes: the watch on the left, the library with search, filters and the tray for copying and removing on the right. One tick per row serves both; every file and list in the watch pane has a tick as well. In the watch pane, files that share a folder on the watch are one row that opens to them, with one tick for all (grouped in the page, from the same listing). It polls the API and follows the watch without a reload. A page that is older than the app behind it reloads itself once when nothing is ticked, else it says so. |
| Log | `src/log.rs` | Every line the program writes about the watch and about copies: what USB shows of the watch when it is lost or not offering its storage, and each copy started, refused, waiting, gone on and ended. Lines to stderr start with the UTC time, unless systemd's journal stamps them. Never the watch's serial number. |
| Package | `packaging/` | `make package` makes an archive with the program and `setup.sh` for a computer of the same kind without Rust. The script stays below the home folder, needs no sudo, keeps an existing dotfile, and on macOS can start the app at login. |

| Desktop core | `src/desktop.rs` | The desktop app without its window: `desktop::open` starts the core for the config file and says what the window has to show. It keeps one instance per config file (a lock file; a second start asks the first to come to the front and ends), shows the terminal version instead of starting a second core when one already runs on this computer, says whether quitting needs a question (a copy or a removal runs), and on quitting stops the job as an unplug would and lets go of the watch. Tested without any window. |
| Folders | `src/folders.rs`, `src/config_writer.rs` | Choosing the library folders on the page, in the desktop app only: reads them, checks them, writes only the folder lists into the dotfile (every other setting, comment and the layout stay; temp file and rename; nothing written when nothing changed), and swaps the dotfile, the scan and the state as one unit while the app keeps running and the watch stays held. The copy record of the folders before is kept, in memory, while it still notes the send of an audio file an unplug cut off: the part of that file is removed when the watch is next taken, whatever the folders are then, and its name is barred for the new folders from the change on. Refused while a copy or a removal runs, and always in the terminal version. |
| Window | `desktop/` | The program `wristband`: one window titled "Wristband" on the core's page, the Mac's menu with Quit and the edit keys, the question before quitting during a job, the system's folder dialog for the page's "Choose", and `--self-check` (opens the window on a simulated watch and a small library it makes, reads from the page what it shows, opens "Folders" and reads that screen too, prints all of it as JSON). All decisions are in the desktop core; this program only shows. |
| Installers | `packaging/build-release.sh`, `packaging/macos/`, `packaging/linux/`, `packaging/arch/`, `packaging/third-party-licenses.py` | `make dmg` (on a Mac), `make deb` and `make arch-package` (in containers) build the app and its installer and then check it: content, a clean install, the self-check from the installed program, removal and upgrade keeping the dotfile. The release build holds no home path and carries the notices of every package compiled in; a package outside the licence rule fails the build. |
| Release build | `.github/workflows/release.yml`, `packaging/macos/signed-dmg.sh`, `packaging/macos/signing-setup.sh` | On a version tag, or started by hand, GitHub builds the three installers and attaches them with their checksums to a draft release; nothing is published. Signing and notarising the dmg is one more job that exists only once my signing setup is done and that waits for my approval. |

`probe/` is a separate small program for finding out how the real watch behaves. It is not part of `gmm` and not part of `make check`.

## Where data lives

| What | Where | Notes |
|---|---|---|
| Dotfile | `~/.config/garmin-music-manager/config.toml` | Written by the user, one per computer. The desktop app's Folders screen writes the folder lists into it and nothing else. Both programs read the same file. |
| Lock file | `config.toml.lock` beside the dotfile | Held by the running desktop app; it names where to ask that app to come to the front. |
| State file | `<first music folder>/.garmin-music-manager/state.json` | Travels with the library, so every computer that mounts the library sees the same state. Falls back to the config folder when the library cannot be written. |
| Library index | `~/.cache/garmin-music-manager/` | A cache; safe to delete. |
| Temp files | `<system temp>/garmin-music-manager/` | Converted and tagged copies, removed after each send. |

## Rules the structure keeps

- The library is only read. The one thing written into it is the hidden state folder.
- Only one part talks to the watch (the keeper, through the port), and only one session is open at a time.
- A file on the watch is never overwritten, and a name the tool removed is never used again. Every copy is checked by listing the watch afterwards.
- The tool deletes on the watch in two cases only. Its own half-sent file, and only when that file is smaller than the full size it noted before sending. And what I ticked and confirmed for removal: audio files and lists inside Music, Podcasts and Audiobooks, and folders that removal left empty. Nothing else on the watch can be named to a removal; the watch port itself refuses a folder that is not empty and anything below the watch's own system folder.
- A removal takes two presses, and the second removes exactly what the plan showed or nothing: the plan's key is checked against the watch as it is then.
- A copy replaces a list on the watch only when the state file records that this tool wrote it; a list from elsewhere is never touched by a copy, also when it has the name of a picked playlist. A removal writes a list this tool wrote again without a track that goes. A list from elsewhere goes only when I tick that list itself and say that the only copy may go.
- The watch's identity file is never read into anything that is stored, logged or shown.
- The API listens on this computer only, unless the dotfile names another address. It never listens on every address. The desktop app listens on this computer only, whatever the dotfile names.
- One holder of the watch per computer: a second start of the desktop app brings the first window to the front, and with the terminal version already running the window shows that one instead of starting a second core.
- Both programs let go of the watch before they end.
- What is shipped is compiled only from packages under MIT, Apache-2.0 or BSD licences, plus one unchanged MPL-2.0 package the window libraries bring (`option-ext`); the build fails on anything else. The system's web view and toolkit are used as installed and are never shipped.
- Nothing becomes public by a build: releases are drafts until I publish one.

## How the watch joins USB

Measured on the tactix 8 from macOS on 2026-12-14, in the kernel lines of the system's own log.

- A plugged-in watch first shows as USB product `091e:0003` (Garmin's own mode, no MTP). About 45 to 60 seconds later it leaves the bus for a quarter of a second and comes back as `091e:52a7`, which offers MTP. Until then the app says the watch is not offering its music storage yet and opens nothing.
- The connection at the plug can break for a few milliseconds ("hardware connection lost" in the kernel's words), and the watch is back at once with the same product. This happened many times in one morning, bunched while the watch was being handled. A break of seconds makes the watch start over in Garmin mode.
- The app rides out a break of a moment: it takes the watch again before it shows anything, and a copy that was cut goes on by itself (D-81). A watch that comes back in Garmin mode shows as not offering its storage, and a pulled cable still shows within 5 seconds.
- The app never opens a Garmin device that shows no MTP, and wakes a stuck watch only when asked (D-58, D-60).

## How the watch treats a playlist

Measured on the tactix 8 (software 24.20); the details are in `docs/sdlc/02-playlists/research.md`.

- A playlist is a `.m3u` or `.m3u8` file in the watch's music folder. The watch's Playlists menu shows it by its file name, with the tracks in the order of the file.
- Some seconds after it gets a list, the watch rewrites the file into its own form (its own path style, capitals, no comment lines). Repeated tracks are kept. An entry whose file is not on the watch is dropped without an error, so the app compares what it reads back with what it sent.
- While the watch stays plugged in after a list was written, it lists each track of the list a second time. The app counts such a file once. After an unplug the doubles are gone.

## Tests

Tests exist only at these seams, each driven from outside:

| Seam | Test files | Runs against |
|---|---|---|
| Watch port | `tests/watch_port.rs` | One contract suite, three ways: the simulated watch; the real watch's code over `mtp-rs`'s folder-backed virtual device; and the real watch itself when `GMM_REAL_WATCH=1` is set, one test at a time, with `gmm-test-*` names only. |
| Library | `tests/library.rs`, `tests/library_first_scan.rs`, `tests/library_playlists.rs` | Fixture folders with one-second audio files. |
| Copy | `tests/copy.rs`, `tests/copy_playlists.rs` | Fixture library, simulated watch, real ffmpeg. |
| Remove | `tests/remove.rs`, `tests/remove_playlists.rs` | Fixture library, simulated watch; ticks, the watch as seen and the state file in, plan and result out. |
| HTTP API | `tests/http_*.rs` | The program started in the test, over real HTTP. |
| Browser | `tests/browser/` | A headless Chromium driving the real page. |
| Desktop core | `tests/desktop.rs`, `tests/http_folders.rs` | `desktop::open` in the test, with a simulated watch, over real HTTP; no window. |
| Window | `wristband --self-check` (`make check-desktop`) | The real window on the system's web view: on the Mac, and on Linux under a virtual screen. |
| Installers | `packaging/macos/check-dmg.sh`, `packaging/linux/check-deb.sh`, `packaging/arch/check-pkg.sh` | The built installer: on the Mac, and in clean Ubuntu 24.04, Ubuntu 26.04 and Arch containers. |

`packaging/test-setup.sh` tests the package and its setup script against a throwaway home.

`make check` runs the format check, the linter with warnings as errors, all tests, the package test and the licence check. It runs on Linux and macOS, locally and on GitHub. `make check-desktop` does the same for the window program and needs the window libraries; on a Linux computer without them `make check-desktop-linux` runs it in a container.

## Not built yet

- The desktop app has not been used by a person yet: opening it from the dmg on a Mac and from the launcher on the Ubuntu desktop, the question before quitting, the edit keys and the folder dialog as shown, and a copy and a removal through it on the real watch are my checks. Nothing was tried on an Omarchy machine.
- The first-start screen and "Folders" are tested flow by flow in headless Chromium. In the system web views the self-check only opens the screen through "Folders" and reads its heading and fields; saving, refusals and the folder dialog are not driven there.
- Signing and notarising the dmg has never run: it waits for my signing setup. Until then the dmg is signed ad hoc and macOS asks before it opens a downloaded copy.
- The desktop app keeps no log file; started from a launcher its lines are not kept.
- A part-file left by an unplug is not cleaned up if the folders are changed before the watch is back.
- A copy through the app from a Linux library to the real watch has not been done; the watch port itself is checked against the real watch from Linux and from macOS.
- Whether a wake brings the real watch in has not been tried with the app (it did with the system's own reset tool).
- Title and artist for files on the watch that are not in the library: the watch reports them, the app does not read them yet.
- Removing has run on the real watch from macOS with the tool's test files only: a tone removed twice and copied again (its playlist written again each time; the watch's own menu shows the tone once afterwards), and a test playlist removed from the page. A removal from Linux, of more than one file, of only copies, and one through the app that leaves a folder empty have not been done.
- A removal does not go on by itself after a break, and the app does not make room by itself when a copy does not fit.
- Tracks that left a playlist stay on the watch until I remove them; the app does not point them out.
- A playlist copied from a Linux library to the real watch has not been done.
- How long a list the watch copes with is not measured; the app warns above 200 tracks.
- Riding out a break and a copy that goes on by itself have run only against the simulated watch: no real break has happened with them yet.
- Opening only the watch's own USB device is checked against the real watch from macOS, not yet from Linux.
- The setup script's own start of the login item has not run for real; the same login item was loaded as a test job.
