//! The copy's HTTP API. The UI polls `GET /api/copy` for the copy that runs
//! (or ran last); one response draws the whole copy tray.
//!
//! - `POST /api/copy/plan` `{"ids": [...]}`: what a copy would do.
//! - `POST /api/copy` `{"ids": [...]}`: starts a copy.
//! - `GET /api/copy`: the copy now.
//! - `POST /api/copy/cancel`: stops after the file being copied.
//! - `POST /api/copy/retry`: copies the failed picks of the last copy again.
//!
//! The ids may name playlists (`playlist:...`): the plan and the copy then
//! carry `playlists`, one entry per picked playlist, beside `items`.

use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;

use crate::api::AppState;
use crate::copy::{self, Progress, Report, RunState, WatchNow};
use crate::watch::keeper::Seen;

pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/copy/plan", post(plan))
        .route("/api/copy", get(current).post(start))
        .route("/api/copy/cancel", post(cancel))
        .route("/api/copy/retry", post(retry))
}

/// The copy that runs, or ran last. One at a time.
#[derive(Default)]
pub(crate) struct Copier {
    current: Arc<Mutex<Current>>,
}

#[derive(Default)]
struct Current {
    progress: Progress,
    /// From the start until the keeper has listed the watch's files again
    /// after the copy, so the listing shows what was copied once the copy
    /// shows as over.
    running: bool,
}

impl Copier {
    /// The copy as the UI shows it.
    fn report(&self) -> Report {
        let current = self.current.lock().unwrap();
        let mut report = current.progress.report();
        if current.running {
            report.state = RunState::Running;
        }
        report
    }
}

#[derive(Deserialize)]
struct Picks {
    ids: Vec<String>,
}

fn refused(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(serde_json::json!({ "error": message.into() }))).into_response()
}

const NO_WATCH: &str = "Plug in the watch to copy.";

/// The watch as the keeper last saw it, when it is plugged in.
fn watch_now(seen: &Seen) -> Option<WatchNow> {
    match seen {
        Seen::PluggedIn(on_watch) => Some(WatchNow {
            space: on_watch.space,
            files: on_watch.files.as_ref().clone(),
            playlists: on_watch.playlists.as_ref().clone(),
        }),
        _ => None,
    }
}

/// The plan for `ids` against the library and the watch as last seen.
fn plan_for(state: &AppState, ids: &[String]) -> Result<copy::Plan, Response> {
    let Some(now) = watch_now(&state.keeper.seen()) else {
        return Err(refused(StatusCode::CONFLICT, NO_WATCH));
    };
    let library = state.scanner.library();
    copy::plan(&library, ids, &now, &state.store.kept(), &state.tools)
        .map_err(|e| refused(StatusCode::NOT_FOUND, e.to_string()))
}

/// What a copy of the picks would do. Never touches the watch: it plans
/// against the watch as last seen.
async fn plan(State(state): State<Arc<AppState>>, Json(picks): Json<Picks>) -> Response {
    match plan_for(&state, &picks.ids) {
        Ok(plan) => Json(plan).into_response(),
        Err(refusal) => refusal,
    }
}

/// The copy that runs now, or the last one (`"state": "idle"` before the
/// first).
async fn current(State(state): State<Arc<AppState>>) -> Json<Report> {
    Json(state.copier.report())
}

/// Starts a copy of the picks, unless one runs already, there is no watch,
/// or the picks do not fit. The copy runs on the watch keeper's thread; the
/// response is the copy as it starts.
async fn start(State(state): State<Arc<AppState>>, Json(picks): Json<Picks>) -> Response {
    start_copy(&state, picks.ids)
}

fn start_copy(state: &AppState, ids: Vec<String>) -> Response {
    let mut current = state.copier.current.lock().unwrap();
    if current.running {
        return refused(
            StatusCode::CONFLICT,
            "A copy is running. Wait for it to end, or cancel it.",
        );
    }
    if ids.is_empty() {
        return refused(StatusCode::BAD_REQUEST, "Nothing picked.");
    }
    let plan = match plan_for(state, &ids) {
        Ok(plan) => plan,
        Err(refusal) => return refusal,
    };
    if !plan.fits {
        return (
            StatusCode::CONFLICT,
            Json(serde_json::json!({ "error": plan.message, "plan": plan })),
        )
            .into_response();
    }
    let progress = Progress::waiting(&plan);
    *current = Current {
        progress: progress.clone(),
        running: true,
    };
    drop(current);
    let library = state.scanner.library();
    let store = state.store.clone();
    let tools = state.tools.clone();
    let shared = state.copier.current.clone();
    let job_progress = progress.clone();
    state.keeper.run_job(Box::new(move |session| {
        match session {
            Ok(session) => {
                copy::run(&library, &ids, session, &store, &tools, &job_progress);
            }
            Err(error) => job_progress.refuse(error.to_string()),
        }
        Box::new(move || shared.lock().unwrap().running = false)
    }));
    (StatusCode::ACCEPTED, Json(progress.report())).into_response()
}

/// Stops the running copy after the file it is on.
async fn cancel(State(state): State<Arc<AppState>>) -> Response {
    {
        let current = state.copier.current.lock().unwrap();
        if !current.running {
            return refused(StatusCode::CONFLICT, "No copy is running.");
        }
        current.progress.cancel();
    }
    (StatusCode::ACCEPTED, Json(state.copier.report())).into_response()
}

/// Copies the picks that failed in the last copy again. What was copied
/// then is on the watch and is skipped.
async fn retry(State(state): State<Arc<AppState>>) -> Response {
    let failed = state.copier.report().failed_ids();
    if failed.is_empty() {
        return refused(StatusCode::CONFLICT, "Nothing to retry: no pick failed.");
    }
    start_copy(&state, failed)
}
