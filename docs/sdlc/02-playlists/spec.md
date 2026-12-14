status: done 2026-12-14, shipped on my word (D-79). Built from grill rounds 1 (answered, D-62 to D-69) and 2 (not answered: the recommendations D-70 to D-76 stay assumed)
epic: garmin-music-manager-qk8

# Spec: playlists (slice 02)

Words as in `docs/product/glossary.md`. Facts about the watch: `research.md` in this folder.
⟨probe⟩ marks what the second probe round or my look at the watch still has to settle.

## Checks

### Playlists in the library

- **PL1** The config file names playlist folders (`playlists = [...]` under `[library]`). Every `.m3u` and `.m3u8` file in or below them is a playlist; its name is the file name without the ending. Playlist files inside the music, podcast and audiobook folders are not playlists, unless that folder is also named as a playlist folder.
- **PL2** A playlist file is read as UTF-8 (with or without a byte-order mark), else as Latin-1. Lines starting with `#` and empty lines are skipped. Every other line is an entry: a path, relative to the playlist's folder or absolute, with `/` or `\`. The order is kept; an entry that is there twice stays twice.
- **PL3** An entry is one of: a **track** (the file exists and reads as audio; inside a music folder it is the same track as in the library, outside it is taken by its tags like a loose track), **left out** (the file is a podcast episode or an audiobook in the library), or **not found** (no such file, or not audio). Left out and not found are shown with the path as written. An entry whose exact path is not a library file is matched without regard to upper and lower case when exactly one library file fits.
- **PL4** A playlist folder that cannot be reached: one line naming the path, with Retry. A playlist file that cannot be read is shown as such. Everything else still works.
- **PL5** A playlist file that changed, appeared or went away shows after the next rescan, as a library change does, without a restart. So does an entry whose file appeared since.

### Showing

- **PV1** The kind filter gets **Playlists**. A row shows the name and, for example, `21 tracks · 18 on the watch · 3 not found`. Opening it shows the entries in order, each as on the watch, not on the watch, left out or not found.
- **PV2** A playlist is **on the watch** when the watch holds a list of its name with the same tracks in the same order as the file has now (counting only entries that are tracks). When the watch's list differs, the row says **changed**. The place filter and the search (by playlist name) apply.
- **PV3** The watch pane lists the playlists on the watch with their number of tracks, and marks those this tool did not write.
- **PV4** A playlist with more than 200 tracks gets a warning line, on its row and in the copy plan. It can still be copied.
- **PV5** While the watch stays plugged in after a list was written, it lists each track of the list twice. The app counts and shows such a file once.
- **PV6** A file on the watch that is a track of a playlist in the library is not shown as "not in the library", also when its file lies outside the music folders (D-77).
- **PV7** A page that is older than the app behind it (left open across an update, or kept by the browser) reloads itself once when nothing is ticked. With something ticked it says "The app was updated" and offers Reload; the ticks stay until then. It never reloads twice for the same build (D-78).

### Copy

- **PC1** Picking a playlist picks its tracks. The plan shows the tracks to copy, the size they take on the watch, and the free space left. Tracks already on the watch take nothing. What does not fit: Copy is off and says by how much.
- **PC2** The tracks are copied first, each as in slice 01 (its normal folder, converted if needed, checked, nothing overwritten). Then the list is written into the watch's music folder: one line per track, the path of the file as it is on the watch, in the playlist's order. Left-out and not-found entries are not in it; the result says, for example, `18 of 21 tracks; 3 not found` and names them.
- **PC3** A track that failed to copy does not hold the list back: the list is written with the tracks that are on the watch, and the result names the failed ones. Retry copies them and writes the list again. After Cancel, or when the copy broke off, no list is written.
- **PC4** After the list is sent, the app reads it back until two reads agree on the watch's own form, or the list has stayed as it was sent for about five seconds (the watch rewrites a list some seconds after it gets it), and compares tracks and order with what it sent. If the watch kept fewer tracks, the result names the missing ones. If it cannot be read back within 20 s, the result says the list was written but not checked.
- **PC5** Copying a playlist again when nothing changed copies nothing, writes nothing, and says "already on the watch".
- **PC6** Copying a playlist whose file changed: new tracks are copied, and the list this tool wrote is replaced (the old one is deleted, the new one sent). Tracks no longer in the list stay on the watch. Entries that were not found before are tracks now if their file is there.
- **PC7** A list on the watch that this tool did not write is never changed or deleted. If it has the name of a playlist I pick, that playlist is left out of the plan with one line that says why.
- **PC8** The tool knows its own lists from its record in the state file. A list on the watch with a playlist's name and exactly its tracks in order also counts as that playlist on the watch.

### Names and limits

- **PN1** The list's name on the watch is the playlist's name made safe for the watch like a file name, ending in `.m3u8`. Two playlists whose safe names are the same: the second is left out of the plan with one line.
- **PN2** File names with spaces, `&`, `'`, `#`, brackets, commas, non-ASCII letters, and 120 characters work in a list (probe, second round). The watch drops an entry whose file is not on it without an error; PC4 names any such entry.

### Platform and proof

- **PP1** All checks above pass against the simulated watch on Linux and on macOS (dev box, MacBook Air, GitHub's machines). The simulated watch does what the real one did in the probe: it rewrites a list into the watch's own form, and gives the tracks of a list a second handle.
- **PP2** On the real watch from the Mac: a three-track playlist is copied; I unplug and confirm the watch's playlist menu shows its name and the tracks in order, and one plays (D-68). Done on 2026-12-14: two playlists of three test tones were copied with the app; the watch's Playlists menu shows both with the tones in the right order (my look, D-79).

## Test seams

As in slice 01: library (folders in, playlists out), watch port with the simulated watch, copy (picks in, plan and result out), HTTP API end to end, and a few browser flows. The real-watch contract tests get one for a list that is sent and read back.

## Stop rule

The watch takes no playlist over the cable in any form: stop (D-69). The probe has shown it takes playlist files, and its menu shows the lists the app wrote (my look, 2026-12-14).

## Not in this slice

Making and editing playlists in the tool (D-63). Removing audio or lists I did not pick again (slice 03). Podcasts and audiobooks in a list (D-72). Reaching a streaming account (D-67).
