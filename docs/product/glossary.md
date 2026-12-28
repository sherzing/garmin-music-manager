# Glossary

_Domain terms, one line each._

## Language

**Watch**:
The Garmin watch that audio is copied onto.
_Avoid_: device, wearable, player

**Library**:
The audio files I own, stored as local files or on a mounted network share.
_Avoid_: collection, catalog, media folder

**Copy**:
Putting items I picked from the library onto the watch, over the cable.
_Avoid_: sync, transfer, upload, send

**Remove**:
Taking audio files or lists I ticked off the watch, over the cable. The library is never touched.
_Avoid_: delete, unsync, clean up, erase

**Only copy**:
A file or a list on the watch that the library does not hold. Once removed it is gone, so it goes only with its own tick.
_Avoid_: orphan, foreign file, unknown file

**On the watch**:
Stored on the watch right now.
_Avoid_: synced, transferred, downloaded

**Not offering its music storage**:
The watch is plugged in and seen on the cable, but shows no way to reach its audio. Not the same as no watch: the cable works.
_Avoid_: not in MTP mode, stuck, not mounted

**Wake**:
Asking a watch that is not offering its music storage to start its cable connection again, so that it does. Only ever done because I pressed the button.
_Avoid_: reset, reconnect, restart the watch

**Break**:
The connection to the watch is lost for a moment and the watch is back at once, without me pulling the cable. The app shows nothing, and a copy goes on by itself.
_Avoid_: disconnect, drop, glitch

**Simulated watch**:
A folder on the computer that stands in for the watch, for trying the app and for tests. The page marks it as simulated.
_Avoid_: fake watch, mock, virtual watch

## The app

**Wristband**:
The app's name, as a person sees it: on the window, in the launcher, on the installers.
_Avoid_: Garmin Music Manager (the watch maker's name is in no app name), gmm (that is the terminal program)

**Desktop app**:
Wristband as a program with its own window (`wristband`). It shows the same page as the terminal version.
_Avoid_: GUI, native app, client

**Terminal version**:
The same app started as `gmm serve` and used in a browser.
_Avoid_: server, daemon, web version, backend

**First-start screen**:
What the desktop app shows instead of an empty library while no library folder is known: where the music is, and optionally podcasts, audiobooks and playlists.
_Avoid_: wizard, onboarding, setup dialog

**Folders**:
The library folders, one list per kind and one for playlists, and the screen in the desktop app that changes them.
_Avoid_: settings, preferences, sources

**Installer**:
The file a person installs the desktop app from: the dmg for a Mac, the deb for Ubuntu, the package for Arch.
_Avoid_: bundle, binary, artifact

## Kinds

**Kind**:
Whether an item is music, a podcast or an audiobook.
_Avoid_: type, category, genre

**Album**:
A set of music tracks that belong together; the usual unit I copy for music.
_Avoid_: release, record, folder

**Watch folder**:
A folder on the watch below Music, Podcasts or Audiobooks. A copy gives each album, show and book its own; the watch pane shows the files of one as a single row that opens. Ticked whole there, it is one line in the tray when removing.
_Avoid_: directory, group

**Track**:
A single piece of music.
_Avoid_: song, title, file

**Show**:
A podcast as a whole; its episodes are listed under it.
_Avoid_: podcast feed, series, channel

**Episode**:
One instalment of a show; the unit I copy for podcasts.
_Avoid_: cast, file

**Book**:
One audiobook as a whole, however many files it has; the unit I copy for audiobooks.
_Avoid_: title, audiobook file, chapter

**Playlist**:
A named list of tracks in an order I chose, kept as a file in a playlist folder. On the watch it shows in the playlist menu.
_Avoid_: mix, queue, list file, track list

**Entry**:
One line of a playlist: it names one file. An entry is a track, left out (not music), or not found.
_Avoid_: item, row, reference

**List**:
The file on the watch that carries a playlist: the paths of its tracks, in order, in the watch's music folder. A copy replaces only lists the tool wrote itself. A removal writes such a list again without a track that goes; a list from elsewhere goes only when I tick it.
_Avoid_: playlist file, m3u

## Listening

**New**:
An episode or book I have not listened to yet, whether it is in the library or on the watch.
_Avoid_: unplayed, unread, recent

**Started**:
An episode or book I have begun but not finished.
_Avoid_: in progress, partially played, resumed

**Not finished**:
New and started together.
_Avoid_: unfinished, open, pending

**Finished**:
An episode or book I have listened to the end, or to within the last two minutes. Music is never finished.
_Avoid_: played, done, completed
