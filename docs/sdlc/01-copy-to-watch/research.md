# Research: how Garmin music watches expose and treat audio over USB

Researched 2026-12-06 from public sources only; no device was attached. Tags: `[primary]` = vendor doc, source code, registry, or a device's own log; `[anecdote]` = forum/user report; `[unverified]` = inference or unconfirmed. "Tool source" means the claim is what an open-source tool does, which is evidence about the watch only indirectly.

**Licence note, 2026-12-07 (D-31):** a few facts below cite two GPL-3 projects (openExpress, Music Manager). This project is MIT. From here on those sources are not read, and what is cited from them counts as unconfirmed until our own probe of the watch shows it.

## Summary (what matters for design)

1. **Transport is MTP only.** Music watches expose a vendor-class USB interface (ff/ff/00) whose interface string is "MTP", VID `091e`. There is no mass-storage option; the watch setting "USB Mode" offers MTP or Garmin.
2. **Root is `GARMIN/`, `Music/`, `Podcasts/`, `Audiobooks/`.** The device declares its own media folders and extensions in `GARMIN/GarminDevice.xml` (`MEDIA_TRACK`, `MEDIA_PODCAST`, `MEDIA_AUDIOBOOK`, `MEDIA_PLAYLIST`): read that instead of hard-coding.
3. **Category rule is not documented.** Garmin Express sorts by genre tag into the three folders; every working third-party tool writes folder *and* genre tag. Forum reports conflict on which one the watch itself uses.
4. **Formats:** mp3, m4a/aac (no ALAC, no DRM), m4b, adts, wav; playlists m3u/m3u8. ID3 tags are required. Garmin says "up to 500 files"; users report freezes at roughly 250–300 entries per playlist or genre.
5. **No index file to write.** The watch indexes by itself after unplug, into an internal library that MTP cannot see or repair. Re-sending to a path used before can "poison" it (firmware bug): never overwrite in place.
6. **Playback state: no file evidence.** But the watches advertise the read-only MTP property `0xDC91 Use Count` per track. Whether firmware updates it is unknown; it is the one lead for "finished listening".
7. **Free/total space reads fine** over `GetStorageInfo` (one storage). Streaming-service caches use space but are invisible in the MTP tree.
8. **Only one MTP client can hold the watch.** gvfsd-mtp (GNOME; Omarchy also ships `gvfs-mtp`) or KDE's kiod6 take it first. Ubuntu 26.04 ships libmtp 1.1.22, which does not know Fenix 8, FR970, Venu 4 or Vivoactive 5/6.
9. **Library pick:** libmtp (C, most proven with Garmin) or `mtp-rs` (pure Rust, active, Garmin quirks built in, young). Go is workable via go-mtpfs's `mtp` package. Python has no maintained MTP package.
10. **Prior art exists and is recent:** openExpress (Linux, Oct 2026), Music Manager (macOS), fixPodcastMetadata (macOS, 250-line MTP client). Read their source before specifying.

## 1. Transport

