# Overview

_Living doc: what this product is now. Claude keeps it current at every slice fold-back._

- **What:** A tool to see what audio is on a Garmin watch, browse the local library, and copy what you pick onto the watch over the USB cable. It is one program that serves a local web UI. Slices 01 and 02 are done: it shows what is on a real watch, copies to it, and brings playlists onto it.
- **For whom:** Me. One person, one watch, a few computers (Ubuntu, Omarchy and macOS).
- **Measured against (reference products):**
  - **Garmin's own tooling** is what this replaces. The bar: it keeps working after a watch software update.
  - **omapods**, the AirPods panel for Omarchy, is the model for the UI: a dark panel, monospace type, small uppercase section labels, thin level bars, rows with a check mark for the current choice. <https://plugins.omarchy.org/plugin.html?id=io.github.thisisgm.omapods> (source: <https://github.com/thisisgm/omarchy-pods>)

## Slices

- [01-copy-to-watch](../sdlc/01-copy-to-watch/intent.md): done 2026-12-11 (epic `garmin-music-manager-0n9`). Copies to a real tactix 8 from macOS; from Linux the watch connection is checked, a whole copy is the owner's next sitting
- [02-playlists](../sdlc/02-playlists/intent.md): done 2026-12-14 (epic `garmin-music-manager-qk8`). Playlist folders in the library, playlists on the page, copying a playlist with its tracks, the playlists on the watch. Two test playlists copied to the tactix 8 from macOS show in the watch's Playlists menu in the right order. Not done: a playlist copied from Linux to the real watch.
- 03: removing audio from the watch, and an Omarchy bar panel (not started)
