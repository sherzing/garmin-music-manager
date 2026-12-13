# gmm-probe

A throwaway command-line probe for the Garmin watch (tactix 8), built on `mtp-rs`. It runs the
real-watch checks from `docs/sdlc/01-copy-to-watch/research.md` ("Needs the real device"), one
subcommand per check, and prints how long every step took. It is a spike: its own cargo
workspace, outside `make check`, not part of the product.

## Safety, enforced in code

- **Creates only `gmm-probe-<YYYYMMDD>-<HHMMSS>-<tag>.<ext>` files**, and only inside folders that
  already exist (`Music/`, `Podcasts/`, `Audiobooks/`). It never sends to a name that is already on
  the watch. One exception: `playlist-test` makes one folder `Music/gmm-probe-<stamp>-pl/` and puts
  three generated MP3s (`one.mp3`, `two.mp3`, `three.mp3`) into it.
- **Deletes only names that start with `gmm-probe-<timestamp>-`.** `delete-test` checks the name you
  type before it connects, and again on the name the watch reports for the object right before
  `DeleteObject`. Anything else is refused with exit code 2. `--all-probe-files` also removes a
  `gmm-probe-<timestamp>-*` folder directly in an audio folder: each file in it (checked again on
  the name and parent the watch reports), then the folder, only when the watch lists it empty.
  A folder inside it, or any other folder, is never deleted.
  `--stamp <YYYYMMDD-HHMMSS>` (repeatable; not with paths or `--all-probe-files`) does the same
  for one run only: names that start with exactly `gmm-probe-<stamp>-`. An invalid stamp is
  refused before connecting. It prints what it found per stamp first, and at the end every other
  `gmm-probe-*` name still on the watch.
- **One exception, `stuck-test-folders --delete`:** it removes what the app's own test suite
  left behind and the watch can no longer list: folders named `gmm-test-*` directly in `Music/`,
  `Podcasts/` or `Audiobooks/` with what is in them, and objects in those folders that the watch
  lists by handle but cannot describe. Such an object has no name to check, so it goes only
  when its handle is above `--made-after <handle>`: the highest handle known from before the
  test run. Without `--delete` the command only looks.
- **`GARMIN/GarminDevice.xml`** (serial number, unlock codes) is read only by `media-folders`,
  into memory. Only the `MEDIA_*` entries (path, extension, direction) are kept and printed;
  the rest is dropped. It is never written to disk or printed. No other command reads any file's
  content except `write-test` reading back its own `gmm-probe-*` file.
- **Serial numbers are masked** (`<masked, N chars>`), from USB and from MTP.
- **`overwrite-test` needs `--yes-burn-a-name`**: research says a path sent twice may stay unusable
  on the watch until a factory reset. Run it last, or not at all.
- **Snapshots go to `probe/out/`**, which is git-ignored: they list the names of your audio.

## Before you plug in

1. Build once: `cd probe && cargo build --release`. The binary is `probe/target/release/gmm-probe`
   (below: `gmm-probe`). `ffmpeg` must be installed (test audio is generated at run time).
2. Close any file manager. On the watch: USB Mode = MTP, unlock it.
3. Use a cable that carries data, plugged straight into the computer.

If a command says the watch is held by another program, or that a udev rule is needed, it prints
the exact commands. `--timeout-secs` (default 120) sets mtp-rs's per-transfer timeout.

## Run in this order with the real watch

Write the output of each step into bead `.4`. "Check N" refers to the numbered list in
research.md "Needs the real device".

