//! The HTTP API the UI talks to.

use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::State;
use axum::response::Html;
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;

use crate::config::LoadedConfig;
use crate::library;

/// The placeholder page, embedded in the program.
const UI_PAGE: &str = include_str!("../ui/index.html");

pub(crate) struct AppState {
    pub config: LoadedConfig,
}

pub(crate) fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/", get(|| async { Html(UI_PAGE) }))
        .route("/api/status", get(status))
        .with_state(state)
}

#[derive(Serialize)]
struct Status {
    version: &'static str,
    config: ConfigStatus,
    library: LibraryStatus,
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
    reachable: bool,
}

fn folders(paths: &[PathBuf]) -> Vec<FolderStatus> {
    paths
        .iter()
        .map(|path| FolderStatus {
            path: path.clone(),
            reachable: library::folder_reachable(path),
        })
        .collect()
}

async fn status(State(state): State<Arc<AppState>>) -> Json<Status> {
    let library = &state.config.config.library;
    Json(Status {
        version: env!("CARGO_PKG_VERSION"),
        config: ConfigStatus {
            path: state.config.path.clone(),
            found: state.config.found,
            note: state.config.note(),
        },
        library: LibraryStatus {
            music: folders(&library.music),
            podcasts: folders(&library.podcasts),
            audiobooks: folders(&library.audiobooks),
        },
        watch: "none",
    })
}
