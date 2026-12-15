# Overview

_Living doc: what this product is now. Claude keeps it current at every slice fold-back._

- **What:** A tool to see what audio is on a Garmin watch, browse the local library, copy what you pick onto the watch over the USB cable, and remove what you tick from it. It comes two ways from the same core: as the desktop app **Wristband** with its own window (installers for macOS, Ubuntu and Arch), and as the terminal version, `gmm serve`, used in a browser. Slices 01 and 02 are done: it shows what is on a real watch, copies to it, and brings playlists onto it. Slice 03, removing, is built and waits for my check on the watch.
- **For whom:** Me. One person, one watch, a few computers (Ubuntu, Omarchy and macOS).
- **Measured against (reference products):**
  - **Garmin's own tooling** is what this replaces. The bar: it keeps working after a watch software update.
  - **omapods**, the AirPods panel for Omarchy, is the model for the UI: a dark panel, monospace type, small uppercase section labels, thin level bars, rows with a check mark for the current choice. <https://plugins.omarchy.org/plugin.html?id=io.github.thisisgm.omapods> (source: <https://github.com/thisisgm/omarchy-pods>)

## Slices

- [01-copy-to-watch](../sdlc/01-copy-to-watch/intent.md): done 2026-12-11 (epic `garmin-music-manager-0n9`). Copies to a real tactix 8 from macOS; from Linux the watch connection is checked, a whole copy is the owner's next sitting
- [02-playlists](../sdlc/02-playlists/intent.md): done 2026-12-14 (epic `garmin-music-manager-qk8`). Playlist folders in the library, playlists on the page, copying a playlist with its tracks, the playlists on the watch. Two test playlists copied to the tactix 8 from macOS show in the watch's Playlists menu in the right order. Not done: a playlist copied from Linux to the real watch.
- [03-remove-from-watch](../sdlc/03-remove-from-watch/intent.md): done 2026-12-14 (epic `garmin-music-manager-4vy`, shipped D-95). I tick what is on the watch, see what goes and how much room that makes, and remove it with two presses; finished episodes and books are ticked in one step. On the tactix 8, from macOS: a test tone was removed and copied again and shows once on the watch, and I removed a test playlist from the page. Removing many files, only copies and from Linux has not run on the real watch yet (bead `garmin-music-manager-aft`).
- [04-desktop-app](../sdlc/04-desktop-app/intent.md): built 2026-12-15 (epic `garmin-music-manager-y8d`), waits for my checks. The app as Wristband with its own window, a first-start screen and "Folders" for choosing the library folders, and three installers built and checked on GitHub into a draft release. Everything is local: library, watch and window on one computer. Not done: my own try on a Mac and on the Ubuntu desktop, signing and notarising (my setup sitting), anything public.
- Later: the watch on one computer, the library on another (its own intent and slice, not started; bead `garmin-music-manager-zpl`)
- Later: a Homebrew tap and a public release (bead `garmin-music-manager-l1b`, D-110)
- Later: an Omarchy bar panel (bead `garmin-music-manager-avf`, D-90)
