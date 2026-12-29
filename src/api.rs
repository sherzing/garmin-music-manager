//! The HTTP API the UI talks to. Handlers never touch the file system: the
//! library comes from the scanner's last scan.

use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::config::LoadedConfig;
use crate::guard::{self, Guard};
use crate::library::{AudioFile, Entry, Kind, Library, Playlist, Unit};
use crate::listing::{self, Item, KindFilter, ListeningFilter, PlaceFilter};
use crate::on_watch::{Matches, Placed, PlaylistState, playlist_state};
use crate::scanner::Scanner;
use crate::store::{Kept, Listening, Store};
use crate::watch::keeper::{Keeper, Seen};
use crate::watch::{WatchFile, WatchPlaylist};

/// The UI: plain files in `ui/`, embedded in the program at build time, so
/// it runs with no network and no build step.
const UI_PAGE: &str = include_str!("../ui/index.html");
const UI_STYLE: &str = include_str!("../ui/style.css");
const UI_SCRIPT: &str = include_str!("../ui/app.js");

/// The build of the page: FNV-1a 64-bit over the three page files, a zero
/// byte between them, as 16 lower-case hex characters. A page whose script
/// names another build is older than the app.
static BUILD: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    format!(
        "{:016x}",
        fnv1a64(&[
            UI_PAGE.as_bytes(),
            UI_STYLE.as_bytes(),
            UI_SCRIPT.as_bytes()
        ])
    )
});

/// FNV-1a, 64 bits, over `parts` with a zero byte between them.
fn fnv1a64(parts: &[&[u8]]) -> u64 {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = OFFSET;
    for (i, part) in parts.iter().enumerate() {
        let separator: &[u8] = if i == 0 { &[] } else { &[0] };
        for &byte in separator.iter().chain(part.iter()) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(PRIME);
        }
    }
    hash
}

/// `index.html` with the addresses of the style and the script naming the
/// build, so a browser that kept an older one fetches them anew.
static STAMPED_PAGE: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    let stamp = |page: String, address: &str| {
        let plain = format!("\"{address}\"");
        assert!(page.contains(&plain), "index.html names {address}");
        page.replace(&plain, &format!("\"{address}?v={}\"", *BUILD))
    };
    stamp(stamp(UI_PAGE.to_string(), "/style.css"), "/app.js")
});

/// One embedded UI file with its content type. The browser checks it again
/// each time (`no-cache`), so a page it kept is not older than the app.
fn ui_file(content_type: &'static str, body: &'static str) -> Response {
    (
        [
            (axum::http::header::CONTENT_TYPE, content_type),
            (axum::http::header::CACHE_CONTROL, "no-cache"),
        ],
        body,
    )
        .into_response()
}

/// What follows from the library folders: the config file that names
/// them, their scanner and their copy record. Swapped as one unit when the
/// folders change, so a request never sees the scanner of one set of
/// folders with the store of another.
pub(crate) struct InUse {
    pub config: LoadedConfig,
    pub scanner: Scanner,
    pub store: Arc<Store>,
}

/// The [`InUse`] now. Shared with the watch keeper's clean-up, which takes
/// the store that is current when it runs.
#[derive(Clone)]
pub(crate) struct InUseNow {
    now: Arc<std::sync::RwLock<Arc<InUse>>>,
    /// The copy records of folders no longer in use that still note a
    /// send of audio under way, kept until that send is settled. In memory
    /// only, for this run of the app. Never one that notes a list: a list
    /// is settled by "whatever is at its path is its own", which holds at
    /// the cut but not against other folders, which may write a list of
    /// the same name there. A list cut before a change of folders is
    /// settled once its folders are in use again.
    before: Arc<std::sync::Mutex<Vec<Arc<Store>>>>,
}

impl InUseNow {
    pub fn new(in_use: InUse) -> InUseNow {
        InUseNow {
            now: Arc::new(std::sync::RwLock::new(Arc::new(in_use))),
            before: Default::default(),
        }
    }

    pub fn get(&self) -> Arc<InUse> {
        self.now.read().unwrap().clone()
    }

    /// Puts `in_use` in place; the one before ends once the last request
    /// that holds it is done. Its copy record is kept while it notes a send
    /// of audio under way (never a list, see `before`), so the next
    /// clean-up still settles that send. The path of every kept note goes
    /// among the names never used again of the record now in use, so no
    /// copy from these folders sends under it and a kept record never meets
    /// one of their files there. Reads the state files, so not on the async
    /// runtime.
    pub fn set(&self, in_use: InUse) {
        let store = in_use.store.clone();
        let gone = std::mem::replace(&mut *self.now.write().unwrap(), Arc::new(in_use));
        let mut before = self.before.lock().unwrap();
        if audio_send(&gone.store).is_some() && !before.iter().any(|s| Arc::ptr_eq(s, &gone.store))
        {
            before.push(gone.store.clone());
        }
        for kept in before.iter() {
            if let Some(sending) = audio_send(kept)
                && let Err(error) = store.add_deleted(&sending.watch_path)
            {
                crate::log::stderr_line(&format!("gmm: cannot keep the copy record: {error}"));
            }
        }
    }

