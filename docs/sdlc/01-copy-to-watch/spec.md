status: accepted 2026-12-07 (grill rounds 1 and 2); points marked ⟨probe⟩ wait for the real watch
epic: garmin-music-manager-0n9 · intent: [intent.md](intent.md) · facts: [research.md](research.md) · look: [mockup/](mockup/) · stack: [ADR 001](../../product/adr/001-one-rust-program-with-a-watch-port.md)

# Spec: slice 01, copy to the watch

Terms are in [the glossary](../../product/glossary.md).

## Scope

**In:** one program for Linux (Ubuntu, Omarchy) and macOS that talks to the watch over USB and serves a local web UI. It shows the watch, shows the library, filters and searches, keeps the listening state, and copies what I pick. Watch: tactix 8, and anything from the fēnix 8 generation on.

**Out:** removing audio from the watch (slice 3) · playlists (slice 2) · what streaming providers store on the watch · downloading podcasts · editing library files or tags · an Omarchy bar panel (slice 3) · Windows.

## Acceptance checks

### Watch

- **W1** With the watch plugged in and in MTP mode, the app shows its name, used and free space, and the number of audio files within 20 s of the first connect and 5 s after that. Free space is within 1 % of the watch's own storage screen.
- **W2** It lists every audio file in the watch's music, podcast and audiobook folders by kind, including files this tool did not copy. Those show as "not in the library". A folder the watch refuses to list is left out and named in one line ("1 folder on the watch could not be read: Music/<name>"); everything else is shown and can be copied to.
- **W3** No watch: the app says so in one line and names the two things to check (data cable, USB Mode = MTP). The library stays usable; Copy is off. A watch plugged in later appears within 5 s without a reload. A Garmin watch that is on the cable but not offering its music storage for 5 s is its own state: the app says so, names what to do on the watch, and offers "Wake the watch", which starts the watch's cable connection again. The app never does that by itself.
- **W4** Another program holds the watch: the app says so and offers Retry. No watch operation waits more than 30 s without progress; it is ended with a message.
- **W5** Unplugging at any time shows "no watch" within 5 s. The app keeps running.
- **W6** The watch's identity file (serial number, unlock codes) is never shown, stored or logged.
- **W7** Only standard MTP operations are used: no Garmin account, no Garmin service, no index file. The watch is recognised by vendor and interface, not by a model list, so a new model or a software update does not need a new release.

### Library

- **L1** A dotfile on each computer (`~/.config/garmin-music-manager/config.toml`) names the library folders for each kind. A folder may use `*` in its name; where folders nest, the deepest one decides the kind. Hidden and trash folders are skipped. Mounted network shares work.
- **L2** Music shows as albums (a folder of tracks) and loose tracks; podcasts as shows with episodes, newest first; audiobooks as books. Names come from the tags, and from the folder or file name when tags are missing. Nothing is hidden for lack of tags.
- **L3** The first scan shows progress and the UI is usable while it runs. Later starts show the last scan at once and pick up changes in the background. Sized for 20,000 files on a network share.
- **L4** Search ignores case and matches every typed word against title, artist, album, show and author. Results follow typing within 200 ms for 20,000 tracks.
- **L5** Library folder not reachable (share not mounted): one line naming the path, with Retry. The watch side still works.

### Filters

- **F1** Kind: all, music, podcasts, audiobooks.
- **F2** Place: everything, on the watch, not on the watch.
- **F3** Listening: new, not finished (new or started), finished. It applies to episodes and books. Music has no listening state and is not listed while a listening filter is on.
- **F4** Filters combine with each other and with search.
- **F5** An item is on the watch when the tool copied it there, or when a file on the watch has the same artist, album and title.

### Listening state

- **S1** Every episode and book is new, started or finished. New is the default, however old the item is. One click steps an item to the next state, and one action sets the state for everything picked.
- **S2** The state and the record of what was copied survive a restart and are the same from every computer: stored on the watch if that is safe ⟨probe⟩, otherwise next to the library.
- **S3** If the watch reports how far I listened ⟨probe⟩, the state is set from that, and finished means within the last 2 minutes. If it does not, S1 stands and automatic detection is a follow-up.

### Copy

