# Probe results: the real watch over MTP

Run on 2026-12-10 with `probe/` (`gmm-probe`, built on `mtp-rs` 0.41) from a MacBook Air
(macOS 26.6, Apple silicon) against a **tactix 8 51 mm, software 24.20**. The numbers in
"Check" are the ones in `research.md`, "Needs the real device".

**Stop rule: passed on macOS.** Listing, writing and deleting were reliable in every run,
including a 1 GiB file. Linux is not checked yet (bead `.21`); the watch was on the Mac's cable.

Everything below was measured, except lines marked *open*, which need hands on the watch.

## What decides the spec

| Check | Question | Answer |
|---|---|---|
| 4 | Declared media folders | `Music/`, `Podcasts`, `Audiobooks` at the top. Each takes MP3, M4A, M4B, WAV, AAC, ADTS. Playlists: M3U and M3U8 in `Music/`. |
| 5 | Category rule: folder or genre tag? | *Open.* Five test files are on the watch (table below). The owner unplugs and notes the menu each one shows under. |
| 8 | Finished-listening signal | The watch reports a play count (`UseCount`, 0xDC91) for every audio file, read-only; it is 0 on fresh files. No skip count, no last-played date. *Open:* does it go up after playing a file to the end, and what does half a podcast give? |
| 9 | Sending to a name twice | Not run. The app never reuses a name and refuses a name that is there, so the answer changes nothing; the check can leave a name unusable. |
| 10 | Delete | `DeleteObject` works for files (0.05 s for 80 KiB, 0.3 s for 100 MiB, 2.4 s for 1 GiB). The file is gone from the listing and the free space comes back exactly. *Open:* no ghost entry in the watch's menus. |
| 11 | Free space | 28.93 GiB in total, 10.09 GiB free. It changes at once with every send and delete, in steps of 32 KiB: an 81,379-byte file took 98,304 bytes. *Open:* compare with the watch's storage screen. |
| 12, 17 | Who holds the watch (macOS) | Nobody, with OpenMTP, Garmin Express and BaseCamp closed: the interface was claimed in 1 ms. Image Capture's helper was running and did not take it. |

## The watch as a USB and MTP device

- **USB:** vendor `091e`, product `52a7` in MTP mode; one interface, class `ff/ff/00`, named
  "MTP". Seconds earlier, right after plugging in, the same watch showed as product `0003`
  with device class `ff` and no MTP interface: that is how it looks before it switches to MTP.
- **mtp-rs finds it without a model list**, by the interface name. (Spec W7.)
- **MTP:** PTP version 1.00 with the Microsoft extension; 37 operations. It has
  `SendObjectInfo` + `SendObject`, `DeleteObject`, `GetObjectPropList`, `GetPartialObject`.
  It does not have `SendObjectPropList`, `SetObjectPropList`, `GetPartialObject64` or the
  Android edit operations. Twelve vendor operations (0x9000 to 0x900B) exist; none is used.
- **Events offered:** ObjectAdded, ObjectRemoved, DevicePropChanged, StoreAdded, StoreRemoved.
  None arrived within 3 s after our own sends and deletes.
- **One storage**, "Internal Storage", read-write.
- **Top folders:** `GARMIN`, `Music`, `Podcasts`, `Audiobooks`, `Poi`. The three audio folders
  were empty before the probe.

## Listing

- The fast listing (`GetObjectPropList`) and the plain one (`GetObjectHandles` +
  `GetObjectInfo`) agree on path, kind, size and date for all objects outside `GARMIN/`.
  Research had it as broken on Garmin; on this watch it is not. Six objects took 0.02 s fast
  and 0.1 s plain.
- **The watch reads tags the moment a file arrives.** Right after a send, without unplugging,
  it reports title, artist, album, album artist, genre, track number and duration for the new
  file over MTP.
- Modified dates come back; created dates are empty.

## Writing and reading

| File | Send | Watch's answer after the last byte | Speed | Read back |
|---|---|---|---|---|
| 80 KiB MP3 | 0.04 s | 0.03 s | n/a | identical |
| 100 MiB MP3 | 5.7 s | 0.15 s | 17.5 MiB/s | identical, 12 MiB/s |
| 1 GiB MP3 | 56.1 s | 0.16 s | 18.3 MiB/s | identical, 11 MiB/s |

The long wait after the last byte that research warned of (30 s and more on other models) did
not show: 0.16 s for 1 GiB. After every send the file was in the listing with the size sent.

## For the watch port

- **One holder, one open.** While any handle on the watch is alive in a process, a second open
  in the same process is refused as "held exclusively by another process". The app keeps one
  session and lets go of all of it before opening again.
- **Count 32 KiB per file** when working out whether a pick fits (500 small files can take up
  to 16 MiB more than their sizes add up to).
- **The watch can give the tags** for files this tool did not copy, so "not in the library"
  rows can show a title and artist.
- A whole-file check by size after each send is enough on this watch; reading back was
  byte-identical three times out of three.

## Category test files on the watch (check 5)

All five carry the artist "gmm-probe". After unplugging, note where each title shows up.