| # | Command | What to look at | Answers |
|---|---|---|---|
| 1 | `gmm-probe identify` | PID; interface class (expect ff/ff/00) and string "MTP"; whether mtp-rs lists it on its own and why (`interface_string`?); "held by another program" and which process. Run it again with USB Mode = Garmin, and once with a passcode set before unlocking. | 1, 12, part of 13 |
| 2 | `gmm-probe info` | Firmware; which operations exist (SendObjectPropList, GetObjectPropList, GetObjectPropsSupported, vendor 0x90xx); events; for MP3 and the other audio formats: is **0xDC91 UseCount** listed (also 0xDC92 SkipCount, 0xDC93 LastAccessed), read-only?; storage capacity and free space. | 2 |
| 3 | `gmm-probe space` | Free/total; compare with the watch's own storage screen. | 11 (baseline) |
| 4 | `gmm-probe tree --compare` | Root folders (GARMIN, Music, Podcasts, Audiobooks, anything else); sizes and dates; and whether listings agree with mtp-rs's GetObjectPropList path on and off (libmtp marks Garmin's as broken). If they differ, run every later command with `--no-prop-list`. | 3 |
| 5 | `gmm-probe media-folders` | The `MEDIA_TRACK / PODCAST / AUDIOBOOK / PLAYLIST` paths, extensions, direction. | 4 |
| 6 | `gmm-probe snapshot --label before` | The summary lines: on how many files UseCount/SkipCount/LastAccessed are present. Keep the file path it prints. | 8 (before) |
| 7 | `gmm-probe write-test` | Send time, "answer N s after last byte", size on watch = sent, read-back identical, free-space change, events. Then **unplug**: does "gmm-probe write test <stamp>" appear, and when (at once, after a while, after reboot)? Replug. | 7, 11, 14 (small) |
| 8 | `gmm-probe delete-test Music/<name printed by step 7>` | Gone from the listing; free-space change; events. Unplug: gone from the watch menus, no ghost entry? | 10, 11 |
| 9 | `gmm-probe category-test --with-m4b` | Prints a table. Unplug, let it index, fill in under which menu each title shows up (and whether it resumes / skips 30 s). Replug, then `gmm-probe delete-test --all-probe-files`. | 5 |
| 10 | `gmm-probe write-test --size-mb 100`, then `--size-mb 1024` | Data phase, answer after last byte, MiB/s. Delete each afterwards with `delete-test`. | 14 |
| 11 | Unplug. Play one track to the end and half a podcast or audiobook. Replug. `gmm-probe snapshot --label after`, then `gmm-probe diff probe/out/snapshot-…-before.json probe/out/snapshot-…-after.json` | Any `<== play state` line, any changed date or size. Handles can renumber between sessions; that alone means nothing. | 8 |
| 12 | Optional, last: `gmm-probe overwrite-test --yes-burn-a-name`, and/or with `--after-delete` | How many objects with that name after the second send, and their sizes (5 s = v1, 9 s = v2). Unplug: does the title show, which length? Replug: `tree`. | 9 |

If the app's test suite was run against the watch (`GMM_REAL_WATCH=1`) and something of it
stayed behind, `gmm-probe stuck-test-folders` shows it. On the tactix 8, a file sent under an
audio name whose bytes are not audio became an object without a description that the watch
refuses to delete, and a folder holding one could no longer be listed; `DeleteObject` on the
folder itself worked.

**Playlists (slice 02):** `gmm-probe playlist-test` writes the three tracks and four lists, each
naming the tracks in its own order: A `.m3u8` LF full paths (one, two, three), B `.m3u8` CRLF
paths from `Music/` (three, two, one), C `.m3u` with `#EXTINF` (two, one, three), D a playlist
object, format 0xBA05, with `SetObjectReferences` (three, one, two). It prints every step with the
watch's answer, goes on past a refusal, and ends with a read-back table and what is now on the
watch. `--only A,D` writes some forms only; `--d-without-send-object` makes D without the
zero-length `SendObject`. Unplug, look at the playlist menu, replug, then
`gmm-probe delete-test --all-probe-files`.

`gmm-probe playlist-test --round2` writes five tracks with real-world names (spaces,
`& ( ) , ' #`, non-ASCII, one of 120 characters) into `Music/gmm-probe-<stamp>-pl2/`, list N
(form A, with one entry whose file is not on the watch) and list R (sent, read, deleted, and sent
again under the same name in the other order, only once the watch no longer lists it). Each list
is read up to five times, 2 s apart, until two reads agree. `gmm-probe playlist-test --round3` writes three tracks into
`Music/gmm-probe-<stamp>-pl3/`, list T (one, two, one, three, one) and list U (two, two), and
reads both back the same way, every reference in order with repeats: does a repeated track
survive the watch's rewrite? `gmm-probe playlist-test --look
<stamp>` writes nothing and shows, for a stamp of any run (first, round 2, round 3), the track folder with handles
and duplicates, each list's bytes (escaped) and its references by name.

Not covered by the probe: 12 on a second distro, 13 fully (watch the screen
yourself), 15 (libmtp's device table; this probe does not use libmtp), 16 (limits), 17 (macOS).

## Without a watch

- `--virtual` runs any command except `identify` against a virtual watch: a folder at
  `probe/out/virtual-watch/` (or `--virtual-dir <folder>`) with `GARMIN/GarminDevice.xml` (a made-up
  file), `Music/`, `Podcasts/`, `Audiobooks/`. It answers a send 2 s after the last byte. It does
  not answer `GetObjectPropsSupported`, so `info` shows no property list and `snapshot` falls back
  to a fixed list from the MTP spec, of which it answers only StorageID, ObjectSize, ObjectFileName
  and ParentObject.
- `cargo test` runs the guard tests (name guard, identity-file extraction, delete and read-back
  refusals against the virtual watch), the bytes of the test playlists, and `playlist-test` plus
  `delete-test --all-probe-files` against the virtual watch. The virtual watch has no
  `SetObjectReferences` / `GetObjectReferences` and reports every file as format 0x3000, so
  playlist objects and references are tested only as far as "refused, and the run goes on".

## Exit codes

`0` done, `1` error (the message says what to check), `2` refused by a safety guard.