- **C1** I pick albums, tracks, episodes and books. The app shows the count, the size the copy takes on the watch, and the free space left afterwards. The watch stores in steps of 32 KiB, so each file counts rounded up to that.
- **C2** Picks that do not fit: Copy is off and the app says by how much. Nothing is copied.
- **C3** Files the watch cannot play (FLAC, WMA, OGG, Opus, ALAC) are converted during the copy. Tags and cover art are kept. The originals are not touched and no temporary file is left behind. A file that cannot be converted fails alone with a reason I can read (for example "the file has no audio in it"), and the rest still copies.
- **C3a** Only real audio is sent. A file that is sent as it is must read as audio of the kind its name says (not empty, the right kind of file, readable start to the audio); one that does not is first repaired when ffmpeg is there: rewritten without re-encoding, tags kept as far as they can be read (a cover picture may be lost), checked again and sent. If that fails it fails alone with "the file is damaged and could not be repaired; it was not sent" (without ffmpeg: "the file does not read as audio; it was not sent"), Retry does not send it either, and the rest still copies. On the real watch such a file stays behind as an object that can be neither listed nor deleted.
- **C4** Each file lands in the watch folder for its kind and is tagged so the watch files it under that kind ⟨probe⟩. Names are made safe for the watch.
- **C5** Nothing on the watch is ever overwritten. Copying the same pick twice copies nothing the second time and says "already on the watch".
- **C6** Every file is checked on the watch after it is sent. A file that is missing or the wrong size is cleaned up and reported as failed.
- **C7** Progress shows each item as waiting, converting, copying, checking, done or failed, plus the total. Cancel stops after the current file and leaves the rest as it was.
- **C8** If the copy breaks part-way (unplugged, watch stops answering), the finished files stay. The app says "7 of 9 copied", lists the failed ones with the reason, and Retry copies only those.
- **C9** After a copy that finished or was cancelled, the app says to unplug the watch so it can index the new files. After a copy that broke part-way it offers Retry first, and says it once the retry has finished. The copied items show as on the watch.
- **C10** The app warns before a copy that takes the watch past 500 audio files ⟨probe⟩.

### Platform and look

- **P1** All checks above pass against a simulated watch on Linux and on macOS: on the dev box, on my MacBook Air, and on GitHub's Linux and macOS machines. W1, W2, C4–C6 and C8 also pass on the real tactix 8 from Linux, and W1 and a three-file copy pass from the Mac before I travel.
- **P2** Installing is one program. Converting needs ffmpeg; without it, items that need converting are marked and everything else still copies.
- **P3** The UI is served on this computer only. It is reachable from my other devices only when the dotfile turns that on. It is never public. There is no login.
- **P4** The UI follows the mockup, layout A (two panes: watch left, library right) (accepted, D-54), and stacks into one column in a narrow window. Dark panel, monospace type, small uppercase section labels, thin level bars, rows with a check mark, and one plain line for every empty or failed state. Everything works from the keyboard; `/` jumps to search.

## Test seams (confirmed 2026-12-07, D-29)

Tests are written only at these boundaries.

| Seam | What it catches | What it misses |
|---|---|---|
| **Watch port** (list, free space, send, delete, read) with a simulated watch that follows the watch rules | no overwrite, check after send, busy and unplugged handling | real watch quirks, unless the same tests run against the real watch |
| **Library** (folders in, items out) | kind rule, names from tags or folders, changed-file rescan, missing share | tag formats not in the fixtures |
| **Copy** (picks + watch + free space in, plan and result out) | fit check, skip, convert, partial failure, retry, cancel | real transfer speed and timeouts |
| **HTTP API**, end to end against the simulated watch and a fixture library | filters, search, listening state, copy progress, as the UI sees them | layout and look |
| **Browser** (a few flows) plus my screenshot review against the mockup | the UI is wired and looks as approved | fine visual detail |

## Stop rules

- The probe cannot reliably list, write and delete on the tactix 8 from Linux: stop and rethink (D-11). Until the probe has run, only the parts that do not depend on the real watch are built (D-34).
- The first device library (pure Rust) cannot write to the watch: switch to the fallback library behind the same watch port. If that fails too, stop.

## Open until the probe

Watch folders and file types as the watch declares them · whether folder or tag decides the kind · any signal for listening position · whether a state file on the watch is safe · the file-count limit · who holds the watch on Ubuntu and on Omarchy.