    /// Settles every send under way that a cut-off copy left noted, when
    /// the app takes hold of the watch: first with the copy record in use,
    /// then with each one kept from folders used before. A kept record is
    /// let go once its send is settled; one the watch failed for stays for
    /// the next time.
    pub fn clean_up(&self, session: &mut dyn crate::watch::Session) {
        let stop = crate::watch::Stop::new();
        let store = self.get().store.clone();
        if let Err(error) = crate::copy::clean_up(session, &store, &stop) {
            cannot_clean_up(&error);
        }
        let before = self.before.lock().unwrap().clone();
        for kept in before {
            // Only a send of audio; a list noted there now is not this
            // record's to settle (the record in use may share its file).
            if audio_send(&kept).is_some()
                && let Err(error) = crate::copy::clean_up(session, &kept, &stop)
            {
                cannot_clean_up(&error);
            }
            if audio_send(&kept).is_none() {
                self.before
                    .lock()
                    .unwrap()
                    .retain(|s| !Arc::ptr_eq(s, &kept));
            }
        }
    }
}

/// The send of audio `store` notes as under way, if any.
fn audio_send(store: &Store) -> Option<crate::store::Sending> {
    store.sending_now().filter(|sending| !sending.list)
}

fn cannot_clean_up(error: &crate::watch::WatchError) {
    crate::log::stderr_line(&format!(
        "gmm: cannot remove the part of a file an unplug left: {error}"
    ));
}

pub(crate) struct AppState {
    pub in_use: InUseNow,
    pub keeper: Keeper,
    pub copier: crate::copy_api::Copier,
    pub remover: crate::remove_api::Remover,
    /// Held while a copy or a removal starts, so only one job takes the
    /// watch (spec RP5).
    pub starting: std::sync::Mutex<()>,
    pub tools: crate::copy::Tools,
    /// Where the lines about copies go.
    pub log: crate::Log,
    /// How long a copy the connection broke waits for the watch.
    pub resume_within: std::time::Duration,
    /// The folders of this computer the app uses outside the library.
    pub places: crate::Places,
    /// Whether the page may change the library folders.
    pub offer: crate::folders::Offer,
}

impl AppState {
    /// The config, scanner and store now, as one.
    pub fn in_use(&self) -> Arc<InUse> {
        self.in_use.get()
    }
}

pub(crate) fn router(state: Arc<AppState>, guard: Arc<Guard>) -> Router {
    Router::new()
        .route(
            "/",
            get(|| async { ui_file("text/html; charset=utf-8", STAMPED_PAGE.as_str()) }),
        )
        .route(
            "/style.css",
            get(|| async { ui_file("text/css; charset=utf-8", UI_STYLE) }),
        )
        .route(
            "/app.js",
            get(|| async { ui_file("text/javascript; charset=utf-8", UI_SCRIPT) }),
        )
        .route("/api/status", get(status))
        .route("/api/library", get(library_units))
        .route("/api/library/album", get(album))
        .route("/api/library/playlist", get(playlist))
        .route("/api/library/rescan", post(rescan))
        .route("/api/watch/files", get(watch_files))
        .route("/api/watch/retry", post(watch_retry))
        .route("/api/watch/wake", post(watch_wake))
        .route("/api/listening/step", post(listening_step))
        .route("/api/listening/set", post(listening_set))
        .merge(crate::copy_api::routes())
        .merge(crate::remove_api::routes())
        .merge(crate::folders::routes())
        .with_state(state)
        .layer(axum::middleware::from_fn_with_state(guard, guard::check))
}

#[derive(Serialize)]
struct Status {
    version: &'static str,
    /// The build of the page this app serves.
    build: &'static str,
    config: ConfigStatus,
    library: LibraryStatus,
    scan: ScanStatus,
    watch: serde_json::Value,
    state_file: crate::store::WhereKept,
    convert: ConvertStatus,
    /// Whether a removal runs: Copy is off then (spec RP5).
    removing: bool,
    /// Whether a copy runs or waits for the watch: Remove is off then (spec
    /// RP5), also on a page that did not start it.
    copying: bool,
}

/// Whether files the watch cannot play can be converted (spec P2), so the
/// UI can say so before a copy.
#[derive(Serialize)]
struct ConvertStatus {
    available: bool,
    /// The ffmpeg program in use.
    ffmpeg: Option<PathBuf>,
    /// Why converting is not available, when it is not.
    note: Option<String>,
}

#[derive(Serialize)]
struct ConfigStatus {
    path: PathBuf,
    found: bool,
    note: Option<String>,
}

#[derive(Serialize)]
struct LibraryStatus {
    music: Vec<FolderStatus>,
    podcasts: Vec<FolderStatus>,
    audiobooks: Vec<FolderStatus>,
    /// The playlist folders (spec PL4).
    playlists: Vec<FolderStatus>,
}

