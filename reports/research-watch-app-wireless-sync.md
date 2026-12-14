# Research: a watch app that syncs audio over Wi-Fi (Garmin tactix 8)

All sources read 2026-12-14; page dates given where shown (Garmin API pages: "Generated Dec 8, 2026"). "Secondary" = not from Garmin.

## Answer in five lines

1. Yes, it can be done: the tactix 8 supports Connect IQ "audio content provider" apps, which download audio over Wi-Fi straight to the watch and play it in the native music player. Several hobby apps already do this against self-hosted servers.
2. Hardest constraint: the server needs HTTPS with a certificate the watch itself accepts. Plain HTTP and self-signed certificates are reported not to work; Garmin publishes no list of accepted certificates.
3. Second: large downloads are slow and fragile (open Garmin bug tickets, no documented size limit), so long podcasts and audiobooks need splitting on the server.
4. Third: the audio lands in the app's own encrypted cache, not in "My Music". Side-loading the app needs the cable once per build, and side-loaded apps reportedly get no settings screen on the phone.
5. Unknown until tried on the watch: reaching a home-network address with an accepted certificate, real speed and size limits, and unattended sync on the charger.

## 1. The audio content provider app type

- "Plug-ins to the media player on music-enabled wearables". In sync mode "The device activates Wi-Fi and allows the audio content provider to request content for later offline playback" ([App Types](https://developer.garmin.com/connect-iq/connect-iq-basics/app-types/)).
- API level: the `Toybox.Media` module, open only to this app type, exists since 3.0.0 (App Types); the Wi-Fi sync delegate since 3.1.0 ([SyncDelegate](https://developer.garmin.com/connect-iq/api-docs/Toybox/Communications/SyncDelegate.html)).
- tactix 8: listed with the fēnix 8 at API level 6.0 ([Compatible Devices](https://developer.garmin.com/connect-iq/compatible-devices/)). Both device entries list app type "Audio Content Provider", memory limit 524288 bytes ([47/51mm](https://developer.garmin.com/connect-iq/device-reference/fenix847mm/), [Solar 51mm](https://developer.garmin.com/connect-iq/device-reference/fenix8solar51mm/)). The Media module's supported-device list names both ([Media](https://developer.garmin.com/connect-iq/api-docs/Toybox/Media.html)).

## 2. How audio gets onto the watch

- Flow: the app calls `Communications.startSync()`; the system restarts it in sync mode, asks `isSyncNeeded()`, then calls `onStartSync()`, which chains `makeWebRequest()` calls and reports progress ([Downloading Content](https://developer.garmin.com/connect-iq/core-topics/downloading-content/)).
- Audio request: `makeWebRequest` with response type `HTTP_RESPONSE_CONTENT_TYPE_AUDIO` (server content type "must be of the audio/* format") and `:mediaEncoding`; a callback reports bytes transferred ([Communications](https://developer.garmin.com/connect-iq/api-docs/Toybox/Communications.html)). On success the app receives a content reference and stores its ID ([Garmin sample, Apache-2.0](https://github.com/garmin/connectiq-apps/tree/master/audio-provider/monkeymusic)).
- Encodings: ADTS, MP3, M4A, WAV; no others listed (Media).
- Wi-Fi versus Bluetooth: content goes "via Wi-Fi directly to the watch" ([FAQ](https://developer.garmin.com/connect-iq/connect-iq-faq/how-do-i-create-an-audio-content-provider/)); the Bluetooth link to the phone "is too slow for downloading some content" (Downloading Content).
- Storage: hidden folders, AES-128 encrypted, one sandbox per app that "cannot be accessed by any other apps" (FAQ). So it is separate from music copied by cable; on the watch it is its own entry under Music Providers ([tactix 8 manual, Asia-Pacific edition](https://www8.garmin.com/manuals-apac/webhelp/tactix8series/EN-SG/GUID-CC9D7571-0507-4BF5-B4C6-BF857BCC293C-6844.html)). The app can delete items and read cache size and capacity (Media).
- Size and count limits for files or tracks: not found. Known: 512 KB app memory (device reference) and 32 KB per stored value ([Persisting Data](https://developer.garmin.com/connect-iq/core-topics/persisting-data/)).
- Playlists and order: no playlist object exists. The app implements a `ContentIterator` (current, next, previous), so it decides the order ([ContentIterator](https://developer.garmin.com/connect-iq/api-docs/Toybox/Media/ContentIterator.html)). Per track it shows title, artist, album ([ContentMetadata](https://developer.garmin.com/connect-iq/api-docs/Toybox/Media/ContentMetadata.html)).
- Podcasts and audiobooks: a track can start at a position in seconds ([ActiveContent](https://developer.garmin.com/connect-iq/api-docs/Toybox/Media/ActiveContent.html)); skip forward/back by set seconds, API 4.2.4 ([PlaybackProfile](https://developer.garmin.com/connect-iq/api-docs/Toybox/Media/PlaybackProfile.html)). A "played" flag or playback speed: not found.
- Playback reports: `onSong(contentRefId, songEvent, playbackPosition)` fires on start, skip, played-for-N-seconds, complete, stop, pause, resume ([ContentDelegate](https://developer.garmin.com/connect-iq/api-docs/Toybox/Media/ContentDelegate.html)). The app can "send it back to the provider via web calls, or during sync" (FAQ), so the server can learn what was listened to.

## 3. Network rules

- HTTPS: error -1001 "Indicates an https connection is required for the request" (Communications). Garmin's sample: "any endpoints you connect to should be secured with HTTPS"; its plain-HTTP test server is for the simulator only ([sample README](https://github.com/garmin/connectiq-apps/tree/master/audio-provider/monkeymusic)).
- Certificates: Garmin's rules on accepted authorities, self-signed or private CAs: not found. Garmin staff on device failures with Let's Encrypt: "we would not support Let's Encrypt certificates"; ticket opened to reconsider; status Acknowledged ([bug report, Aug 2024](https://forums.garmin.com/developer/connect-iq/i/bug-reports/makewebrequest-not-working-on-device-with-let-s-encrypt-certificate)). Secondary (forum users, same thread and [this one](https://forums.garmin.com/developer/connect-iq/i/bug-reports/tls-certificate-issue-with-fenix-7-and-epix-gen-2)): over Wi-Fi the watch uses its own smaller certificate store and cipher list; self-signed fails; RSA certificates (not ECDSA) with older TLS 1.2 ciphers work.
- Home-network address directly over Wi-Fi: not found. Secondary: the projects in section 6 ask for an HTTPS address, two explicitly a public one; none describes a home-network-only setup.
- Phone: the transfer needs no phone (FAQ). The watch must be paired with Garmin Connect or Garmin Express before Wi-Fi networks can be added ([manual](https://www8.garmin.com/manuals-apac/webhelp/tactix8series/EN-SG/GUID-7C7F2ACF-BB1B-4272-931B-A58D22B582D1-2159.html)). App settings are edited on the phone ([App Settings](https://developer.garmin.com/connect-iq/core-topics/properties-and-app-settings/)).
- When a sync runs: documented is the app calling `startSync()` after a user action. Unattended sync on the charger: not found. Secondary ([WatchShelf](https://github.com/JediBrooker/WatchShelf)): firmware polls `isSyncNeeded()` while charging; unverified on a real watch, its authors say. Background services get only 64 KB (device reference) and 30 seconds ([Backgrounding](https://developer.garmin.com/connect-iq/core-topics/backgrounding/)).

## 4. Building and installing for own use

- Language Monkey C. Tools: SDK Manager, Visual Studio Code extension or command line, simulator, Java 11+ ([Getting Started](https://developer.garmin.com/connect-iq/connect-iq-basics/getting-started/), [command line](https://developer.garmin.com/connect-iq/reference-guides/monkey-c-command-line-setup/)).
- Systems: Windows, Mac and Linux; "Connect IQ only supports Ubuntu Linux distributions" (Getting Started). SDK 9.3.1, updated Dec 8, 2026 ([SDK page](https://developer.garmin.com/connect-iq/sdk/)).
- Account and fees: the SDK Manager asks for a Garmin Connect login (Getting Started). No fee is stated for the SDK or free apps; selling costs $100 per year ([Merchant Onboarding](https://developer.garmin.com/connect-iq/monetization/merchant-onboarding/)).
- Licence (updated Aug 6, 2024): a "personal, revocable" licence to use the SDK "for the sole purpose of developing and testing Applications"; no redistribution of SDK, tools or sample code ([Agreement](https://developer.garmin.com/downloads/connect-iq/sdks/agreement.html)). A rule on open-sourcing one's own code: not found. Inference: MIT for own code is fine; keep SDK sample code out of the repository.
- Side-loading: build a file signed with an own RSA 4096 key and copy it to `GARMIN/APPS` over USB ([Your First App](https://developer.garmin.com/connect-iq/connect-iq-basics/your-first-app/)). It runs at "Developer" trust level; unsigned apps are deleted ([Security](https://developer.garmin.com/connect-iq/core-topics/security/)). Secondary: side-loaded apps have no phone settings (WatchShelf). Garmin's private alternative is a beta app, visible only to the own account ([Beta Apps](https://developer.garmin.com/connect-iq/core-topics/beta-apps/)).
- Store: developer account, age 18+, review within about 72 hours, privacy policy if data is collected ([Publishing](https://developer.garmin.com/connect-iq/core-topics/publishing-to-the-store/), Agreement). Visibility in Europe needs identity verification ([announcement, Feb 15, 2024](https://forums.garmin.com/developer/connect-iq/b/news-announcements/posts/developer-verification-begins-in-february)).

## 5. Limits and pain points

- Battery: "Downloading audio content can drain the battery"; external power may be required (tactix 8 manual). Wi-Fi refuses on low battery or battery saver (Communications).
- Reliability: error codes exist for dropped connection (-1004), unprocessable media (-1005) and full storage (-1000) (Communications). Developer reports in Garmin's bug tracker: a 1.8 MB file taking 7 to 54 seconds, and -1005 after a complete transfer, fēnix 7X Pro ([CIQQA-4877, Nov 13, 2026](https://forums.garmin.com/developer/connect-iq/i/bug-reports/fenix-7x-pro-connect-iq-audio-sync-multi-second-download-delays-and--1005-after-full-transfer)); failure after about 40 MB or on any file over 40 MB, Venu ([WERETECH-11176, May 3, 2021](https://forums.garmin.com/developer/connect-iq/i/bug-reports/wifi-audio-syncing-does-not-work-properly-on-vue-and-maybe-others)). A file-size limit stated by Garmin: not found.
- Deprecation: the `Media` sync calls "may be removed after System 9"; the `Communications` versions replace them (Media).

## 6. Existing apps (all secondary)

| Name | What it does | Licence | Link |
|---|---|---|---|
| Local Music Sync | Own MP3 folder; server plus watch app; one Forerunner 955 tested; public HTTPS tunnel | Apache-2.0 | [GitHub](https://github.com/andriimazur93/local-garmin-music-sync) |
| WatchShelf | Audiobookshelf books and podcasts; names the tactix 8; server cuts ~2 MB pieces; progress sync | MIT | [GitHub](https://github.com/JediBrooker/WatchShelf) |
| AbConnect | Audiobookshelf through a proxy that makes MP3 segments | MIT | [GitHub](https://github.com/mlentzen/AbConnect) |
| garminpodcast | Podcast cache server plus watch app with resume | MIT | [GitHub](https://github.com/eggprez/garminpodcast) |
| SubMusic | Subsonic, Ampache, Plex playlists and podcasts | GPL-3.0; front page only read | [GitHub](https://github.com/memen45/SubMusic) |
| Garmin Podcasts | Podcast app, archived 2023 | GPL-3.0; front page only read | [GitHub](https://github.com/lucasasselli/garmin-podcasts) |
| Cadenza, Koda, YuMusic | Plex, Jellyfin, Navidrome, Subsonic | not stated; store pages only | [Cadenza](https://apps.garmin.com/en-US/apps/2d27d725-3a76-4dfb-9155-3b093e04b871) [Koda](https://apps.garmin.com/en-US/apps/f7913a10-477e-4ff0-862a-a5f73e5015b2) [YuMusic](https://apps.garmin.com/apps/cdb7dbb1-66d9-4bd3-8894-f44e507cdd01) |
| MP3 Sync Play 2.0 | Own files sent from a browser, "No media server" | not stated; store page only | [Store](https://apps.garmin.com/en-US/apps/e5fcf614-df7c-46c2-b8cc-b5690956cf1a) |

## 7. What this means for the tool

The server would have to offer:
- HTTPS with an RSA certificate from a public authority (per the secondary reports in section 3), on an address the watch can reach.
- A small, paged list of what should be on the watch: playlists, track order, titles, format, start position.
- One download per track that answers with an `audio/*` type in MP3, M4A, ADTS or WAV; conversion of everything else; splitting of long files.
- A place to receive what the watch holds and what was played, with positions.
- A secret token, and sync plans that can be repeated safely after a failure.

What could make it fail: no accepted certificate without exposing the server to the internet; slow or failing transfers of a large library; no unattended sync; content sitting beside "My Music".

## Not found / open

- Accepted certificate authorities, private CA support, and reaching a private address over Wi-Fi: needs a try on the watch.
- Maximum file size, track count and real transfer speed on the tactix 8.
- Unattended sync on the charger; whether a background service may download audio.
- Whether a side-loaded audio app shows under Music Providers on the tactix 8 (forum users report it for other watches).
- Whether resume positions and play events stay correct for long files; battery cost per sync.
- Whether tags or cover art upset the watch (one secondary crash report, garminpodcast).
