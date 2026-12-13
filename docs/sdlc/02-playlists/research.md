# Research for slice 02: playlists

Facts gathered before the intent. Counts only; no names from the library.

## What the library holds (2026-12-13, read-only look at the music folders)

- 231 playlist files: 226 `.m3u`, 4 `.pls`, 1 `.m3u8`. All of them sit inside album folders.
- 225 of them name only files in their own folder: they are the track order of one album,
  written by the program that ripped or downloaded it. One list spans two other folders.
  So the library holds no playlist in the sense of "my own pick across albums".
- Entries: 3,206 in all, 3,127 point at a file that exists. Median 12 per list, largest 197.
- How entries are written: paths relative to the list's own folder (23 with backslashes).
  Encodings: 218 UTF-8 or ASCII, 12 Latin-1 or similar, 1 UTF-8 with a byte-order mark.
  122 lists have the `#EXTM3U` header.
- 1,189 entries point at FLAC files. Those are converted on the way to the watch, so a
  list on the watch has to name the files as they are on the watch, not as in the library.

## What the watch declares over MTP (probe `info`, software 24.20)

- Two playlist formats among its playback formats: `0xBA11` (M3U playlist) and `0xBA05`
  (abstract audio and video playlist).
- The two operations for a playlist kept as an object with references to its tracks:
  `GetObjectReferences` (`0x9810`) and `SetObjectReferences` (`0x9811`).
- No playlist file is on the watch now.

So there are two ways a playlist could go onto the watch: a playlist file, or a playlist
object that points at the tracks. Which one the watch shows in its menus is not known.

## From public sources (slice 01 research, not checked on this watch)

See `../01-copy-to-watch/research.md`: two other tools write UTF-8 `.m3u8` files into
`Music/`, one with full paths from the top of the watch, one with paths relative to
`Music/`; lists of 250 to 300 entries are reported to freeze some watches; names with
non-ASCII characters and `%20` in paths have broken entries.

## Open, needs the watch

| What | How |
|---|---|
| Which form the watch shows as a playlist, and with which path form | `gmm-probe playlist-test`, then a look at the watch's playlist menu |
| Whether the order is kept | The same test: each test list has its own order |
| What the watch does to the list after unplugging (keeps, rewrites, removes) | Snapshot before and after |
| Limits (entries per list, name length, non-ASCII names) | After the form is known |
