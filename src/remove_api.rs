//! The removal's HTTP API. The UI polls `GET /api/remove` for the removal
//! that runs (or ran last); one response draws the whole tray.
//!
//! - `POST /api/remove/plan` `{"ids": [...], "watch_paths": [...],
//!   "only_copies": false}`: what a removal would do (a `remove::Plan`,
//!   with its `key`). Never touches the watch: it plans against the watch
//!   as last seen.
//! - `POST /api/remove` the same picks and `"key"`: starts a removal of
//!   exactly what the plan with that key showed (spec RP4).
//! - `GET /api/remove`: the removal now (`"state": "idle"` before the
//!   first).
//! - `POST /api/remove/cancel`: stops after the file being removed.
//!
//! One job on the watch at a time (spec RP5): a removal is refused while a
//! copy runs or waits for the watch, and a copy while a removal runs;
//! `GET /api/status` says `"removing": true` while one runs. A break in the
//! connection ends a removal (spec RR5); it never goes on by itself.

use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;

use crate::api::AppState;
use crate::copy::{RunState, WatchNow};
use crate::remove::{self, ListAction, PlanError, Progress, Report, WATCH_CHANGED};
use crate::watch::keeper::Seen;

pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/remove/plan", post(plan))
        .route("/api/remove", get(current).post(start))
        .route("/api/remove/cancel", post(cancel))
}

/// The removal that runs, or ran last. One at a time.
#[derive(Default)]
pub(crate) struct Remover {
    current: Mutex<Current>,
}

#[derive(Default)]
struct Current {
    progress: Progress,
    /// From the start until the keeper has listed the watch's files again
    /// after the removal, so the listing shows what went once the removal
    /// shows as over (spec RR3).
    running: bool,
}

impl Remover {
    /// The removal as the UI shows it.
    fn report(&self) -> Report {
        let current = self.current.lock().unwrap();
        let mut report = current.progress.report();
        if current.running {
            report.state = RunState::Running;
        }
        report
    }

    /// Whether a removal runs: then a copy is refused (spec RP5).
    pub(crate) fn is_running(&self) -> bool {
        self.current.lock().unwrap().running
    }

    /// Stops the running removal at once, the way an unplug would.
    pub(crate) fn halt(&self) {
        let current = self.current.lock().unwrap();
        if current.running {
            current.progress.halt();
        }
    }
}

/// The line a copy is refused with while a removal runs (spec RP5).
pub(crate) const REMOVAL_RUNS: &str = "A removal is running. Copy is off until it ends.";

const NO_WATCH: &str = "Plug in the watch to remove.";
const NOT_OFFERING: &str =
    "The watch does not offer its music storage yet, so nothing can be removed.";
const COPY_RUNS: &str = "A copy is running. Remove is off until it ends.";

#[derive(Deserialize)]
struct Picks {
    #[serde(default)]
    ids: Vec<String>,
    #[serde(default)]
    watch_paths: Vec<String>,
    #[serde(default)]
    only_copies: bool,
}

impl Picks {
    fn picks(self) -> remove::Picks {
        remove::Picks {
            ids: self.ids,
            watch_paths: self.watch_paths,
            only_copies: self.only_copies,
        }
    }
}

#[derive(Deserialize)]
struct Start {
    #[serde(flatten)]
    picks: Picks,
    key: String,
}

fn refused(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(serde_json::json!({ "error": message.into() }))).into_response()
}

/// A removal that does not start: the page is told why, and so is the log.
fn removal_refused(state: &AppState, status: StatusCode, why: &str) -> Response {
    state.log.line(format!("gmm: removal refused: {why}"));
    refused(status, why)
}

/// The plan for `picks` against the library and the watch as last seen, or
/// why there is none.
fn plan_for(state: &AppState, picks: &remove::Picks) -> Result<remove::Plan, (StatusCode, String)> {
    let now = match state.keeper.seen() {
        Seen::PluggedIn(on_watch) => WatchNow {
            space: on_watch.space,
            files: on_watch.files.as_ref().clone(),
            playlists: on_watch.playlists.as_ref().clone(),
        },
        Seen::NotOffering { .. } => return Err((StatusCode::CONFLICT, NOT_OFFERING.to_string())),
        _ => return Err((StatusCode::CONFLICT, NO_WATCH.to_string())),
    };
    let in_use = state.in_use();
    remove::plan(&in_use.scanner.library(), picks, &now, &in_use.store.kept()).map_err(|e| {
        let status = match e {
            PlanError::Unknown(_) => StatusCode::NOT_FOUND,
            PlanError::NotRemovable(_) => StatusCode::BAD_REQUEST,
        };
        (status, e.to_string())
    })
}

