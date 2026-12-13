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

## What the watch did with test playlists (probe `playlist-test`, 2026-12-13, from macOS)

Three short test tracks in `Music/gmm-probe-<stamp>-pl/` and four test lists in `Music/`,
each naming the tracks in its own order.

| List | Sent as | The watch's answer |
|---|---|---|
| A | `.m3u8`, LF, full paths from the top (`Music/...`) | Accepted. Three references, in the list's order. |
| B | `.m3u8`, CRLF, paths relative to `Music/` | Accepted. Three references, in the list's order. |
| C | `.m3u`, `#EXTM3U` and `#EXTINF` lines, LF, paths relative to the list | Accepted. Three references, in the list's order. |
| D | A playlist object (format `0xBA05`, size 0) with references | Refused at `SendObjectInfo` with GeneralError. |

- **The watch reads a playlist file itself.** Right after the file is sent,
  `GetObjectReferences` on it gives the tracks in the list's order. All three path forms
  and both line ends work. Format sent: `0xBA11`.
- **The watch rewrites the file in its own form** within seconds, while still plugged in.
  All three lists then read back the same way: one line per track,
  `0:/MUSIC/GMM-PROBE-<STAMP>-PL/ONE.MP3`, in capitals, with CRLF line ends, no header and no
  `#EXTINF` lines. The size the watch reports changes with it (sent 131, 116 and 210 bytes;
  143 each afterwards). So the bytes on the watch are never the bytes that were sent: a
  check after sending has to compare the tracks and their order, not the bytes.
- **A read in the first seconds can fail or mix old and new**: one list read back with the
  new content at the old length, one could not be read at the announced length.
- **Each track of a list gets a second handle** in its folder while the watch stays plugged
  in: same name, same size, a new handle. They are not copies: free space went down by the
  three tracks once (294,912 bytes, three times 96 KiB). The references point at the first
  handles. So a listing in the same session shows such a track twice.
- **A playlist object is not the way.** The watch declares the format but refuses to make one.

### Second round: real names, a missing entry, a replaced list (`playlist-test --round2`)

Five test tracks named the way real music is, and two lists in form A.

- **Names are no problem.** Spaces, `&`, `'`, `#`, brackets and commas, non-ASCII letters
  (`ö`, `Ç`) and a name of 120 characters: every track was found, in order. In its own form
  the watch puts ASCII letters in capitals and leaves other letters as they were sent
  (UTF-8).
- **An entry whose file is not on the watch is dropped.** The list was sent with six lines,
  one of them for a file that is not there; the watch's form has the five others, in order,
  and five references. No error.
- **Replacing a list works.** Delete, then send again under the same name with another
  order: accepted at once, and the new order is the one the watch keeps.
- **The rewrite takes about two seconds.** A read right after sending gives the bytes that
  were sent; two seconds later the watch's form, with a new size. In between a read can
  break off. Two reads in a row that agree were reached on the third try each time.
- **Every track of a list gets its second handle**, also tracks that are in one list only:
  ten handles for five tracks.

### Third round: a track named more than once (`playlist-test --round3`)

- **Repeats are kept.** A list naming one track three times (one, two, one, three, one) and
  a list naming one track twice in a row both came back from the watch's rewrite with every
  line, and with one reference per line, in order.
- A track named several times still gets one second handle, not one per mention.

So what the watch keeps is what was sent, line for line, minus entries whose file is not on
the watch.

### When the rewrite happens (from the three rounds' read-backs)

Not at a fixed time after sending. A list read right after it was sent came back as sent,
and so did a list first read more than four seconds after it was sent; in each case the
next read, two seconds later, gave the watch's form. A list that was not read for about
eight seconds (the watch was sent and listed other things meanwhile) had been rewritten by
then: its first read broke off, because the watch still announced the old size. The handle
stays the same through the rewrite.

So two readings that agree are not proof: both can still be the bytes as sent. A check
after writing a list has to wait for the watch's form, or for the list to stay as sent for
several seconds.

Not known yet: what the watch's playlist menu shows (the owner's look, bead `qk8.2`), and
what the lists and the doubled handles look like after unplugging and plugging in again.

## From public sources (slice 01 research, not checked on this watch)

See `../01-copy-to-watch/research.md`: two other tools write UTF-8 `.m3u8` files into
`Music/`, one with full paths from the top of the watch, one with paths relative to
`Music/`; lists of 250 to 300 entries are reported to freeze some watches; names with
non-ASCII characters and `%20` in paths have broken entries.

## Open, needs the watch

| What | How |
|---|---|
| Which of the test lists the watch's playlist menu shows | The owner's look (bead `qk8.2`) |
| Whether the order is kept | The same test: each test list has its own order |
| What the watch does to the list after unplugging (keeps, rewrites, removes) | Snapshot before and after |
| How many entries a list can have before the watch struggles | Not planned for this slice; the app warns above 200 (D-75) |