#[derive(Serialize)]
struct FolderStatus {
    path: PathBuf,
    /// `null` until the scanner has got to the folder.
    reachable: Option<bool>,
}

#[derive(Serialize)]
struct ScanStatus {
    running: bool,
    scans_finished: u64,
    folders: usize,
    folders_done: usize,
    files_found: usize,
    files_read: usize,
}

fn folders(library: &Library, kind: Kind) -> Vec<FolderStatus> {
    library
        .folders()
        .iter()
        .filter(|f| f.kind == kind)
        .map(|f| FolderStatus {
            path: f.path.clone(),
            reachable: f.reachable,
        })
        .collect()
}

async fn status(State(state): State<Arc<AppState>>) -> Json<Status> {
    let in_use = state.in_use();
    let library = in_use.scanner.library();
    let progress = in_use.scanner.progress();
    Json(Status {
        version: env!("CARGO_PKG_VERSION"),
        build: BUILD.as_str(),
        config: ConfigStatus {
            path: in_use.config.path.clone(),
            found: in_use.config.found,
            note: in_use.config.note(),
        },
        library: LibraryStatus {
            music: folders(&library, Kind::Music),
            podcasts: folders(&library, Kind::Podcast),
            audiobooks: folders(&library, Kind::Audiobook),
            playlists: library
                .playlist_folders()
                .iter()
                .map(|f| FolderStatus {
                    path: f.path.clone(),
                    reachable: f.reachable,
                })
                .collect(),
        },
        scan: ScanStatus {
            running: progress.running,
            scans_finished: progress.scans_finished,
            folders: progress.scan.folders,
            folders_done: progress.scan.folders_done,
            files_found: progress.scan.files_found,
            files_read: progress.scan.files_read,
        },
        watch: watch_status(&state.keeper.seen(), state.keeper.is_simulated()),
        state_file: in_use.store.where_kept(),
        removing: state.remover.is_running(),
        copying: state.copier.is_running(),
        convert: ConvertStatus {
            available: state.tools.converter.ffmpeg().is_some(),
            ffmpeg: state.tools.converter.ffmpeg().map(PathBuf::from),
            note: state.tools.converter.note().map(str::to_string),
        },
    })
}

/// The things to check when no watch is found (spec W3).
const CHECKS: [&str; 2] = [
    "A data cable: many charging cables carry no data. Plug straight into the computer.",
    "USB Mode = MTP on the watch (Watch Settings > System > Advanced > USB Mode).",
];

/// One more thing to check on a Mac. A Mac laptop asks before a USB
/// accessory new to it may connect and keeps it off its USB list until
/// then, so the app sees no watch. The watch joins USB twice, first in
/// Garmin's own mode and then as its music storage, and the Mac takes these
/// for two accessories: at the first plug-in it asks twice. Seen by the
/// owner on 2026-12-26 (bead garmin-music-manager-hit): after the second
/// question the watch showed only when plugged in again.
const MAC_CHECK: &str = "If the Mac asks to allow the accessory, choose Allow. The first time \
                         it can ask twice, about a minute apart. If the watch does not show \
                         after that, unplug it and plug it in again.";

/// The things to check when no watch is found, on a Mac (`mac`) or elsewhere.
fn checks(mac: bool) -> Vec<&'static str> {
    let mut checks = CHECKS.to_vec();
    if mac {
        checks.push(MAC_CHECK);
    }
    checks
}

/// What to do when the watch is plugged in but has not offered its music
/// storage within the grace, in the order the cause is likeliest.
const NOT_OFFERING_CHECKS: [&str; 3] = [
    "Unplug the watch and plug it in again.",
    "Unlock the watch and answer any question on its screen.",
    "USB Mode = MTP on the watch (Watch Settings > System > Advanced > USB Mode).",
];

/// Where the UI sends a wake.
const WAKE: &str = "/api/watch/wake";

/// Where the UI sends a Retry.
const RETRY: &str = "/api/watch/retry";

/// The watch part of the status for a watch plugged in but not offering its
/// music storage: a calm waiting line within the grace; after it, the
/// message, the checks and a wake; after a wake, a line saying the app waits
/// for the watch, or, when the wake could not be done, why, with the wake
/// again.
fn not_offering_status(
    waiting: bool,
    waking: bool,
    wake_failed: Option<&str>,
    simulated: bool,
) -> serde_json::Value {
    if waiting {
        return serde_json::json!({
            "state": "not_offering", "simulated": simulated,
            "waiting": "A Garmin watch is plugged in. Waiting for it to offer its music \
                        storage; this can take a minute.",
        });
    }
    let mut status = serde_json::json!({
        "state": "not_offering", "simulated": simulated,
        "message": crate::watch::WatchError::NotOffering.to_string(),
        "checks": NOT_OFFERING_CHECKS,
    });
    if waking {
        status["waking"] = "Asked the watch to start again; this can take a minute.".into();
    } else {
        status["wake"] = WAKE.into();
    }
    if let (false, Some(why)) = (waking, wake_failed) {
        status["wake_failed"] =
            format!("The watch could not be started again: {why}. Unplug it and plug it in again.")
                .into();
    }
    status
}

