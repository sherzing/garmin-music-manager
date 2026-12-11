status: done 2026-12-11 (closed with one sitting on Linux still open, D-59); accepted 2026-12-06 (given by me in chat); revised 2026-12-07: macOS moved into this slice (D-18)
epic: garmin-music-manager-0n9

# Intent: see what is on my Garmin watch and copy from my library

## Problem

Getting audio onto my Garmin watch is painful.

- Garmin's own tooling is unreliable. Most of the time it stops working after a software update.
- The streaming providers are split across two devices. I manage Spotify and YouTube Music on the phone, but I have to pick on the watch what should be stored locally. That is a bad place to make that choice.
- There is no single place where I can see what is on the watch next to what I own, and decide what goes on it.

## Outcome

I have a tool where I can:

- see what is on the watch
- explore my local music library and choose what to copy onto the watch
- copy to the watch over the cable, while it charges
- filter by kind: music, podcasts, audiobooks
- filter by state: new, on the watch, finished listening
- search the library with a basic search

## Constraints

- It runs on Linux (Ubuntu and Omarchy) and on macOS. I am travelling soon and will only have the Mac with me.
- The tool works from local files, including mounted network shares. It does not depend on Garmin's desktop tooling.

## Reference products

- **Garmin's own tooling** is what this replaces. The bar: it keeps working after a watch software update.
- **omapods**, the AirPods panel for Omarchy, is the model for the UI: <https://plugins.omarchy.org/plugin.html?id=io.github.thisisgm.omapods>

## Way of working

- Design with Fable, build with Opus 5.5, review with Fable.
- Build test-first, using the kit's TDD skill.
