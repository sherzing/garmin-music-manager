//! Choosing the library folders on the page (spec WS1 to WS8). Only the
//! desktop app offers it: the terminal version keeps its folders in the
//! config file the user edits.
//!
//! - `GET /api/folders`: the folders as written in the config file,
//!   whether the change is offered, whether setup is needed, whether it
//!   can be done now, and whether there is a folder dialog.
//! - `POST /api/folders` with the four lists: checks the folders, writes
//!   the config file and puts the new library in place, without a restart
//!   and without touching the watch. Answers as `GET` does.
//! - `POST /api/folders/choose` `{"start": "~/Music"}`: opens the system's
//!   folder dialog, answers `{"chosen": "/path"}` or `{"chosen": null}`.
//!
//! The terminal version answers `GET` with `offered: false` and refuses
//! both `POST`s, naming the config file to edit (spec WS8).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::api::AppState;
use crate::config::{Config, LibraryConfig};
use crate::config_writer::{Folders, Written, write_folders};
use crate::desktop::ChooseFolder;

/// Whether this program lets the page change the folders.
pub(crate) enum Offer {
    /// The terminal version: the config file is edited by hand.
    No,
    /// The desktop app, with the system's folder dialog when there is one.
    Yes { choose: Option<ChooseFolder> },
}

pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/folders", get(current).post(change))
        .route("/api/folders/choose", post(choose))
}

fn refused(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(serde_json::json!({ "error": message.into() }))).into_response()
}

/// The refusal of the terminal version, when this is it.
fn offered(state: &AppState) -> Result<(), Response> {
    match state.offer {
        Offer::No => Err(refused(
            StatusCode::FORBIDDEN,
            not_offered(&state.in_use().config.path),
        )),
        Offer::Yes { .. } => Ok(()),
    }
}

/// Changes the library folders: checks them, writes the config file, puts
/// the scanner and the copy record for the new folders in place and
/// starts the scan. The watch is not touched. Answers with the folders
/// as `GET` does.
async fn change(
    State(state): State<Arc<AppState>>,
    wanted: Result<Json<Folders>, JsonRejection>,
) -> Response {
    if let Err(refusal) = offered(&state) {
        return refusal;
    }
    let wanted = match wanted {
        Ok(Json(wanted)) => wanted,
        Err(rejection) => return refused(StatusCode::BAD_REQUEST, rejection.body_text()),
    };
    // The folders may be on a slow share, and the config file is written:
    // off the async worker threads.
    tokio::task::spawn_blocking(move || change_now(&state, wanted))
        .await
        .expect("a change of folders does not panic")
}

fn change_now(state: &AppState, wanted: Folders) -> Response {
    if no_folder(&wanted) {
        return refused(StatusCode::BAD_REQUEST, "Name at least one folder.");
    }
    let home = state.places.home.as_deref();
    let problems: Vec<Problem> = keys(&wanted)
        .into_iter()
        .flat_map(|(kind, list)| {
            list.iter().filter_map(move |path| {
                check(path, home).err().map(|reason| Problem {
                    kind,
                    path: path.clone(),
                    reason,
                })
            })
        })
        .collect();
    if !problems.is_empty() {
        let error = problems
            .iter()
            .map(|p| format!("{} {}.", p.path, p.reason))
            .collect::<Vec<_>>()
            .join(" ");
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": error, "refused": problems })),
        )
            .into_response();
    }
    // Only one job takes the watch, and the folders do not change under
    // one: a copy or a removal that starts now waits for this.
    let _one_job = state.starting.lock().unwrap();
    if let Some(why) = not_now(state) {
        return refused(StatusCode::CONFLICT, why);
    }
    let in_use = state.in_use();
    let path = in_use.config.path.clone();
    let written = match write_folders(&path, &wanted) {
        Ok(written) => written,
        Err(error) => {
            return refused(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("{error}. The folders stay as they were."),
            );
        }
    };
    if written == Written::Unchanged && as_written(&in_use.config.written) == wanted {
        in_use.scanner.rescan();
    } else {
        let config = match Config::load(&path, home) {
            Ok(config) => config,
            Err(error) => {
                return refused(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("{error}. The folders stay as they were."),
                );
            }
        };
        state.log.line(format!(
            "gmm: the library folders changed in {}",
            path.display()
        ));
        state.in_use.set(crate::in_use(config, &state.places));
    }
    Json(now(state)).into_response()
}

/// A folder that is refused, and why.
#[derive(Serialize)]
struct Problem {
    kind: &'static str,
    path: String,
    reason: String,
}

/// The four lists with their names in the API.
fn keys(folders: &Folders) -> [(&'static str, &Vec<String>); 4] {
    [
        ("music", &folders.music),
        ("podcasts", &folders.podcasts),
        ("audiobooks", &folders.audiobooks),
        ("playlists", &folders.playlists),
    ]
}

/// Whether the folder written as `written` can be a library folder: a full
/// path (or one from the home folder, `~/`) to a folder that exists and
/// can be read. A folder with `*` in a name is checked up to there.
fn check(written: &str, home: Option<&Path>) -> Result<(), String> {
    let path = match written.strip_prefix("~/") {
        Some(rest) => match home {
            Some(home) => home.join(rest),
            None => return Err("starts with ~/, but the home folder is not known".to_string()),
        },
        None if Path::new(written).is_absolute() => PathBuf::from(written),
        None => return Err("is not a full path: start it with / or ~/".to_string()),
    };
    let fixed = fixed_part(&path);
    let meta = match std::fs::metadata(&fixed) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err("does not exist".to_string());
        }
        Err(e) => return Err(format!("cannot be read ({e})")),
    };
    if !meta.is_dir() {
        return Err("is not a folder".to_string());
    }
    std::fs::read_dir(&fixed)
        .map(|_| ())
        .map_err(|e| format!("cannot be read ({e})"))
}