/// The watch part of the status, one shape per state.
fn watch_status(seen: &Seen, simulated: bool) -> serde_json::Value {
    match seen {
        Seen::Looking => serde_json::json!({
            "state": "looking", "simulated": simulated,
            "message": "Looking for the watch.",
        }),
        Seen::None => serde_json::json!({
            "state": "none", "simulated": simulated,
            "message": "No watch found.", "checks": checks(cfg!(target_os = "macos")),
        }),
        Seen::NotOffering {
            waiting,
            waking,
            wake_failed,
        } => not_offering_status(*waiting, *waking, wake_failed.as_deref(), simulated),
        Seen::Unplugged => serde_json::json!({
            "state": "unplugged", "simulated": simulated,
            "message": "The watch was unplugged.", "checks": checks(cfg!(target_os = "macos")),
        }),
        Seen::NotAnswering => serde_json::json!({
            "state": "not_answering", "simulated": simulated,
            "message": "The watch stopped answering, so the app let go of it. Unplug it, \
                        plug it in again, then Retry.",
            "retry": RETRY,
        }),
        Seen::Failed(why) => serde_json::json!({
            "state": "failed", "simulated": simulated,
            "message": why, "retry": RETRY,
        }),
        Seen::Held => serde_json::json!({
            "state": "held", "simulated": simulated,
            "message": "Another program holds the watch. Close it (on Linux usually the file \
                        manager showing the watch; on macOS Garmin Express or Android File \
                        Transfer), then Retry.",
            "retry": RETRY,
        }),
        Seen::PluggedIn(on_watch) => serde_json::json!({
            "state": "plugged_in", "simulated": simulated,
            "name": on_watch.name,
            "capacity": on_watch.space.capacity,
            "used": on_watch.space.used(),
            "free": on_watch.space.free,
            "audio_files": on_watch.files.len(),
            "unreadable_folders": *on_watch.unreadable_folders,
        }),
    }
}

/// A pick unit as the listing shows it: an album without its tracks (they
/// come from a second call), a loose track, a show with its episodes, a book.
#[derive(Serialize)]
#[serde(tag = "unit", rename_all = "lowercase")]
enum UnitView<'a> {
    Album {
        id: &'a str,
        kind: Kind,
        name: &'a str,
        artist: Option<&'a str>,
        artists_mixed: bool,
        tracks: usize,
        size: u64,
        needs_converting: bool,
        on_watch: Placed,
        tracks_on_watch: usize,
    },
    Track {
        id: &'a str,
        kind: Kind,
        title: &'a str,
        artist: Option<&'a str>,
        album: Option<&'a str>,
        size: u64,
        format: &'a str,
        needs_converting: bool,
        on_watch: Placed,
    },
    Show {
        id: &'a str,
        kind: Kind,
        name: &'a str,
        on_watch: Placed,
        episodes: Vec<EpisodeView<'a>>,
    },
    Book {
        id: &'a str,
        kind: Kind,
        title: &'a str,
        author: Option<&'a str>,
        authors_mixed: bool,
        files: usize,
        size: u64,
        needs_converting: bool,
        on_watch: Placed,
        files_on_watch: usize,
        listening: Listening,
    },
}

#[derive(Serialize)]
struct EpisodeView<'a> {
    id: &'a str,
    title: &'a str,
    modified: i64,
    size: u64,
    format: &'a str,
    needs_converting: bool,
    on_watch: Placed,
    listening: Listening,
}

/// What a view adds to the library: the listening state and what is on the
/// watch.
struct Known<'a> {
    kept: &'a Kept,
    matches: &'a Matches,
}

fn episode_view<'a>(file: &'a AudioFile, known: &Known) -> EpisodeView<'a> {
    EpisodeView {
        id: &file.id,
        title: &file.title,
        modified: file.modified,
        size: file.size,
        format: &file.format,
        needs_converting: file.needs_converting,
        on_watch: known.matches.placed_one(file),
        listening: known.kept.listening(&file.id),
    }
}

