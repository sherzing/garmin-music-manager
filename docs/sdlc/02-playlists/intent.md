status: done 2026-12-14 (D-79). Accepted 2026-12-13 as assumed (D-76: built from my round-1 answers; round 2 was put to me and not answered)
epic: garmin-music-manager-qk8

# Intent: my playlists on the watch

## Problem

On the watch I can play an album, an artist or a single track, but not a list I put together myself: a running mix, a list for a trip.

- The watch only knows playlists that were made on it or that came through Garmin's own tooling, which I do not use.
- My lists live elsewhere: as playlist files that my own helper writes, or that I write by hand.
- The playlist files that are in my library today are not playlists. They are the track order of single albums, left behind by the programs that ripped them.
- Copying the tracks of a list by hand, album by album, loses the list: the order and the name are gone on the watch.

## Outcome

- I keep my playlists as files in one folder.
- In the tool I see them next to my music, pick one, and copy it: its tracks go onto the watch and the list shows in the watch's playlist menu, under its name, in its order.
- When a list changes, copying it again brings the watch up to date.
- The tool tells me which tracks of a list it could not bring along, and picks them up later once they are there.

## Constraints

- Over the USB cable, with standard MTP only, as in slice 01. No Garmin account or service.
- The tool does not reach my streaming account (D-46, D-67).
- Nothing of mine on the watch is overwritten or removed. The tool replaces only playlists it wrote itself.
- Linux and macOS, as in slice 01.

## Not in this slice

- Making and editing playlists inside the tool (D-63).
- Removing audio from the watch (slice 03).

## Stop rule

If the probe shows that the watch takes no playlist over the cable in any form, the slice stops (D-69).

## Way of working

As in slice 01: design with Fable, build with Opus 5.5 using the kit's /tdd skill, review with Fable. The probe for how the watch takes a playlist runs before the spec is final.
