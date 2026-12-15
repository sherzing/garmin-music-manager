status: accepted 2026-12-15 (built from my answers to two question rounds, D-96 to D-111; details in D-112 are assumed)
epic: garmin-music-manager-y8d

# Intent: the tool as a desktop app

## Problem

The tool is a program I start in a terminal and then open in a browser. To put it on another computer I unpack an archive and run a setup script. That is fine for the computer at home and wrong for a laptop I take with me, and it keeps the tool from anyone who does not live in a terminal.

## Outcome

I install the tool like any other app and open it with a click. On the Mac it comes as a dmg that I drag to Applications; on Ubuntu and on Omarchy as a package. It opens its own window and shows the page I know. The watch is on this computer's cable and the library is on this computer. The first time, it asks me for my music folder in the window. The app is called **Wristband**: "Music, podcasts and audiobooks for Garmin watches".

## Constraints

- The page and the core stay the ones that exist; `gmm serve` keeps working as today (D-97).
- The window is the system's own web view. No Qt. On Linux the system's web view and toolkit (LGPL) are a dependency of the package, never shipped in it (D-98); one MPL-2.0 building block is allowed, unchanged (D-111); everything else compiled in stays MIT, Apache-2.0 or BSD.
- The app answers only on this computer.
- Installers are built on GitHub's runners and kept as draft releases that only I can see (D-102). Nothing becomes public in this slice (D-110).
- The name "Garmin" is in no app name and no icon (D-106, D-107).
- Everything the earlier slices promise about the watch still holds: the app deletes only what I ticked and its own failed files, never overwrites my audio, never reads below `GARMIN/`.

## Not in this slice

The remote library, with the watch on one computer and the library on another (bead `garmin-music-manager-zpl`). The Homebrew tap, a public release and a formula for the terminal version (D-110). Intel Macs, Windows, AppImage, Flatpak, Snap. Updating itself. A tray or menu-bar icon. Renaming the repository, the `gmm` command or the config folder.

## Stop rule (D-104)

Stop and rethink if the page does not run in the system's web view as it is and would need more than small fixes, on the Mac or on Linux, or if the app cannot be opened on my own Macs at all. The first build step is a bare window showing the page on both, before any installer work.

## Way of working

Design and review by the main session, building by sub-agents test-first where the work can be done on the development computer. What needs the Mac, the window is tried there by the main session. Signing waits for my setup sitting and does not hold up the rest (D-109, D-112).