fn unit_view<'a>(unit: &'a Unit, known: &Known) -> UnitView<'a> {
    let size = |files: &[AudioFile]| files.iter().map(|f| f.size).sum();
    let converting = |files: &[AudioFile]| files.iter().any(|f| f.needs_converting);
    match unit {
        Unit::Album(album) => {
            let (tracks_on_watch, on_watch) = known.matches.placed(&album.tracks);
            UnitView::Album {
                id: &album.id,
                kind: unit.kind(),
                name: &album.name,
                artist: album.artist.as_deref(),
                artists_mixed: album.artists_mixed,
                tracks: album.tracks.len(),
                size: size(&album.tracks),
                needs_converting: converting(&album.tracks),
                on_watch,
                tracks_on_watch,
            }
        }
        Unit::Track(track) => UnitView::Track {
            id: &track.id,
            kind: unit.kind(),
            title: &track.title,
            artist: track.tags.artist.as_deref(),
            album: track.tags.album.as_deref(),
            size: track.size,
            format: &track.format,
            needs_converting: track.needs_converting,
            on_watch: known.matches.placed_one(track),
        },
        Unit::Show(show) => UnitView::Show {
            id: &show.id,
            kind: unit.kind(),
            name: &show.name,
            on_watch: known.matches.placed(&show.episodes).1,
            episodes: show
                .episodes
                .iter()
                .map(|e| episode_view(e, known))
                .collect(),
        },
        Unit::Book(book) => {
            let (files_on_watch, on_watch) = known.matches.placed(&book.files);
            UnitView::Book {
                id: &book.id,
                kind: unit.kind(),
                title: &book.title,
                author: book.author.as_deref(),
                authors_mixed: book.authors_mixed,
                files: book.files.len(),
                size: size(&book.files),
                needs_converting: converting(&book.files),
                on_watch,
                files_on_watch,
                listening: known.kept.listening(&book.id),
            }
        }
    }
}

/// A playlist as the listing shows it: its counts and where it stands
/// against the watch (spec PV1, PV2, PV4).
#[derive(Serialize)]
struct PlaylistView<'a> {
    unit: &'static str,
    id: &'a str,
    name: &'a str,
    readable: bool,
    /// Every entry.
    entries: usize,
    /// The entries that are tracks.
    tracks: usize,
    tracks_on_watch: usize,
    not_found: usize,
    left_out: usize,
    on_watch: Placed,
    list: ListState,
    warning: Option<String>,
}

/// Where a playlist's list stands on the watch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum ListState {
    NotOnWatch,
    OnWatch,
    Changed,
    NameTaken,
}

/// The tracks of `playlists`: the matches must cover those outside the
/// library too.
fn playlist_tracks(playlists: &[Playlist]) -> impl Iterator<Item = &AudioFile> {
    playlists
        .iter()
        .flat_map(|p| &p.entries)
        .filter_map(|entry| match entry {
            Entry::Track(file) => Some(file),
            _ => None,
        })
}

/// The matches for the library's files and the tracks of its playlists.
fn playlist_matches(library: &Library, on_watch: &[WatchFile], kept: &Kept) -> Matches {
    Matches::of(
        library.files().chain(playlist_tracks(library.playlists())),
        on_watch,
        kept.copied(),
    )
}

/// The library's playlists whose name matches the search `query`, as the
/// listing shows them, by id.
/// `matches` must cover the playlists' tracks ([`playlist_matches`]).
fn playlist_views<'a>(
    library: &'a Library,
    query: &str,
    watch_lists: &[WatchPlaylist],
    kept: &Kept,
    matches: &Matches,
) -> Vec<PlaylistView<'a>> {
    library
        .search_playlists(query)
        .into_iter()
        .map(|playlist| playlist_view(playlist, watch_lists, kept, matches))
        .collect()
}

fn playlist_view<'a>(
    playlist: &'a Playlist,
    watch_lists: &[WatchPlaylist],
    kept: &Kept,
    matches: &Matches,
) -> PlaylistView<'a> {
    let (mut tracks, mut tracks_on_watch, mut not_found, mut left_out) = (0, 0, 0, 0);
    for entry in &playlist.entries {
        match entry {
            Entry::Track(file) => {
                tracks += 1;
                if matches.has(file) {
                    tracks_on_watch += 1;
                }
            }
            Entry::NotFound { .. } => not_found += 1,
            Entry::LeftOut { .. } => left_out += 1,
        }
    }
    let list = match playlist_state(playlist, watch_lists, kept, matches) {
        PlaylistState::NotOnWatch => ListState::NotOnWatch,
        PlaylistState::OnWatch(_) => ListState::OnWatch,
        PlaylistState::Changed(_) => ListState::Changed,
        PlaylistState::NameTaken(_) => ListState::NameTaken,
    };
    let on_watch = if list == ListState::OnWatch {
        Placed::Yes
    } else if list == ListState::Changed || tracks_on_watch > 0 {
        Placed::Partly
    } else {
        Placed::No
    };
    PlaylistView {
        unit: "playlist",
        id: &playlist.id,
        name: &playlist.name,
        readable: playlist.readable,
        entries: playlist.entries.len(),
        tracks,
        tracks_on_watch,
        not_found,
        left_out,
        on_watch,
        list,
        warning: crate::copy::playlist_warning(tracks),
    }
}

#[derive(Deserialize)]
struct ListQuery {
    /// Search words; empty lists everything.
    #[serde(default)]
    q: String,
    #[serde(default)]
    kind: KindFilter,
    #[serde(default)]
    place: PlaceFilter,
    listening: Option<ListeningFilter>,
}