- `[primary]` Manuals describe one setting: "USB Mode: Sets the watch to use MTP (media transfer protocol) or Garmin mode when connected to a computer" ([Forerunner 965 System Settings](https://www8.garmin.com/manuals/webhelp/GUID-0221611A-992D-495E-8DED-1DD448F7A066/EN-US/GUID-1500E73F-F386-49AF-A542-25D4B1655A08.html); same text for fēnix 8 under Advanced System Settings, read via search summary only).
- `[primary]` Device logs show how MTP is exposed: `bDeviceClass 0`, "Interface description contains the string "MTP"", vendor extension `microsoft.com: 1.0` (FR970 [libmtp #305](https://github.com/libmtp/libmtp/issues/305), FR965 [#206](https://github.com/libmtp/libmtp/issues/206), fēnix 6 [SF #1852](https://sourceforge.net/p/libmtp/bugs/1852/)). FR245 Music: interface class 255/255/0, iInterface "MTP" ([SF #1884](https://sourceforge.net/p/libmtp/bugs/1884/)). So the interface is **not** the standard still-image class 06/01/01; detection must use the interface string or a VID match.
- `[anecdote]` With USB Mode = Garmin the watch prompts on plug-in and MTP starts only after accepting on the watch; music models offer MTP/Garmin, older non-music models Mass Storage/Garmin ([epix forum](https://forums.garmin.com/outdoor-recreation/outdoor-recreation/f/epix-2/285733/usb-drive-mode-is-needed-mtp-is-not-supported-on-mac), [FR965 forum](https://forums.garmin.com/sports-fitness/running-multisport/f/forerunner-965/373308/garmin-965-mtp-usb-broken)). No report of a music watch that can switch to mass storage.
- `[primary: tool docs]` Devices seen as USB drives are older or non-music: Forerunner 45/55, Instinct 2S, Edge 820 ([openExpress devices](https://github.com/TomaszBojanowski/openExpress/blob/main/docs/devices.md)).
- `[primary]` Product IDs from [libmtp `music-players.h`](https://github.com/libmtp/libmtp/blob/master/src/music-players.h) (master, 82 Garmin entries), VID `0x091e`:

| Family | Product IDs |
|---|---|
| Forerunner | 245 Music `4c05`; 255M `4f96`, 255S Music `4f97`; 265 `50a1`, 265S `50a2`; 955 Solar `4fb8`; 965 `50db`; 970 `51d5`; 570 `51de` |
| Fenix 6 Pro | 6S `4cd8`, 6 `4cda`, 6X `4cdb` |
| Fenix 7 | 7S `4f41`, 7 `4f42`, 7X/Enduro 2 `4f43`; 7S Pro `5116`, 7 Pro `5117` |
| Fenix 8 / 9 | 8 `51b6`, 8 AMOLED `51b8`, 8 Solar Sapphire `51b5`; 9 Pro `5359` |
| Epix | Gen 2 `4f67`; Pro Gen 2 `50d8`, `50d9`, 51 mm `50da` |
| Enduro | 2 `4f43` (shared with 7X); 3 `51df` |
| Venu | Venu `4c9a`; 2 `4e77`, 2S `4e78`, 2 Plus `4f0b`; 3S `50a5`; X1 `51fb`; 4 `5223`, 4 41 mm `5224` |
| Vivoactive | 4S `4c98`, 4 `4c99`; 5 `514a`; 6 `5211` |

- `[primary]` The table is incomplete (no Venu 3 45 mm, no Fenix 7X Pro, no FR955 non-solar entry) and IDs differ per size variant. **Do not whitelist by PID**; match VID `091e` plus the MTP interface. `[unverified]` The PID in "Garmin" USB mode was not found in any source.

## 2. Folder layout and categories

- `[primary: device log]` Forerunner 955 root over MTP: `GARMIN`, `Music`, `Audiobooks`, `Podcasts`; one storage "Internal Storage" ([mtp-rs PR #10 test log](https://github.com/vdavid/mtp-rs/pull/10)).
- `[primary: tool source]` `GARMIN/GarminDevice.xml` (namespace `http://www.garmin.com/xmlschemas/GarminDevice/v2`) lists `MassStorageMode/DataType` entries with `Name`, `File/Location/Path`, `FileExtension`, `TransferDirection`. The media types are `MEDIA_TRACK`, `MEDIA_PODCAST`, `MEDIA_AUDIOBOOK`, `MEDIA_PLAYLIST` ([openExpress xmldevice.py](https://github.com/TomaszBojanowski/openExpress/blob/main/openexpress/device/xmldevice.py), [music.py](https://github.com/TomaszBojanowski/openExpress/blob/main/openexpress/music.py)). Music Manager uses the same file to decide formats and whether a device takes music at all ([PROJECT-NOTES §6](https://github.com/RickyDive/musicmanager/blob/main/docs/PROJECT-NOTES.md)). A test fixture shows `Music/`+MP3, `Podcasts`+MP3, playlist `Music/`+M3U8; a real dump was not found, so actual values are `[unverified]`.
- `[primary: tool docs]` The XML holds the Unit ID, serial number and map unlock codes: never log or upload it ([openExpress troubleshooting](https://github.com/TomaszBojanowski/openExpress/blob/main/docs/troubleshooting.md)).
- **What Garmin Express writes** (as reproduced by tools that studied it; Garmin does not document it):
  - `[primary: tool source]` music `Music/<Artist | Various Artists | Unknown>/<Album>/<file>`; podcasts `Podcasts/<Album>/<file>`; audiobooks `Audiobooks/<Album>/<file>`; playlist `<playlist path>/<name>.m3u8` (openExpress music.py, "Layout follows Garmin Express").
  - `[primary: tool source]` a second tool says Express uses one level more: `Podcasts/<show>/<episode>/<file>` and `Audiobooks/<book>/<chapter>/<file>` ([fixPodcastMetadata](https://github.com/mcoliver/fixPodcastMetadata), confirmed against Express logs in its [forum post](https://forums.garmin.com/apps-software/mac-windows-software/f/garmin-express/446687/garmin-express-7-29-3-mac-can-t-sync-podcasts-storage-limit-reached-or-error-sending-files-workaround-inside)). Both layouts are reported to play.
  - `[anecdote]` Express decides the category from the **genre tag**: first genre "Audiobook(s)" or "Podcast" sends the file to that folder ([CIQ forum](https://forums.garmin.com/developer/connect-iq/f/app-ideas/400864/music-player-with-sleep-timer-fast-forward-rewind), [FR645 forum](https://forums.garmin.com/sports-fitness/running-multisport/f/forerunner-645-645-m/157672/podcast-order)). openExpress copies this: genre contains "podcast" → podcast, "audiobook"/"spoken word"/"speech"/"hörbuch"… → audiobook, else music.
- **How the watch itself decides** — no primary source; reports conflict:
  - `[anecdote]` Files copied by MTP into `Audiobooks/` with *no* genre tag were treated as audiobooks (resume position, 30 s skip); files copied into `Podcasts/` showed as plain songs (FR965, same CIQ thread).
  - `[anecdote]` Podcasts copied into `Podcasts/` "worked well" on a fēnix 6 ([forum](https://forums.garmin.com/outdoor-recreation/outdoor-recreation/f/fenix-6-series/192510/copy-music-files-directly)).
  - `[anecdote]` Files in `Audiobooks/` with genre "Audiobook" still showed partly under Podcasts on an FR945 ([forum](https://forums.garmin.com/sports-fitness/running-multisport/f/forerunner-945/248662/podcast-audiobook)).
  - `[primary: tool source]` Music Manager writes ID3v2.3 with genre "Podcast", album = show, title, artist, track = episode number, and calls these "the tags the watch needs" ([release notes 2.5](https://github.com/RickyDive/musicmanager/blob/main/docs/RELEASE-NOTES-2.5.md)).
  - No evidence that the `.m4b` extension alone sets the category. Garmin only says m4b is the "audiobook/podcast" file type.
- `[anecdote]` Audiobooks play in ascending track order, podcasts newest first (FR945/FR645 threads above).
- **Playlists:** both tools write UTF-8 `.m3u8` without header into `Music/`, but with different path bases: openExpress writes full device paths (`Music/Artist/Album/x.mp3`, LF); Music Manager writes paths relative to `Music/` (`Artist/Album/x.mp3`, CRLF) and states "Garmin reads playlists as paths relative to the Music folder" ([MTPService.swift](https://github.com/RickyDive/musicmanager/blob/main/MusicManager/MTPService.swift)). Which base the watch resolves is `[unverified]`.

## 3. Formats and limits

- `[primary, read via search summary; direct fetch returned 403]` [Audio File Type Support for Garmin Music Watches](https://support.garmin.com/en-US/?faq=JyNEOTsZaR3KMXqej3oQp5): audio `.mp3`, `.m4a` (ALAC not supported), `.m4b` (audiobook/podcast), `.aac`, `.adts`, `.wav`; playlists `.m3u`, `.m3u8` native, while `.wpl`, `.zpl`, `.pls` "are not supported natively and must be synced … using Garmin Express". "Can store up to 500 files if memory allows." DRM-protected AAC cannot be transferred. Files need ID3 tags, otherwise they show as alphanumeric strings or not at all.
- `[primary]` Manuals name only ".mp3 and .m4a" and require Garmin Express ([FR965](https://www8.garmin.com/manuals/webhelp/GUID-0221611A-992D-495E-8DED-1DD448F7A066/EN-US/GUID-CD4439DF-46FF-4279-A8D5-8DA61C87A4EB.html)). Direct MTP copy is not a documented path.
- `[primary: device log]` MTP object formats advertised (fēnix 6, FR965, FR970): MP3 `3009`, MP4 `b982`, AAC `b903`, WAV `3008`, M3U playlist `ba11`, abstract AV playlist `ba05`, text, undefined; FR965/970 also ASF `300c`. No FLAC, OGG or Opus.
- `[primary: tool source]` fixPodcastMetadata sends `.m4a`/`.m4b` as MP4 `b982` and MP3 as `3009`; Music Manager sends every file as libmtp's "unknown" filetype. Both report working, so the object format code does not seem to matter; the watch reads tags from the file itself.
- `[anecdote]` Limits and oddities:
  - Selecting a playlist or genre with about 250–300+ entries can freeze epix 2 / fēnix 7 / FR945 until a hard reboot; splitting by genre fixed it ([forum](https://forums.garmin.com/outdoor-recreation/outdoor-recreation/f/epix-2/287211/music-player-freezes-the-watch-with-around-300-songs-per-folder-playlist-genre)).
  - Bulk loads above ~300 files failed on FR245 where batches of ~100 with a replug between them succeeded ([forum](https://forums.garmin.com/sports-fitness/running-multisport/f/forerunner-245-series/209042/forerunner-245-music-database-corruption---even-with-3-77-clean-windows-10-and-new-garmin-express)).
  - Playlists dropped tracks whose metadata had non-ASCII characters (old report, fēnix 6X); `%20`-encoded paths in M3U did not resolve ([forum](https://forums.garmin.com/outdoor-recreation/outdoor-recreation/f/fenix-6-series/257132/garmin-express-itunes-device-playlist-not-consistent-with-actual-m3u-file-playlist-it-created-on-fenix-6x)).
  - MP3 files with extra streams were not recognised (fēnix 6 thread above). Single-file m4b chapters cannot be skipped.
- `[primary: tool source]` Names: tools replace `<>:"/\|?*` and control characters and strip trailing dots/spaces (openExpress `safe()`). Music Manager's notes imply the watch treats names case-insensitively (matching case-sensitively caused PTP error 2002 on folder creation) and that folder names come back sanitised (`AC/DC` → `AC_DC`) (§6, §8).
- `[primary: tool source]` Album art: embedded cover in ID3 `APIC` / MP4 `covr` is shown by the watch (Music Manager, fēnix 9 Pro). MTP "representative sample" is usually unsupported.
- No evidence found for: a maximum file size, a maximum path length, or a required ID3 version (ID3v2.3 is known to work).

## 4. Pick-up of new files

- `[primary: tool source]` No tool writes an index or database. openExpress, Music Manager and fixPodcastMetadata only create folders, send files and write `.m3u8`.
- `[anecdote]` After a Garmin Express sync, `Music/` held only folders and audio, no playlist or index file, hidden files included (FR955, [forum](https://forums.garmin.com/sports-fitness/running-multisport/f/forerunner-955-series/402291/how-to-copy-music-under-linux)).
- `[primary: tool docs]` Content appears after unplugging: "unplug the watch and your podcasts and audiobooks will be there" (fixPodcastMetadata README). openExpress saw the same pattern for other file types: the watch "took each once unplugged" (devices.md).
- `[anecdote]`+`[primary: bug report]` The watch keeps an internal library that MTP cannot see:
  - Sending a file twice to the same path makes it vanish; the path then stays unusable until factory reset, from Windows too (FR645 Music, [libmtp #307](https://github.com/libmtp/libmtp/issues/307), with reproduction steps).
  - Same on FR265: a filename once used is "remembered" after deletion; sends report success and are dropped ([forum PSA](https://forums.garmin.com/apps-software/mac-windows-software/f/garmin-express/440708/psa-why-your-mp3s-disappear-on-garmin-watches-via-mtp-and-how-to-actually-fix-it)). That author's fix: unique names never reused, ≤ 50 files per session, verify by listing.
  - "Zombie" playlists visible on the watch but not over MTP (FR245 thread above).
- Implication `[unverified]`: skip files already present, never replace in place, verify each send by listing the folder, and tell the user to unplug to index.

## 5. Playback state

- **No evidence** of any file readable over MTP that stores played state, resume position or bookmarks. Nothing in the three tools' source, their device notes, or forums.
- `[anecdote]` The watch does keep resume positions internally, unreliably: lost after charging (FR955), restart from the beginning (FR255 m4b), kept per book on FR945 ([1](https://forums.garmin.com/sports-fitness/running-multisport/f/forerunner-955-series/328346/issue-with-playback-resuming-after-charging), [2](https://forums.garmin.com/sports-fitness/running-multisport/f/forerunner-255-series/311354/255-audiobooks-always-restart-from-the-beginning), [3](https://forums.garmin.com/sports-fitness/running-multisport/f/forerunner-945/195671/audiobooks)).
- `[primary: device log]` **Lead:** fēnix 6, FR965 and FR970 advertise object property `dc91 Use Count` (UINT32, read-only) on audio objects, next to read-only `Duration`, `Artist`, `Album Name`, `Album Artist`, `Genre`, `Track` (libmtp #305, #206, SF #1852). So the watch parses tags itself and exposes them, and it has a play-count field. Whether the firmware ever increments it is `[unverified]`.
- `[primary]` Two places a state file could hide: folders the watch omits from standard `GetObjectHandles` but returns via Garmin vendor operation `0x9002` ([openExpress ptp.py](https://github.com/TomaszBojanowski/openExpress/blob/main/openexpress/device/ptp.py)); the logs list undocumented vendor ops `9000`–`9008` (fēnix 6) up to `900b` (FR970). And streaming apps keep `<ID>.DAT/.IDX/.IMT` in `Garmin/Apps/DATA` (Music Manager notes §5). Neither is known to hold "My Music" state.
- `[primary: device log]` Events supported: `ObjectAdded`, `ObjectRemoved`, `StoreAdded/Removed`, `DevicePropChanged`.

## 6. Storage info

- `[primary: device log]` `GetStorageInfo` (0x1005) is supported and returns sane values: FR970 `StorageID 0x00020001`, fixed RAM, generic hierarchical, read/write, `MaxCapacity 31058427904`, `FreeSpaceInBytes 16790683648`, description "Internal Storage" (#305); fēnix 6 the same shape, description "Primary" (SF #1852). `FreeSpaceInObjects` is `0xFFFFFFFF` (not reported).
- `[primary: tool source / reports]` Three tools rely on it: Music Manager (`MaxCapacity`, `FreeSpaceInBytes`), fixPodcastMetadata (raw 0x1005), openExpress via gvfs ("31.1 GB total, 4.4 GB free" in [FR970 report](https://github.com/TomaszBojanowski/openExpress/issues/72); also [#73](https://github.com/TomaszBojanowski/openExpress/issues/73), [#74](https://github.com/TomaszBojanowski/openExpress/issues/74)).
- No report of wrong free/total values was found. Two related caveats: `[primary: tool notes]` "the MTP tree does not show everything that occupies the flash" — streaming caches (Spotify, Deezer…) are invisible, so used space cannot be fully attributed (Music Manager §5); and some firmwares report slightly different *file* sizes for correct files (§8), so verify by name, not only size.

## 7. Linux access

- `[primary]` libmtp: every Garmin entry has `DEVICE_FLAGS_ANDROID_BUGS` = broken GetObjPropList + broken Set/SendObjectPropList + unload kernel driver + long timeout + force reset on close ([device-flags.h](https://github.com/libmtp/libmtp/blob/master/src/device-flags.h)). Timeouts are 20 s, or 60 s with the long-timeout flag ([libusb1-glue.c](https://github.com/libmtp/libmtp/blob/master/src/libusb1-glue.c)).
- `[primary]` Versions: latest release 1.1.23 (2026-02-15, 73 Garmin entries); master has 82. Arch ships 1.1.23; **Ubuntu 26.04 ships 1.1.22** (54 entries; missing Fenix 8, FR970/570, FR265S, Venu 3S/4/X1, Vivoactive 5/6, Epix Pro Gen 2, Enduro 3, Fenix 9 Pro) ([Launchpad](https://launchpad.net/ubuntu/+source/libmtp), [Arch](https://archlinux.org/packages/extra/x86_64/libmtp/)).
- `[primary]` Unknown Garmin PIDs still open ("Device recognized as MTP, no further probing", #305) but with device flags `0x0`: the Android flags are added automatically only for the `android.com` extension, which Garmin does not report ([libmtp.c](https://github.com/libmtp/libmtp/blob/master/src/libmtp.c) ~L2052). The flags are read from the caller-owned raw-device struct (`rawdevice->device_entry.device_flags`, L1955), so a caller can set them before `LIBMTP_Open_Raw_Device_Uncached`. `[unverified]` that this is enough on a real unknown watch.
- `[primary]` The devices do not support `SendObjectPropList` (`9808` is absent from the logs), which matches the report that `mtp-sendtr` metadata flags fail (forum PSA).
- **Who claims the device first:**
  - `[primary]` gvfs: the volume monitor reacts to udev property `ID_MTP_DEVICE`; MTP volumes are flagged `should_automount = TRUE`; the backend opens the device through libmtp and releases it on unmount ([gmtpvolumemonitor.c](https://gitlab.gnome.org/GNOME/gvfs/-/blob/master/monitor/mtp/gmtpvolumemonitor.c), [gmtpvolume.c](https://gitlab.gnome.org/GNOME/gvfs/-/blob/master/monitor/mtp/gmtpvolume.c), [gvfsbackendmtp.c](https://gitlab.gnome.org/GNOME/gvfs/-/blob/master/daemon/gvfsbackendmtp.c)). A second client then gets `libusb_claim_interface() = -6` (busy), as seen in SF #1852 and #1884.
  - `[primary]` Omarchy installs `gvfs-mtp` in its base package list ([omarchy-base.packages](https://raw.githubusercontent.com/basecamp/omarchy/HEAD/install/omarchy-base.packages)). `[unverified]` whether anything automounts there without a GNOME session.
  - `[primary: tool docs]` KDE: Dolphin uses kmtpd inside `kiod6`, which keeps every MTP device it opened and re-takes it on replug; fix is close Dolphin, `kquitapp6 kiod6`, replug (openExpress troubleshooting).
- **How other tools handle it:**
  - openExpress goes *through* gvfs (Gio), so it shares the mount instead of fighting it; for its own USB session it unmounts first. It detects "no access to USB node" and "KDE holds it" separately ([design note](https://github.com/TomaszBojanowski/openExpress/blob/main/docs/design/kto-trzyma-urzadzenie.md)).
  - libmtp's README suggests `killall gvfs-mtp-volume-monitor gvfs-gphoto2-volume-monitor` ([README](https://github.com/libmtp/libmtp/blob/master/README)).
  - android-file-transfer-linux reports "Device is already used by another process" and documents `fuser /dev/bus/usb/<bus>/<dev>` to find the holder ([FAQ](https://github.com/whoozle/android-file-transfer-linux/blob/master/FAQ.md)).
  - `[unverified]` `gio mount -u mtp://…` is the polite release; not tested here.
- **udev / permissions:**
  - `[primary]` libmtp's packaged rules tag known devices `ID_MTP_DEVICE=1`, `ID_MEDIA_PLAYER=1` and run `mtp-probe` on unknown devices of class 00/02/06/ef/ff ([mtp-hotplug.c](https://github.com/libmtp/libmtp/blob/master/util/mtp-hotplug.c)); systemd grants the logged-in seat user access to `ID_MEDIA_PLAYER` devices ([70-uaccess.rules](https://github.com/systemd/systemd/blob/main/rules.d/70-uaccess.rules.in)). So a desktop user with libmtp installed normally needs no extra rule.
  - `[primary: tool docs]` A rule is needed over SSH, for another seat, in containers, or without logind (openExpress design note). `[anecdote]` One FR955 user needed `/etc/udev/rules.d/51-garmin-usb.rules` setting `ENV{ID_MTP_DEVICE}="1"` for `091e:4fb8` before `gio mount` worked (FR955 Linux thread).
  - `[unverified]` A build without libmtp installed (pure Rust) would need its own rule, e.g. `SUBSYSTEM=="usb", ATTR{idVendor}=="091e", TAG+="uaccess"`.
- **Known quirks:**
  - `[primary]` Garmin sends the 12-byte PTP header and the payload as separate USB transfers and expects the same when receiving ("split header"); libmtp detects this, go-mtpfs has `SeparateHeader`, mtp-rs enables it for Garmin ([mtp-rs changelog](https://github.com/vdavid/mtp-rs/blob/main/CHANGELOG.md), fixPodcastMetadata source).
  - `[primary: tool docs]` An MTP session can hang mid-read on a fēnix 8 with USB still fine; only unplugging recovers. gvfs holds one mutex per mount and libmtp calls cannot be cancelled, so everything blocks. openExpress uses a 30 s no-progress limit; first mount took up to 20 s; reads ran at ~1.3 MB/s through gvfs ([design note](https://github.com/TomaszBojanowski/openExpress/blob/main/docs/design/zawieszenie-mtp.md)). An FR955 read 4.7 MB in ~0.7 s with direct USB (mtp-rs PR #10 log).
  - `[primary]` The device answers `SendObject` only after storing the file: a Garmin Edge 850 took 30–35 s after the last byte of a 151 MB file, breaking a 30 s timeout (mtp-rs changelog). Audiobooks need long send timeouts (fixPodcastMetadata uses 120 s).
  - `[primary: tool docs]` "Device Not Ready" after 45 s: check the watch screen, unlock a PIN, confirm prompts. The watch loses USB when the computer sleeps. A fēnix 8 sometimes restarts after unplug while taking in changes (openExpress troubleshooting). `[anecdote]` An on-watch "Start maps download?" prompt blocked MTP until declined ([Enduro 2 forum](https://forums.garmin.com/outdoor-recreation/outdoor-recreation/f/enduro-2/411940/mtp-with-linux)).
  - `[anecdote]` Plain `cp` onto a gvfs path fails ("Operation not supported"), `gio copy` works ([forum](https://forums.garmin.com/developer/connect-iq/f/discussion/223152/linux-sideloading-not-working)); files copied with simple-mtpfs arrived empty (FR955 thread); jmtpfs gave I/O errors on fēnix 5 Plus while gvfs file managers worked ([forum](https://forums.garmin.com/outdoor-recreation/outdoor-recreation-archive/f/fenix-5-plus-series/236989/mtp-issues-with-fenix-5-plus-on-debian)). FUSE mounts are the weak path.
  - `[anecdote]` Charge-only cables and oxidised contacts are a common cause of "not detected" (FR965 forum above).
  - No evidence found of MTP breaking after a specific watch firmware update on music watches. `[anecdote]` Edge devices changed behaviour with firmware (mass storage → MTP; descriptor bugs fixed in Edge 1050 11.x, [OpenMTP #389](https://github.com/ganeshrvel/openmtp/issues/389)).

## 8. macOS access

- `[primary]` Garmin: "Mac operating systems provide limited support for MTP file transfer mode"; use Garmin Express ([FR165 manual](https://www8.garmin.com/manuals/webhelp/GUID-607F08F6-33FC-40BF-9727-84E54043D82D/EN-GB/GUID-BBF41890-FB0B-4B45-AE18-E83442B68BA8.html)).
- What works:
  - `[primary]` libmtp + libusb: Homebrew formula `libmtp` 1.1.23 with Apple Silicon bottles ([formula](https://formulae.brew.sh/formula/libmtp)). Music Manager bundles both and is developed on a fēnix 9 Pro (PROJECT-NOTES §2). `[anecdote]` `mtp-sendtr` from libmtp 1.1.23 worked with an FR265 on macOS Sequoia (forum PSA).
  - `[primary]` A small own MTP client over pyusb/libusb: fixPodcastMetadata, tested on epix Pro 47 mm.
  - `[primary]` `mtp-rs` (used in production by a macOS file manager; CLI via `brew install vdavid/tap/mtp-rs`).
  - `[primary: issue tracker]` OpenMTP (Kalam engine = go-mtpx on a go-mtpfs fork): Garmin support since 3.2.0 (2022; fēnix 6/6S/7S reported), Edge 1050/Explore 2 trouble still open ([#153](https://github.com/ganeshrvel/openmtp/issues/153), #389). Latest 3.3.0 (2026-08-22).
  - `[primary]` android-file-transfer-linux builds on macOS, but its Homebrew cask is disabled ("fails_gatekeeper_check") ([cask](https://formulae.brew.sh/cask/whoozle-android-file-transfer)). No Garmin report found in its tracker.
  - `[anecdote]` Google's Android File Transfer works with FR955/Edge 1050 (epix forum; OpenMTP #389); Homebrew still lists it. One post calls it discontinued.
- Conflicts:
  - `[primary: tool source]` Garmin Express "holds the watch's USB connection while it is open"; fixPodcastMetadata offers to quit it. `[anecdote]` Android File Transfer and Express exclude each other (epix forum). OpenMTP's maintainer also names Google Drive, Dropbox and Samsung Smart Switch.
  - `[primary: library docs]` macOS `ptpcamerad` claims PTP/MTP devices on connect ([mtp-rs README](https://github.com/vdavid/mtp-rs/blob/main/crates/mtp-rs/README.md)). `[unverified]` whether it claims Garmin's vendor-class interface; no Garmin tool mentions it.

## 9. Library options

- **libmtp (C).** Own MTP stack on libusb-1.0; LGPL-2.1+. Linux and macOS. Active (1.1.23, Feb 2026; commits Nov 2026). Strongest Garmin evidence: device table, used under gvfs/openExpress and inside Music Manager. Costs: blocking, not thread-safe, calls cannot be cancelled, stale table on Ubuntu.
- **gvfs via Gio (Linux only).** Uses the system's gvfsd-mtp (libmtp inside). No device conflict on GNOME, no USB permissions to manage; this is openExpress's choice. Costs: needs `gvfs-mtp`/`gvfs-backends`, KDE conflict remains, hangs block the whole mount, no MTP properties (Use Count) or vendor ops.
- **mtp-rs (Rust, vdavid).** Pure Rust on `nusb`, no libusb/libmtp; MIT OR Apache-2.0. Linux, macOS, Windows. Very active but young: first release 2026-02, 0.41.0 on 2026-12-02. Garmin: FR955 read-only suite passes, Venu 2/2S detected by "MTP" interface string, split headers automatic, Edge 850 large-upload fix ([README](https://github.com/vdavid/mtp-rs/blob/main/crates/mtp-rs/README.md)). Has events, cancel, `Error::is_exclusive_access()`, raw `PtpSession::execute` for vendor ops. `[unverified]`: write path on a Garmin watch (README says uploads "need split headers", no write test listed), and object-property reads.
- **libmtp-rs (Rust, quebin31).** Binding to libmtp via `libmtp-sys` 1.1.17; MIT. Stale: last release 2020-10-27 ([crates.io](https://crates.io/crates/libmtp-rs)). No Garmin evidence.
- **`mtp` / `mtp_spec` (Rust, Serial-ATA).** v0.1.0, 2026-06-21, MIT OR Apache-2.0 ([crates.io](https://crates.io/crates/mtp)). No Garmin evidence; not evaluated further.
- **go-mtpfs `mtp` package (Go, hanwen).** Own MTP stack on libusb through cgo (`hanwen/usb`); New BSD. Has `SeparateHeader` and accepts devices whose interface string contains "MTP", which fits Garmin ([mtp.go](https://github.com/hanwen/go-mtpfs/blob/master/mtp/mtp.go)). Last commit 2026-11-27, no tagged releases. Garmin evidence only indirect (OpenMTP's fork).
- **go-mtpx (Go, ganeshrvel).** High-level wrapper on a go-mtpfs fork, OpenMTP's "Kalam". No licence file in the repo; last push 2024-04-26 ([repo](https://github.com/ganeshrvel/go-mtpx)). Garmin works in OpenMTP since 2022.
- **android-file-transfer-linux (C++, whoozle).** Own stack, "no extra dependencies (libptp or libmtp)"; LGPL-2.1; v4.6 2026-10-11. CLI `aft-mtp-cli`, FUSE mount, pybind11 Python bindings that are built from source and not on PyPI ([README](https://github.com/whoozle/android-file-transfer-linux)). Ubuntu 26.04 packages 4.5, Arch 4.6. No Garmin evidence found.
- **pymtp (Python).** ctypes binding to libmtp; licence "UNKNOWN" on PyPI; dead, 0.0.6 from 2013-10-11 ([PyPI](https://pypi.org/project/pymtp/)).
- **Own MTP client over pyusb (Python).** fixPodcastMetadata does open-session, storage IDs/info, list, send, delete and partial read in about 250 lines and works on an epix Pro. Viable for the small operation set this tool needs.

| Candidate | Lang | Kind | Licence | Linux / macOS | Maintenance | Garmin evidence |
|---|---|---|---|---|---|---|
| libmtp | C | own stack on libusb | LGPL-2.1+ | yes / yes (brew) | active, 1.1.23 Feb 2026 | strong: 82 device entries, gvfs, Music Manager |
| gvfs (Gio) | any | system service over libmtp | LGPL | yes / no | active | strong: openExpress on fēnix 6–8, FR970, VA5 |
| mtp-rs | Rust | pure Rust on nusb | MIT/Apache-2.0 | yes / yes | very active, 10 months old | good for reads (FR955, Venu 2); writes unverified |
| libmtp-rs | Rust | binding to libmtp | MIT | yes / yes | stale since 2020 | none |
| go-mtpfs `mtp` | Go | own stack, cgo libusb | New BSD | yes / via OpenMTP fork | active, no releases | indirect (OpenMTP) |
| go-mtpx | Go | wrapper on go-mtpfs fork | none stated | unverified / yes | stale since 2024-04 | OpenMTP: fēnix 6/7 ok, Edge mixed |
| android-file-transfer-linux | C++ (+Python binding) | own stack | LGPL-2.1 | yes / yes (cask disabled) | active, 4.6 Oct 2026 | none found |
| pymtp | Python | binding to libmtp | unknown | yes / yes | dead since 2013 | none |
| pyusb + own client | Python | DIY on libusb | own code | yes / yes | pyusb 1.3.1 (2025-01) | works on epix Pro (one script) |

## 10. Prior art

- **[openExpress](https://github.com/TomaszBojanowski/openExpress)** — Linux, Python, GTK4 + CLI, GPL-3.0-or-later, created 2026-10-11, pushed 2026-12-06. Full Garmin Express replacement including music, podcasts, audiobooks, playlists. Categories: genre tag → kind, or forced by the user; target folders from `GarminDevice.xml`. Playlists: `.m3u8`, full device paths. Skips files of equal size, announces replacements, verifies size after each write. Does not remove empty folders over MTP. gvfs: uses it rather than fights it (§7). Music reported working on fēnix 8, fēnix 6 Pro, FR970, vívoactive 5; not tried on FR955, Venu 3, Venu X1 ([devices](https://github.com/TomaszBojanowski/openExpress/blob/main/docs/devices.md)).
- **[Music Manager](https://github.com/RickyDive/musicmanager)** — macOS (Apple Silicon), Swift, GPL-3.0, libmtp bundled. Apple Music library → watch. `Music/<Artist>/<Album>/`, playlists deleted and recreated then read back and compared, podcasts to `Podcasts/` with rewritten ID3v2.3 tags. Verifies by file name. Tested mainly on a fēnix 9 Pro.
- **[fixPodcastMetadata](https://github.com/mcoliver/fixPodcastMetadata)** — macOS, Python, MIT. Fixes podcast tags and copies podcasts/audiobooks with its own MTP client; exists because Garmin Express 7.29/8.0 stopped syncing podcasts. Quits Garmin Express first.
- **[jamwatch](https://github.com/engdan77/jamwatch)** — Linux (Raspberry Pi), Python, FR745. Shells out to `mtp-tools`; erases the music folder and refills by rules; no playlists; runs as root.
- **OpenMTP / Android File Transfer** — generic file managers that forum users drag files with; no category or playlist logic.
- Not MTP, for context: [SubMusic](https://github.com/memen45/SubMusic) is a Connect IQ app that syncs from a Subsonic/Ampache server over Wi-Fi.

## Needs the real device

Run with the file manager closed and the gvfs mount released. Items 4, 5 and 8 decide spec questions.

1. **USB identity.** `lsusb -v -d 091e:` in both USB modes → PID, interface class, iInterface "MTP"; does "Garmin" mode enumerate differently?
2. **Capabilities.** `mtp-detect` → is the PID known to the installed libmtp (flags), which operations and properties (is `dc91 Use Count` there?), storage block.
3. **Root listing.** `mtp-folders` or `gio list -l mtp://<id>/` → look for `GARMIN`, `Music`, `Podcasts`, `Audiobooks` and anything else.
4. **Declared media folders.** Fetch `GARMIN/GarminDevice.xml` → the `MEDIA_TRACK/PODCAST/AUDIOBOOK/PLAYLIST` paths, extensions and direction. Treat the file as sensitive.
5. **Category rule.** Copy four tagged MP3s: genre "Podcast" into `Music/`; genre "Rock" into `Podcasts/`; no genre into `Audiobooks/`; genre "Audiobook" into `Music/`. Unplug and note the menu each lands in. Repeat one case with `.m4b`.
6. **Playlist path base.** Two playlists over the same tracks, one with `Music/Artist/Album/x.mp3` lines and one with `Artist/Album/x.mp3`; also LF vs CRLF and a non-ASCII title. Which show all tracks?
7. **Indexing.** After a copy, when does the track appear: before unplug, after unplug, after reboot? How long for 100 files?
8. **Finished-listening signal.** Record `mtp-tracks` output (it prints "Use count: N times" only when N is not 0) and a full tree listing with sizes and dates. Play one track fully and half a podcast, replug, diff. Does Use Count, any date, or any file change?
9. **Overwrite bug.** With a throwaway file name only: send the same path twice and see if it vanishes (libmtp #307). Risk: that one name may stay unusable until factory reset.
10. **Delete.** Delete a file over MTP → gone from the watch menus after unplug? Any ghost entry? Is an emptied folder a problem?
11. **Free space.** Compare `GetStorageInfo` with the watch's own storage screen, before and after a copy and a delete within one session.
12. **Who holds it.** On Ubuntu 26.04 and on Omarchy, plug in and run `gio mount -l` and `fuser /dev/bus/usb/<bus>/<dev>` → does gvfsd-mtp claim it without user action? Does `gio mount -u` free it?
13. **Lock and prompts.** With a passcode set, and with USB Mode = Garmin: does MTP enumerate before the PIN or prompt is answered? What does the client see meanwhile?
14. **Timeouts and speed.** Time a 100 MB and a 1 GB upload; measure the gap between last byte and the `SendObject` response.
15. **Unknown-PID path.** On Ubuntu 26.04 (libmtp 1.1.22), does a watch missing from the table list, send and delete correctly with flags 0?
16. **Limits.** More than 500 files; a 200-character file name; non-ASCII folder names; embedded cover art display.
17. **macOS, later slice.** Does `ptpcamerad` or anything else claim the watch when Garmin Express is not installed?
