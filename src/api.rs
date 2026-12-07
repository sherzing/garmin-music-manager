//! The HTTP API the UI talks to. Handlers never touch the file system: the
//! library comes from the scanner's last scan.

use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::config::LoadedConfig;
use crate::library::{AudioFile, Kind, Library, Unit};
use crate::scanner::Scanner;

/// The placeholder page, embedded in the program.
const UI_PAGE: &str = include_str!("../ui/index.html");

pub(crate) struct AppState {
    pub config: LoadedConfig,
    pub scanner: Scanner,
}

pub(crate) fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/", get(|| async { Html(UI_PAGE) }))
        .route("/api/status", get(status))
        .route("/api/library", get(library_units))
        .route("/api/library/album", get(album))
        .route("/api/library/rescan", post(rescan))
        .with_state(state)
}

#[derive(Serialize)]
struct Status {
    version: &'static str,
    config: ConfigStatus,
    library: LibraryStatus,
    scan: ScanStatus,
    watch: &'static str,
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
    let library = state.scanner.library();
    let progress = state.scanner.progress();
    Json(Status {
        version: env!("CARGO_PKG_VERSION"),
        config: ConfigStatus {
            path: state.config.path.clone(),
            found: state.config.found,
            note: state.config.note(),
        },
        library: LibraryStatus {
            music: folders(&library, Kind::Music),
            podcasts: folders(&library, Kind::Podcast),
            audiobooks: folders(&library, Kind::Audiobook),
        },
        scan: ScanStatus {
            running: progress.running,
            scans_finished: progress.scans_finished,
            folders: progress.scan.folders,
            folders_done: progress.scan.folders_done,
            files_found: progress.scan.files_found,
            files_read: progress.scan.files_read,
        },
        watch: "none",
    })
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
    },
    Show {
        id: &'a str,
        kind: Kind,
        name: &'a str,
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
}

fn episode_view(file: &AudioFile) -> EpisodeView<'_> {
    EpisodeView {
        id: &file.id,
        title: &file.title,
        modified: file.modified,
        size: file.size,
        format: &file.format,
        needs_converting: file.needs_converting,
    }
}

fn unit_view(unit: &Unit) -> UnitView<'_> {
    let size = |files: &[AudioFile]| files.iter().map(|f| f.size).sum();
    let converting = |files: &[AudioFile]| files.iter().any(|f| f.needs_converting);
    match unit {
        Unit::Album(album) => UnitView::Album {
            id: &album.id,
            kind: unit.kind(),
            name: &album.name,
            artist: album.artist.as_deref(),
            artists_mixed: album.artists_mixed,
            tracks: album.tracks.len(),
            size: size(&album.tracks),
            needs_converting: converting(&album.tracks),
        },
        Unit::Track(track) => UnitView::Track {
            id: &track.id,
            kind: unit.kind(),
            title: &track.title,
            artist: track.tags.artist.as_deref(),
            album: track.tags.album.as_deref(),
            size: track.size,
            format: &track.format,
            needs_converting: track.needs_converting,
        },
        Unit::Show(show) => UnitView::Show {
            id: &show.id,
            kind: unit.kind(),
            name: &show.name,
            episodes: show.episodes.iter().map(episode_view).collect(),
        },
        Unit::Book(book) => UnitView::Book {
            id: &book.id,
            kind: unit.kind(),
            title: &book.title,
            author: book.author.as_deref(),
            authors_mixed: book.authors_mixed,
            files: book.files.len(),
            size: size(&book.files),
            needs_converting: converting(&book.files),
        },
    }
}

#[derive(Deserialize)]
struct ListQuery {
    /// Search words; empty lists everything.
    #[serde(default)]
    q: String,
}

/// The pick units, or those that match the search. An album that matches
/// through some of its tracks lists them under `matching_tracks`; a show that
/// matches through some episodes lists only those.
async fn library_units(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ListQuery>,
) -> Json<serde_json::Value> {
    let library = state.scanner.library();
    let mut units = Vec::new();
    for hit in library.search(&query.q) {
        let mut view = serde_json::to_value(unit_view(hit.unit)).expect("serialisable");
        if let Some(matching) = hit.matching {
            match hit.unit {
                Unit::Album(_) => {
                    view["matching_tracks"] = serde_json::to_value(
                        matching.into_iter().map(track_view).collect::<Vec<_>>(),
                    )
                    .expect("serialisable");
                }
                Unit::Show(_) => {
                    view["episodes"] = serde_json::to_value(
                        matching.into_iter().map(episode_view).collect::<Vec<_>>(),
                    )
                    .expect("serialisable");
                }
                Unit::Track(_) | Unit::Book(_) => {}
            }
        }
        units.push(view);
    }
    Json(serde_json::json!({ "units": units }))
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
}

fn track_view(file: &AudioFile) -> TrackView<'_> {
    TrackView {
        id: &file.id,
        title: &file.title,
        artist: file.tags.artist.as_deref(),
        number: file.tags.number,
        disc: file.tags.disc,
        size: file.size,
        format: &file.format,
        needs_converting: file.needs_converting,
    }
}

fn not_found(what: &str, id: &str) -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(serde_json::json!({ "error": format!("No {what} with id {id} in the library.") })),
    )
        .into_response()
}

/// An album with its tracks, each with its own id so one track can be picked.
async fn album(State(state): State<Arc<AppState>>, Query(query): Query<IdQuery>) -> Response {
    let library = state.scanner.library();
    let Some(Unit::Album(album)) = library.unit(&query.id) else {
        return not_found("album", &query.id);
    };
    Json(serde_json::json!({
        "id": album.id,
        "name": album.name,
        "artist": album.artist,
        "artists_mixed": album.artists_mixed,
        "tracks": album.tracks.iter().map(track_view).collect::<Vec<_>>(),
    }))
    .into_response()
}

/// Scans the library again (also the Retry for an unreachable folder). The
/// scan runs in the background; `/api/status` follows it.
async fn rescan(State(state): State<Arc<AppState>>) -> StatusCode {
    state.scanner.rescan();
    StatusCode::ACCEPTED
}