/// The part of `folder` above its first name with a `*`.
fn fixed_part(folder: &Path) -> PathBuf {
    folder
        .components()
        .take_while(|c| !c.as_os_str().to_string_lossy().contains('*'))
        .collect()
}

/// Why the folders cannot change now, when a copy or a removal runs.
fn not_now(state: &AppState) -> Option<String> {
    if state.copier.is_running() {
        Some(COPY_RUNS.to_string())
    } else if state.remover.is_running() {
        Some(REMOVAL_RUNS.to_string())
    } else {
        None
    }
}

const COPY_RUNS: &str = "A copy is running. The folders can be changed once it ends.";
const REMOVAL_RUNS: &str = "A removal is running. The folders can be changed once it ends.";

/// Where the folder dialog opens.
#[derive(Deserialize, Default)]
#[serde(default)]
struct ChooseRequest {
    /// A folder as the page has it (`~/Music`, `/srv/music`); the home
    /// folder when it is not given or not a folder.
    start: Option<String>,
}

/// Opens the system's folder dialog and answers with the folder chosen,
/// `{"chosen": null}` when the dialog was closed without one.
async fn choose(
    State(state): State<Arc<AppState>>,
    request: Option<Json<ChooseRequest>>,
) -> Response {
    if let Err(refusal) = offered(&state) {
        return refusal;
    }
    let Offer::Yes {
        choose: Some(dialog),
    } = &state.offer
    else {
        return refused(StatusCode::NOT_IMPLEMENTED, NO_DIALOG);
    };
    let dialog = dialog.clone();
    let start = request.unwrap_or_default().0.start;
    let home = state.places.home.clone();
    // The dialog blocks until the user is done: on a thread of its own.
    let chosen = tokio::task::spawn_blocking(move || {
        let start = start_folder(start.as_deref(), home.as_deref());
        dialog(&start)
    })
    .await
    .expect("the folder dialog does not panic");
    Json(serde_json::json!({ "chosen": chosen })).into_response()
}

const NO_DIALOG: &str = "There is no folder dialog here. Type the path instead.";

/// The folder the dialog opens on: `start` when it names a folder, else
/// the home folder, else the top of the file system.
fn start_folder(start: Option<&str>, home: Option<&Path>) -> PathBuf {
    let start = start.and_then(|start| match start.strip_prefix("~/") {
        Some(rest) => home.map(|home| home.join(rest)),
        None if start == "~" => home.map(Path::to_path_buf),
        None => Some(PathBuf::from(start)).filter(|p| p.is_absolute()),
    });
    start
        .filter(|folder| folder.is_dir())
        .or_else(|| home.map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// The folders as the page shows them.
#[derive(Serialize)]
struct Now {
    /// Whether this program lets the page change the folders.
    offered: bool,
    /// No config file, or one that names no folder.
    needs_setup: bool,
    config_file: String,
    #[serde(flatten)]
    folders: Folders,
    /// `~/Music` when that folder exists.
    suggested_music: Option<String>,
    /// Whether "Choose" can open the system's folder dialog.
    can_choose: bool,
    /// Why the folders cannot be changed now (a copy or a removal runs).
    not_now: Option<String>,
    /// In the terminal version: where to change the folders instead.
    note: Option<String>,
}

/// The line the terminal version answers a change of folders with.
fn not_offered(config_file: &Path) -> String {
    format!(
        "This version does not change the folders. Edit [library] in {}, then start it again.",
        config_file.display()
    )
}

/// The folders as written in the config file.
fn as_written(library: &LibraryConfig) -> Folders {
    let strings = |list: &[std::path::PathBuf]| {
        list.iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect()
    };
    Folders {
        music: strings(&library.music),
        podcasts: strings(&library.podcasts),
        audiobooks: strings(&library.audiobooks),
        playlists: strings(&library.playlists),
    }
}

fn no_folder(folders: &Folders) -> bool {
    folders.music.is_empty()
        && folders.podcasts.is_empty()
        && folders.audiobooks.is_empty()
        && folders.playlists.is_empty()
}

/// `~/Music` when the home folder has a folder `Music`.
fn suggested_music(home: Option<&Path>) -> Option<String> {
    home.filter(|home| home.join("Music").is_dir())
        .map(|_| "~/Music".to_string())
}

async fn current(State(state): State<Arc<AppState>>) -> Json<Now> {
    Json(now(&state))
}

fn now(state: &AppState) -> Now {
    let in_use = state.in_use();
    let config = &in_use.config;
    let folders = as_written(&config.written);
    Now {
        offered: matches!(state.offer, Offer::Yes { .. }),
        needs_setup: !config.found || no_folder(&folders),
        config_file: config.path.to_string_lossy().into_owned(),
        folders,
        suggested_music: suggested_music(state.places.home.as_deref()),
        can_choose: matches!(state.offer, Offer::Yes { choose: Some(_) }),
        not_now: not_now(state),
        note: matches!(state.offer, Offer::No).then(|| not_offered(&config.path)),
    }
}
