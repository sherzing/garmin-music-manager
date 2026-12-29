status: accepted 2026-12-15 with the intent (D-96 to D-111; details D-112 assumed)
epic: garmin-music-manager-y8d · intent: [intent.md](intent.md) · facts: [research.md](research.md)

# Spec: the tool as a desktop app (slice 04)

Words as in `docs/product/glossary.md`. New here: **Wristband** (the app's name), **desktop app** (the program `wristband`: the core plus its own window), **terminal version** (`gmm serve` and a browser), **first-start screen**.

## Checks

**The app and its window**
- **WA1** Opening the app shows today's page in a window titled "Wristband". Nothing the page does changes.
- **WA2** The app answers on this computer only (`localhost`), whatever address the config names for the terminal version. It takes port 8377 when free, else a free port.
- **WA3** A second start opens no second app: the first window comes to the front.
- **WA4** When the terminal version already runs on this computer, the window shows that one and starts no second core. Closing the window then leaves it running.
- **WA5** Closing the window or Quit ends the app. While a copy or a removal runs it asks first ("A copy is running. Quit and stop it?"). Quit stops the job as an unplug would: what was sent stays, the unfinished file is cleaned up at the next plug-in.
- **WA6** On quitting, the app lets go of the watch (the session is closed) before it ends. The terminal version does the same when it is stopped.
- **WA7** Cut, copy, paste and select-all work in the page's fields with the system's usual keys.
- **WA8** `wristband --self-check` opens the window against a simulated watch and a small library it makes itself, reads from the page what it shows (title, watch name, number of rows, the web view's name), opens "Folders" and reads that screen too, prints all of it as JSON and exits 0. If the page has not come up after 30 s it exits 1 with the reason. This is how a machine checks the window.

**First start and folders**
- **WS1** With no config file, or one that names no folder, the window shows the first-start screen instead of an empty library: the music folder (it suggests `~/Music` when that exists) and, optional, podcast, audiobook and playlist folders. "Choose" opens the system's folder dialog. A path can also be typed.
- **WS2** "Start" writes the config file, in the place and form the terminal version reads, then the library is scanned and shown. No restart.
- **WS3** A folder that does not exist or cannot be read is refused with its path and the reason, and nothing is written. With no folder at all, "Start" is off.
- **WS4** "Folders" on the page opens the same screen with the current folders; saving scans again. Other settings and comments in an existing config file stay as they are.
- **WS5** While a copy or a removal runs, the folders cannot be changed; the page says so.
  - Found by reading on 2026-12-15, fixed 2026-12-29 (bead garmin-music-manager-d0p): a copy cut off by an unplug notes the send under way in the copy record of the folders in use then. When the folders are changed after that copy ended and before the watch is back, the app still removes the part of the file once it takes hold of the watch again: it keeps the copy record of the folders before until that note is settled, by the rule of slice 01 (only a file smaller than the full size noted is removed; a file of the full size is kept; anything else is left alone). From the change of folders on, the name is not used by a copy from the new folders. A list that was being sent when the unplug came is not settled this way: it waits for the old folders. After a quit of the app in between, the part stays until the old folders are in use again (D-125, D-126).
- **WS6** When the config file cannot be written, the page says so with the path, and the app goes on with what it had. The same holds for a config file with another setting the app cannot read (edited by hand while the app ran): it is refused with the line, before a byte is written.
- **WS7** Saving the same folders again changes no byte of the file.
- **WS8** The terminal version offers none of this: its API refuses a change of folders and its page shows no "Folders". Its folders stay in the config file.

**Installers**
- **WP1** macOS: `Wristband-<version>-macos-arm64.dmg` holds `Wristband.app` and a link to Applications. The app carries icon A, its version, and allows itself plain connections to this computer only. Started from Applications it opens the window.
- **WP2** Ubuntu: `wristband_<version>_amd64.deb` installs the program, a launcher entry "Wristband" with the icon and the line "Music, podcasts and audiobooks for Garmin watches". It depends on the system's web view and toolkit and recommends ffmpeg. Removing it leaves config and library state.
- **WP3** Arch: `wristband-<version>-1-x86_64.pkg.tar.zst` with the same content, made by `makepkg` from a PKGBUILD in the repository; ffmpeg is an optional dependency.
- **WP4** Each installer carries the licence, the third-party licence notices of everything compiled in, and the version with its commit.
- **WP5** No installer's program holds a path of the computer that built it.
- **WP6** After installing, the self-check (WA8) passes from the installed app: on GitHub's Mac runner, in an Ubuntu container and in an Arch container, the Linux ones under a virtual screen.
- **WP7** Installing a newer version over an older one keeps config and state.

**Release build**
- **WR1** A version tag builds the three installers on GitHub's runners and attaches them, with their checksums, to a draft release. The build publishes nothing.
- **WR2** With the signing secrets in place and my approval of the run, the app and the dmg are signed with my Developer ID, the dmg is notarised and stapled, and macOS's own check accepts the app. Without the secrets the build makes the unsigned dmg and the release text says so.
- **WR3** The secrets never reach a build of someone else's pull request.

**Real checks**
- **WX1** First, before any installer work (stop rule): the bare window shows the page on the Mac at home and on GitHub's Ubuntu runner under a virtual screen. Evidence: the self-check's output on both.
- **WX2** Mine, on a Mac (D-103): download the dmg, drag the app to Applications, open it, choose my music folder, copy one item to the watch and remove it again.
  - Found in this check on 2026-12-26 (bead garmin-music-manager-hit): on a Mac new to the watch, macOS asked twice to allow the accessory, the app said "No watch found" with hints that did not name that question, and the watch came in only when plugged in again. On a Mac the hints for a watch that is not found now name the question, that it can come twice, and the replug (D-120).
  - Found in this check on 2026-12-26 (bead garmin-music-manager-9re): a copied album of 50 songs read as "not put in a folder on the watch", because the watch pane listed each of its files as a row of its own. In the watch pane, the files of one kind that share a folder on the watch (below `Music`, `Podcasts` or `Audiobooks`, from two files on) are now one row: named by the album tag they agree on, else by the folder, with their number and summed size. It is closed at first, opens to its files, and stays as it was left when the pane is drawn again. Its tick takes all its files and says "K of N ticked" when only some are; opened, each file has its own tick. A file alone in its folder, or directly in one of the three folders, is a single row as before. A section still counts files and folds when it has more than 30 rows. RV4 of slice 03 now reads: every file on the watch is reached by a tick, its own or its group's (D-121, D-122).
  - Follows from it (bead garmin-music-manager-00d, 2026-12-28): a watch folder ticked whole in the watch pane (every file the watch lists in it, by the folder's tick or one by one) is one line in the tray's removal part, with the name of its row in the pane and its number of files, as an album ticked in the library list is. The line is the same while the removal runs and in its result; a file the watch refuses is named under it with the reason. Ticked partly, its files are named one by one. What only the watch holds stays apart under "The watch holds the only copy" and goes only with that tick (RP2 of slice 03): several such files of one folder are one line there, a single one is named by its file. Files directly in `Music`, `Podcasts` or `Audiobooks`, and lists, are one line each as before. The files that go, the room that comes free and the plan's key are the same as when each file is named (D-123, D-124).
- **WX3** Mine, on the Ubuntu desktop: install the deb, open Wristband from the launcher, see my library.

## Test seams

The core's tests for the config writer and the folders API (HTTP seam). Browser flows for the first-start screen and "Folders", with a stand-in for the folder dialog. Shell tests for each installer's content, in the style of `packaging/test-setup.sh`. The self-check on three systems in CI. The window code itself stays thin: what can be decided without a window (which port, attach or start, may it quit, what to write) lives in the core and is tested there.

## Stop rule

As in the intent (D-104).

## Not in this slice

As in the intent. Also: the look of the app on Omarchy (that computer is not set up yet, bead `garmin-music-manager-2g8`), and a check of the name against trademark registers.