/// The pick units, or those that match the search, through the kind,
/// place and listening filters. An album that matches the search through
/// some of its tracks lists them under `matching_tracks`; a show lists only
/// the episodes that match the search and the filters, and is left out when
/// none do.
async fn library_units(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ListQuery>,
) -> Json<serde_json::Value> {
    let in_use = state.in_use();
    let library = in_use.scanner.library();
    let kept = in_use.store.kept();
    // One look at the watch for its files and its lists.
    let seen = state.keeper.seen();
    let on_watch = files_seen(&seen);
    // The library's files and its playlists' tracks: a track copied for a
    // playlist from outside the music folders is in the library too.
    let matches = playlist_matches(&library, &on_watch, &kept);
    let known = Known {
        kept: &kept,
        matches: &matches,
    };
    let listened = |id: &str| {
        query
            .listening
            .is_none_or(|filter| filter.lets_through(kept.listening(id)))
    };
    // Playlists first. They have no listening state, as albums have none.
    let mut units: Vec<serde_json::Value> = Vec::new();
    if query.kind.lists_playlists() && query.listening.is_none() {
        let watch_lists = lists_seen(&seen);
        units.extend(
            playlist_views(&library, &query.q, &watch_lists, &kept, &matches)
                .into_iter()
                .filter(|view| query.place.lets_through(view.on_watch))
                .map(|view| serde_json::to_value(view).expect("serialisable")),
        );
    }
    for hit in library.search(&query.q) {
        let unit = hit.unit;
        if !query.kind.lets_through(unit.kind()) {
            continue;
        }
        let view = unit_view(unit, &known);
        let placed = match &view {
            UnitView::Album { on_watch, .. }
            | UnitView::Track { on_watch, .. }
            | UnitView::Book { on_watch, .. } => *on_watch,
            // A show's episodes are filtered one by one.
            UnitView::Show { .. } => Placed::Partly,
        };
        if !query.place.lets_through(placed) {
            continue;
        }
        let mut view = serde_json::to_value(view).expect("serialisable");
        match unit {
            Unit::Album(_) | Unit::Track(_) => {
                if query.listening.is_some() {
                    continue;
                }
                if let (Unit::Album(_), Some(matching)) = (unit, &hit.matching) {
                    let tracks: Vec<TrackView> = matching
                        .iter()
                        .filter(|t| query.place.lets_through(matches.placed_one(t)))
                        .map(|t| track_view(t, &matches))
                        .collect();
                    if tracks.is_empty() {
                        continue;
                    }
                    view["matching_tracks"] = serde_json::to_value(tracks).expect("serialisable");
                }
            }
            Unit::Show(show) => {
                let episodes: Vec<&AudioFile> = match &hit.matching {
                    Some(matching) => matching.clone(),
                    None => show.episodes.iter().collect(),
                };
                let episodes: Vec<EpisodeView> = episodes
                    .into_iter()
                    .filter(|e| listened(&e.id))
                    .filter(|e| query.place.lets_through(matches.placed_one(e)))
                    .map(|e| episode_view(e, &known))
                    .collect();
                if episodes.is_empty() {
                    continue;
                }
                view["episodes"] = serde_json::to_value(episodes).expect("serialisable");
            }
            Unit::Book(book) => {
                if !listened(&book.id) {
                    continue;
                }
            }
        }
        units.push(view);
    }
    // Files on the watch that match nothing in the library have no listening
    // state, and are on the watch.
    let shows_watch_only = query.listening.is_none() && query.place != PlaceFilter::NotOnWatch;
    let not_in_library: Vec<&WatchFile> = on_watch
        .iter()
        .filter(|_| shows_watch_only)
        .filter(|f| query.kind.lets_through(f.kind))
        .filter(|f| !matches.in_library(&f.path))
        .filter(|f| listing::watch_file_matches(f, &query.q))
        .collect();
    Json(serde_json::json!({ "units": units, "not_in_library": not_in_library }))
}

#[derive(Deserialize)]
struct IdQuery {
    id: String,
}

#[derive(Serialize)]
struct TrackView<'a> {
    id: &'a str,
    title: &'a str,
    artist: Option<&'a str>,
    number: Option<u32>,
    disc: Option<u32>,
    size: u64,
    format: &'a str,
    needs_converting: bool,
    on_watch: Placed,
}

fn track_view<'a>(file: &'a AudioFile, matches: &Matches) -> TrackView<'a> {
    TrackView {
        id: &file.id,
        title: &file.title,
        artist: file.tags.artist.as_deref(),
        number: file.tags.number,
        disc: file.tags.disc,
        size: file.size,
        format: &file.format,
        needs_converting: file.needs_converting,
        on_watch: matches.placed_one(file),
    }
}

fn not_found(what: &str, id: &str) -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(serde_json::json!({ "error": format!("No {what} with id {id} in the library.") })),
    )
        .into_response()
}

