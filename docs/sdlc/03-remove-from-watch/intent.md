status: done 2026-12-14 (shipped, D-95). Accepted as assumed (D-91: built from my round-1 answers, D-83 to D-90)
epic: garmin-music-manager-4vy

# Intent: take things off the watch

## Problem

The watch fills up, and the tool can only add.

- An episode I have heard, an album I am done with, a playlist I no longer want: none of them can be taken off with the tool.
- Tracks that left a playlist stay on the watch (slice 02).
- Doing it with a file manager is a gamble: watches of this family are reported to drop a file that is sent again under a name used before, without a word.
- The test files from the checks of slices 01 and 02 are still on the watch.

## Outcome

- In the tool I see what is on the watch, tick what I want gone, see exactly what will go and how much room that makes, and remove it.
- Only what I tick is removed. Nothing goes by itself.
- What exists only on the watch is pointed out before it goes.
- Finished episodes and books can be ticked in one step, and I see the list of what that ticked.
- A playlist the tool wrote stays true: it never names a track the tool removed.
- What I removed can be copied again later, and it shows and plays.

## Constraints

- Over the USB cable with standard MTP only, as before. No Garmin account or service.
- Only audio files and playlists in the watch's music folders. Nothing else on the watch is touched.
- The library is only read.
- Linux and macOS.

## Not in this slice

- The Omarchy bar panel, planned beside this so far: its own slice later (D-90).
- Making room by itself when a copy does not fit.
- Replacing a file on the watch because it changed in the library.
- What streaming apps store on the watch.

## Stop rule

If removed files still show on the watch after unplugging and plugging in again, or an item copied again does not show, the slice stops (D-89).

## Way of working

As before: design with Fable, build with Opus 5.5 using the kit's /tdd skill, review with Fable. The removal itself is built first and tried with test tones on the real watch, before the page.
