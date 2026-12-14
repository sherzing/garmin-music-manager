status: done 2026-12-14 (shipped, D-95). RX3 was done in a smaller form: I removed one test playlist from the page and looked at the watch; what was not run on the real watch is bead garmin-music-manager-aft. Accepted as assumed, with the intent (D-91). Built from grill round 1 (answered, D-83 to D-90); the details in D-92 were not put to me
epic: garmin-music-manager-4vy · intent: [intent.md](intent.md)

# Spec: remove from the watch (slice 03)

Words as in `docs/product/glossary.md`. New here: **remove** (take a file or a list off the watch; the library is never touched).

## Checks

### What can be removed

- **RM1** I can tick for removal: a library row that is on the watch (a track, album, episode, show or book: every file of it that is on the watch); a playlist that is on the watch (the list only); and in the watch pane any file and any playlist on the watch, also a file that is not in the library and a list this tool did not write (D-94).
- **RM2** Only what is ticked goes. Two things follow a removal and are shown in the plan before: a list this tool wrote is written again without a removed track (RL1), and a folder left empty is removed (RR4).
- **RM3** The app removes only audio files and lists inside the watch's music folders (Music, Podcasts, Audiobooks). A request that names anything else is refused as a whole, and nothing is removed.

### The plan: what goes

- **RP1** With something on the watch ticked, the tray shows the removal plan: every item by name, the number of files, the space that comes free (counted in the watch's 32 KiB steps) and the free space afterwards. Ticked rows that are not on the watch are not in it.
- **RP2** What has no copy in the library (a file not in the library, a list this tool did not write) is listed apart under "The watch holds the only copy", with its own tick, off at first. Without that tick these stay, and the rest still goes.
- **RP3** The plan names every playlist on the watch that names a file about to go. One this tool wrote: "will be written again without N tracks", or "will be taken off: no track left". One from elsewhere: "names N of these and is left as it is".
- **RP4** Removing takes two presses: "Remove from the watch", then "Yes, remove N files", which says it cannot be undone on the watch. The second press removes exactly what the plan showed. If the watch or the ticks changed in between, nothing is removed and the app says "The watch changed. Look again."
- **RP5** With no watch, a watch not offering its music storage, or a copy running, Remove is off and says why. While a removal runs, Copy is off.

### Removing

- **RR1** Order: lists first (RL1), then files, then folders. Each file is deleted and then looked for by listing the watch; it counts as removed only when it is gone. Afterwards the page shows the watch's free space as read again.
- **RR2** The result says, for example, "12 of 12 removed. 1.2 GB free now." A file the watch refuses to delete is named with the reason, and the others still go. A file that is already gone counts as removed.
- **RR3** Removing the same things again removes nothing and says so. The ticks of removed rows are let go, and the rows show as not on the watch without a reload.
- **RR4** A folder that the removal left empty is removed too, up to but not including Music, Podcasts and Audiobooks.
- **RR5** A break in the connection, or an unplug, during a removal: it stops. The result says how many were removed and how many are left, and what is left stays ticked. A file is either on the watch or gone, never half.
- **RR6** A name this tool removed is never used again on the watch (as in slice 01, also across a restart, also when the program ended in the middle of a removal). Copying a removed item again sends it under a new file name, and it shows as on the watch.
- **RR7** The listening state stays as it was. The state file no longer counts a removed file as copied.
- **RR8** Cancel stops after the file being removed. What is gone stays gone; the result says how many are left.

### Lists

- **RL1** Before a track is removed, every list this tool wrote that names it is written again without it (the old one deleted, the new one sent and read back as in slice 02). The playlist's row then says "changed"; copying the playlist again brings the track back. If a list cannot be written again, the tracks it names stay, and the result says so.
- **RL2** A list from elsewhere that names a removed track is left as it is.
- **RL3** Removing a playlist removes the list only. Its tracks stay unless they are ticked too.
- **RL4** A list this tool did not write is removed only when it is ticked in the watch pane and the tick of RP2 is set.

### Picking

- **RV1** One tick per row, as for copying. For the ticked rows the tray offers "Copy to the watch" where something is not on the watch, and "Remove from the watch" where something is. An album that is partly there offers both; each says its own numbers.
- **RV2** With the place filter on "On the watch" the list is what is on the watch. An episode or a book shows its listening state there, as everywhere.
- **RV3** "Pick all finished on the watch" ticks every episode and book that is finished and on the watch, whatever the filters show, and the tray lists them by name (D-86).
- **RV4** In the watch pane, every file and every playlist has a tick (D-94). A file that the library holds, also as a track of a playlist that lies outside the music folders, is not an only copy.

### Platform and proof

- **RX1** All checks above pass against the simulated watch on Linux and on macOS (dev box, MacBook Air, GitHub's machines).
- **RX2** Real watch, first build step (D-89), from the Mac and before the page exists: one test tone that a test list names is removed. It is gone from the listing, the free space is back, the list is written again without it; copied again, it is listed under a new name. My look, unplugged: no ghost entry, and the tone shows and plays.
- **RX3** Real watch, at the end (D-88): on the Mac's page I remove the four test tones, the two test playlists and the five probe files. Unplugged: gone from the watch's menus, no ghost entry, more free space on the storage screen. Then one tone copied again shows and plays.

## Test seams

As before: the watch port with the simulated watch, the HTTP API end to end, and a few browser flows. New: **remove** (ticks, the watch as seen and the state file in; plan and result out), tested like copy. The real-watch contract tests get one for delete, listing and an emptied folder.

## Stop rule

Removed files still show on the watch after unplugging and plugging in again, or an item copied again does not show: stop and rethink (D-89). RX2 is there to learn this before the page is built.

## Not in this slice

The Omarchy bar panel (D-90). Making room by itself when a copy does not fit. Replacing a file that changed in the library. What streaming apps store on the watch. Going on by itself after a break (a removal stops and is started again by me).