/// An album with its tracks, each with its own id so one track can be picked
/// and whether it is on the watch.
async fn album(State(state): State<Arc<AppState>>, Query(query): Query<IdQuery>) -> Response {
    let in_use = state.in_use();
    let library = in_use.scanner.library();
    let Some(Unit::Album(album)) = library.unit(&query.id) else {
        return not_found("album", &query.id);
    };
    let matches = Matches::new(
        &library,
        &files_seen(&state.keeper.seen()),
        in_use.store.kept().copied(),
    );
    Json(serde_json::json!({
        "id": album.id,
        "name": album.name,
        "artist": album.artist,
        "artists_mixed": album.artists_mixed,
        "tracks": album
            .tracks
            .iter()
            .map(|t| track_view(t, &matches))
            .collect::<Vec<_>>(),
    }))
    .into_response()
}

/// One entry of a playlist as the playlist call shows it.
#[derive(Serialize)]
#[serde(tag = "entry", rename_all = "snake_case")]
enum EntryView<'a> {
    Track {
        id: &'a str,
        title: &'a str,
        artist: Option<&'a str>,
        album: Option<&'a str>,
        size: u64,
        format: &'a str,
        needs_converting: bool,
        on_watch: Placed,
    },
    LeftOut {
        /// The path as written in the playlist file.
        written: &'a str,
        kind: Kind,
    },
    NotFound {
        /// The path as written in the playlist file.
        written: &'a str,
    },
}

fn entry_view<'a>(entry: &'a Entry, matches: &Matches) -> EntryView<'a> {
    match entry {
        Entry::Track(file) => EntryView::Track {
            id: &file.id,
            title: &file.title,
            artist: file.tags.artist.as_deref(),
            album: file.tags.album.as_deref(),
            size: file.size,
            format: &file.format,
            needs_converting: file.needs_converting,
            on_watch: matches.placed_one(file),
        },
        Entry::LeftOut { written, kind } => EntryView::LeftOut {
            written,
            kind: *kind,
        },
        Entry::NotFound { written } => EntryView::NotFound { written },
    }
}

/// A playlist with its entries in order, each a track (with whether it is
/// on the watch), left out or not found (spec PV1).
async fn playlist(State(state): State<Arc<AppState>>, Query(query): Query<IdQuery>) -> Response {
    let in_use = state.in_use();
    let library = in_use.scanner.library();
    let Some(playlist) = library.playlist(&query.id) else {
        return not_found("playlist", &query.id);
    };
    let matches = playlist_matches(
        &library,
        &files_seen(&state.keeper.seen()),
        &in_use.store.kept(),
    );
    Json(serde_json::json!({
        "id": playlist.id,
        "name": playlist.name,
        "readable": playlist.readable,
        "entries": playlist
            .entries
            .iter()
            .map(|e| entry_view(e, &matches))
            .collect::<Vec<_>>(),
    }))
    .into_response()
}

/// Scans the library again (also the Retry for an unreachable folder). The
/// scan runs in the background; `/api/status` follows it.
async fn rescan(State(state): State<Arc<AppState>>) -> StatusCode {
    let in_use = state.in_use();
    in_use.scanner.rescan();
    StatusCode::ACCEPTED
}

/// The audio files on the watch as last seen; none when no watch is plugged
/// in.
fn files_seen(seen: &Seen) -> Arc<Vec<WatchFile>> {
    match seen {
        Seen::PluggedIn(on_watch) => on_watch.files.clone(),
        _ => Arc::new(Vec::new()),
    }
}

/// The playlists on the watch as last seen; none when no watch is plugged
/// in.
fn lists_seen(seen: &Seen) -> Arc<Vec<WatchPlaylist>> {
    match seen {
        Seen::PluggedIn(on_watch) => on_watch.playlists.clone(),
        _ => Arc::new(Vec::new()),
    }
}

/// The audio files on the watch by kind, as the watch was last seen, each
/// with whether it matches a file in the library, and the playlists on the
/// watch, each with whether this program wrote it (spec PV3). Empty lists when no watch
/// is plugged in; `state` says which.
async fn watch_files(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    let in_use = state.in_use();
    let seen = state.keeper.seen();
    let watch_state = watch_status(&seen, state.keeper.is_simulated())["state"].clone();
    let files = files_seen(&seen);
    let kept = in_use.store.kept();
    // A track copied for a playlist from outside the music folders is in
    // the library too.
    let matches = playlist_matches(&in_use.scanner.library(), &files, &kept);
    let of_kind = |kind: Kind| {
        files
            .iter()
            .filter(|f| f.kind == kind)
            .map(|f| {
                let mut file = serde_json::to_value(f).expect("serialisable");
                file["in_library"] = matches.in_library(&f.path).into();
                file
            })
            .collect::<Vec<_>>()
    };
    let unreadable_folders = match &seen {
        Seen::PluggedIn(on_watch) => on_watch.unreadable_folders.to_vec(),
        _ => Vec::new(),
    };
    let playlists: Vec<serde_json::Value> = lists_seen(&seen)
        .iter()
        .map(|list| {
            serde_json::json!({
                "path": list.path,
                "name": list.name,
                "tracks": list.content.tracks.len(),
                "readable": list.content.readable,
                "ours": kept.wrote_list(&list.path),
            })
        })
        .collect();
    Json(serde_json::json!({
        "state": watch_state,
        "unreadable_folders": unreadable_folders,
        "playlists": playlists,
        "music": of_kind(Kind::Music),
        "podcast": of_kind(Kind::Podcast),
        "audiobook": of_kind(Kind::Audiobook),
    }))
}