| Case | File in | Genre tag | Title on the watch | Shows up under |
|---|---|---|---|---|
| A | `Music/` | Podcast | gmm-probe A: genre Podcast, in Music | *open* |
| B | `Podcasts/` | Rock | gmm-probe B: genre Rock, in Podcasts | *open* |
| C | `Audiobooks/` | none | gmm-probe C: genre none, in Audiobooks | *open* |
| D | `Music/` | Audiobook | gmm-probe D: genre Audiobook, in Music | *open* |
| E | `Music/` (`.m4b`) | none | gmm-probe E: genre none, in Music, .m4b | Songs (owner, 2026-12-11) |

Remove them afterwards with `gmm-probe delete-test --all-probe-files`.

## Found while building the watch connection

- **Only real audio.** A file sent under an audio name whose bytes are not audio is answered
  with OK and then either dropped, or kept as an object the watch lists by handle but can
  neither describe nor delete (GeneralError for both). A folder holding one could no longer be
  listed through the library's listing; `DeleteObject` on the folder itself worked.
- **Six such objects were on the watch** (five in `Music/`, one in `Podcasts/`), left by the
  first test runs, which sent made-up bytes. The watch refused to delete them. After the
  watch was unplugged and plugged in again they were gone: `gmm-probe stuck-test-folders`
  found nothing.
- A handle the watch no longer knows is answered with GeneralError, not with "invalid handle".
- For about a quarter of a second after a session that deleted a folder, the next session's
  deletes are refused with GeneralError. The connection tries again for 2 s.
- A name that differs only in case from one in the folder is refused by the app before
  sending. What the watch itself would do with it was not tried.

## First real copy with the app

Four podcast episodes, 150 to 184 minutes each, 910 MB together, copied with `gmm serve` on
macOS through its own API: one alone in 8.2 s, then three in 43.8 s. Afterwards the watch
listed all four in `Podcasts/<show folder>/` with the sizes sent, and reported for each the
title, the artist, the genre "Podcast" and the full duration. Asking the app for the same
copy again gave "Nothing to copy" (4 already on the watch). The watch's free space went down
by 909.8 MB for 909.7 MB sent.

Seen on the way: the four files carry three different album tags (two have the guest's name
as album). If the watch groups podcasts by album, they show as three podcasts: open until
the owner has looked (bead `.27`).

## After the first unplug and replug (2026-12-11)

- **Handles are new after every plug-in.** All nine files had other handles, and the
  property called "persistent unique object identifier" changed with them. A file is
  therefore known across connections only by its path and size, which is what the app uses:
  after the replug it still found all four episodes as on the watch.
- **A test file played part-way shows nothing over the cable.** The owner played one of the
  20-second test files for a bit. Its play count (`UseCount`) stayed 0 and no other property
  of any file changed. Still open: whether the count moves after a file was played to the
  end.
- **Category test so far:** E (`.m4b`, no genre, in `Music/`) shows under Songs, so the
  extension alone does not make an audiobook. One test title shows under Podcasts; which one
  (A or B) and where C and D show is still to be noted.
- The watch's free space was 98,304 B (three steps of 32 KiB) lower than after the copy,
  with the same nine files: the watch stores something of its own after indexing.

## From Linux (Ubuntu 26.04, 2026-12-11)

The same watch on a Linux desktop box, over SSH, with the udev rule from the README in place
(the user had read and write on the device without sudo).

| Check | Result |
|---|---|
| Identify | Same as from macOS: `091e:52a7`, interface `ff/ff/00` named "MTP", software 24.20, 37 operations. |
| Listing | Both listing paths agree on 55 objects. |
| Write, read back | 100 MiB at 15.8 MiB/s, answer 0.16 s after the last byte, read back identical. |
| Delete | Gone from the listing; free space back by exactly 100 MiB (32 KiB steps). |
| Contract suite | 16 passed against the real watch, nothing left behind. |
| Who holds it | The desktop's file service (`gvfsd-mtp`) takes the watch the moment it appears in MTP mode. The probe names the holder; the app says "Another program holds the watch". After `gio mount -u <the mtp mount>` and Retry the app showed the watch within 1.5 s. |

**Difference from macOS: the watch did not switch to MTP on its own.** Plugged in three
times, it stayed the plain Garmin device (`091e:0003`, one vendor-specific interface without
a name) for minutes, with USB Mode = MTP set on the watch. No kernel driver was bound, the
device was not suspended, and the system's MTP probing looked at it at every plug-in ("was
not an MTP device"). After a USB reset from user space (`usbreset 091e:0003`, which
triggers no probing) it left after 15 s and came back as the MTP device. Not yet shown: that
the probing at plug-in is what holds it back (bead `.30`).

## Still open

| Check | What | Needs |
|---|---|---|
| 5 | Category rule (table above) | Unplug, look at the watch's music menus |
| 7 | When a new file appears in the watch's menus | Unplug, look |
| 8 | Does the play count change; what else changes after playing | Play one file to the end and half of another, plug in again, `gmm-probe snapshot --label after`, `gmm-probe diff` |
| 10 | No ghost entry after a delete | Look at the watch's menus |
| 11 | Free space against the watch's storage screen | Look |
| 13 | Passcode and USB Mode = Garmin: what the app sees | Change the setting, plug in |
| 1 | Why the watch does not switch to MTP at plug-in on Linux | One test with the system's MTP probing switched off for Garmin devices (bead `.31`) |
| 6, 16 | Playlists, limits (more than 500 files, long names) | Slice 2 |