/// What a removal of the picks would do. Never touches the watch.
async fn plan(State(state): State<Arc<AppState>>, Json(picks): Json<Picks>) -> Response {
    match plan_for(&state, &picks.picks()) {
        Ok(plan) => Json(plan).into_response(),
        Err((status, why)) => refused(status, why),
    }
}

/// The removal that runs now, or the last one.
async fn current(State(state): State<Arc<AppState>>) -> Json<Report> {
    Json(state.remover.report())
}

/// Starts a removal of the picks, unless a copy or a removal runs, there is
/// no watch, or the key no longer fits the watch as last seen. The removal
/// runs on the watch keeper's thread, which looks at the watch afresh and
/// checks the key again before it removes anything; the response is the
/// removal as it starts.
async fn start(State(state): State<Arc<AppState>>, Json(start): Json<Start>) -> Response {
    let _one_job = state.starting.lock().unwrap();
    let mut current = state.remover.current.lock().unwrap();
    if current.running {
        return removal_refused(
            &state,
            StatusCode::CONFLICT,
            "A removal is running. Wait for it to end, or cancel it.",
        );
    }
    if state.copier.is_running() {
        return removal_refused(&state, StatusCode::CONFLICT, COPY_RUNS);
    }
    let picks = start.picks.picks();
    if picks.ids.is_empty() && picks.watch_paths.is_empty() {
        return removal_refused(&state, StatusCode::BAD_REQUEST, "Nothing picked.");
    }
    let plan = match plan_for(&state, &picks) {
        Ok(plan) if plan.key == start.key => plan,
        Ok(_) => return removal_refused(&state, StatusCode::CONFLICT, WATCH_CHANGED),
        Err((status, why)) => return removal_refused(&state, status, &why),
    };
    let lists = plan
        .lists
        .iter()
        .filter(|l| matches!(l.action, ListAction::WriteAgain | ListAction::TakeOff))
        .count();
    state.log.line(format!(
        "gmm: removal started: {} file(s), {lists} list(s)",
        plan.files
    ));
    let progress = Progress::waiting(&plan);
    *current = Current {
        progress: progress.clone(),
        running: true,
    };
    drop(current);
    let in_use = state.in_use();
    let removal = OneRemoval {
        library: in_use.scanner.library(),
        store: in_use.store.clone(),
        picks,
        key: start.key,
        progress: progress.clone(),
    };
    run(state.clone(), removal);
    (StatusCode::ACCEPTED, Json(progress.report())).into_response()
}

struct OneRemoval {
    library: Arc<crate::library::Library>,
    /// The copy record of the library the removal started in.
    store: Arc<crate::store::Store>,
    picks: remove::Picks,
    key: String,
    progress: Progress,
}

/// Runs `removal` on the watch keeper's thread. It ends there too, once the
/// keeper has listed the watch again (and, after a break of a moment, taken
/// it again): a removal never goes on after a break (spec RR5).
fn run(state: Arc<AppState>, removal: OneRemoval) {
    let keeper_state = state.clone();
    keeper_state.keeper.run_job(Box::new(move |session| {
        match session {
            Ok(session) => {
                remove::run(
                    &removal.library,
                    &removal.picks,
                    &removal.key,
                    session,
                    &removal.store,
                    state.tools.list_check,
                    &removal.progress,
                );
            }
            Err(error) => removal.progress.refuse(error.to_string()),
        }
        Box::new(move || finish(&state, &removal.progress))
    }));
}

/// Ends the removal: the log gets its result, and the page sees it as over.
fn finish(state: &AppState, progress: &Progress) {
    let report = progress.report();
    if report.state == RunState::Refused {
        state
            .log
            .line(format!("gmm: removal refused: {}", report.line));
    } else {
        state
            .log
            .line(format!("gmm: removal ended: {}", report.line));
    }
    state.remover.current.lock().unwrap().running = false;
}

/// Stops the running removal after the file it is on (spec RR8).
async fn cancel(State(state): State<Arc<AppState>>) -> Response {
    {
        let current = state.remover.current.lock().unwrap();
        if !current.running {
            return refused(StatusCode::CONFLICT, "No removal is running.");
        }
        current.progress.cancel();
    }
    (StatusCode::ACCEPTED, Json(state.remover.report())).into_response()
}