/// Looks for the watch again now (the Retry). With a watch plugged in, reads
/// its files again. `/api/status` follows.
async fn watch_retry(State(state): State<Arc<AppState>>) -> StatusCode {
    state.keeper.retry();
    StatusCode::ACCEPTED
}

/// Wakes a watch that is plugged in but not offering its music storage.
/// Answers at once: the keeper wakes it and looks again; `/api/status`
/// follows.
async fn watch_wake(State(state): State<Arc<AppState>>) -> StatusCode {
    state.keeper.wake_the_watch();
    StatusCode::ACCEPTED
}

fn refused(status: StatusCode, message: String) -> Response {
    (status, Json(serde_json::json!({ "error": message }))).into_response()
}

/// Whether `id` can have a listening state; the refusal when not.
fn check_listened(library: &Library, id: &str) -> Result<(), Response> {
    match listing::item(library, id) {
        Item::Listened => Ok(()),
        Item::Music => Err(refused(
            StatusCode::BAD_REQUEST,
            format!("{id} is music, and music has no listening state."),
        )),
        Item::Show => Err(refused(
            StatusCode::BAD_REQUEST,
            format!("{id} is a show: its episodes have the listening state, not the show."),
        )),
        Item::BookFile => Err(refused(
            StatusCode::BAD_REQUEST,
            format!("{id} is a file of a book: the book has the listening state."),
        )),
        Item::Unknown => Err(refused(
            StatusCode::NOT_FOUND,
            format!("No episode or book with id {id} in the library."),
        )),
    }
}

/// The store could not keep the change.
fn not_kept(error: std::io::Error) -> Response {
    refused(
        StatusCode::INTERNAL_SERVER_ERROR,
        format!("Cannot keep the listening state: {error}"),
    )
}

#[derive(Deserialize)]
struct StepRequest {
    id: String,
}

/// Steps one episode or book to its next listening state: new, started,
/// finished, new.
async fn listening_step(
    State(state): State<Arc<AppState>>,
    Json(request): Json<StepRequest>,
) -> Response {
    let in_use = state.in_use();
    if let Err(refusal) = check_listened(&in_use.scanner.library(), &request.id) {
        return refusal;
    }
    let store = in_use.store.clone();
    let id = request.id.clone();
    // Keeping the state may write to a network share: off the async runtime.
    let stepped = tokio::task::spawn_blocking(move || store.step(&id))
        .await
        .expect("the store does not panic");
    match stepped {
        Ok(listening) => {
            Json(serde_json::json!({ "id": request.id, "listening": listening })).into_response()
        }
        Err(error) => not_kept(error),
    }
}

#[derive(Deserialize)]
struct SetRequest {
    ids: Vec<String>,
    listening: Listening,
}

/// Sets one listening state for every episode and book picked. Nothing
/// changes when one of the ids cannot have a listening state.
async fn listening_set(
    State(state): State<Arc<AppState>>,
    Json(request): Json<SetRequest>,
) -> Response {
    let in_use = state.in_use();
    let library = in_use.scanner.library();
    for id in &request.ids {
        if let Err(refusal) = check_listened(&library, id) {
            return refusal;
        }
    }
    let store = in_use.store.clone();
    let ids = request.ids.clone();
    let set = tokio::task::spawn_blocking(move || store.set(&ids, request.listening))
        .await
        .expect("the store does not panic");
    match set {
        Ok(()) => {
            let states: serde_json::Map<String, serde_json::Value> = request
                .ids
                .into_iter()
                .map(|id| {
                    (
                        id,
                        serde_json::to_value(request.listening).expect("serialisable"),
                    )
                })
                .collect();
            Json(serde_json::json!({ "listening": states })).into_response()
        }
        Err(error) => not_kept(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_a_mac_the_checks_for_no_watch_name_the_question_to_allow_the_accessory() {
        let on_a_mac = checks(true);

        assert_eq!(on_a_mac[..2], CHECKS, "the two checks come first");
        assert_eq!(on_a_mac.len(), 3, "{on_a_mac:?}");
        let third = on_a_mac[2];
        assert!(third.contains("asks to allow the accessory"), "{third}");
        assert!(third.contains("Allow"), "{third}");
        assert!(third.contains("twice"), "{third}");
        assert!(third.contains("unplug it and plug it in again"), "{third}");
    }

    #[test]
    fn elsewhere_the_checks_for_no_watch_are_the_two() {
        assert_eq!(checks(false), CHECKS.to_vec());
    }
}
