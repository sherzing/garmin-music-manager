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

    /// Whether a copy runs, or waits for the watch to come back: then a
    /// removal is refused (spec RP5).
    pub(crate) fn is_running(&self) -> bool {
        self.current.lock().unwrap().running
    }

    /// Stops the running copy at once, the way an unplug would.
    pub(crate) fn halt(&self) {
        let current = self.current.lock().unwrap();
        if current.running {
            current.progress.halt();
        }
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

/// The plan for `ids` against the library and the watch as last seen, or
/// why there is none.
fn plan_for(state: &AppState, ids: &[String]) -> Result<copy::Plan, (StatusCode, String)> {
    let Some(now) = watch_now(&state.keeper.seen()) else {
        return Err((StatusCode::CONFLICT, NO_WATCH.to_string()));
    };
    let in_use = state.in_use();
    copy::plan(
        &in_use.scanner.library(),
        ids,
        &now,
        &in_use.store.kept(),
        &state.tools,
    )
    .map_err(|e| (StatusCode::NOT_FOUND, e.to_string()))
}

/// What a copy of the picks would do. Never touches the watch: it plans
/// against the watch as last seen.
async fn plan(State(state): State<Arc<AppState>>, Json(picks): Json<Picks>) -> Response {
    match plan_for(&state, &picks.ids) {
        Ok(plan) => Json(plan).into_response(),
        Err((status, why)) => refused(status, why),
    }
}

/// A copy that does not start: the page is told why, and so is the log.
fn copy_refused(state: &AppState, status: StatusCode, why: &str) -> Response {
    state.log.line(format!("gmm: copy refused: {why}"));
    refused(status, why)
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

fn start_copy(state: &Arc<AppState>, ids: Vec<String>) -> Response {
    let _one_job = state.starting.lock().unwrap();
    let mut current = state.copier.current.lock().unwrap();
    if current.running {
        return copy_refused(
            state,
            StatusCode::CONFLICT,
            "A copy is running. Wait for it to end, or cancel it.",
        );
    }
    if state.remover.is_running() {
        return copy_refused(state, StatusCode::CONFLICT, crate::remove_api::REMOVAL_RUNS);
    }
    if ids.is_empty() {
        return copy_refused(state, StatusCode::BAD_REQUEST, "Nothing picked.");
    }
    let plan = match plan_for(state, &ids) {
        Ok(plan) => plan,
        Err((status, why)) => return copy_refused(state, status, &why),
    };
    if !plan.fits {
        state
            .log
            .line(format!("gmm: copy refused: {}", plan.message));
        return (
            StatusCode::CONFLICT,
            Json(serde_json::json!({ "error": plan.message, "plan": plan })),
        )
            .into_response();
    }
    state.log.line(format!(
        "gmm: copy started: {} item(s), {} file(s), {} list(s)",
        plan.items.len(),
        plan.files,
        plan.lists
    ));
    let progress = Progress::waiting(&plan);
    *current = Current {
        progress: progress.clone(),
        running: true,
    };
    drop(current);
    let in_use = state.in_use();
    let copy = Arc::new(OneCopy {
        library: in_use.scanner.library(),
        store: in_use.store.clone(),
        ids,
        progress: progress.clone(),
        plan: Mutex::new(None),
    });
    run_part(state.clone(), copy);
    (StatusCode::ACCEPTED, Json(progress.report())).into_response()
}

/// How often the copy goes on by itself after the connection broke.
const GOES_ON: usize = 3;

/// One copy, through all its parts: a break in the connection ends a part,
/// and the copy goes on with the next once the watch is back (D-81).
struct OneCopy {
    library: Arc<crate::library::Library>,
    /// The copy record of the library the copy started in.
    store: Arc<crate::store::Store>,
    ids: Vec<String>,
    progress: Progress,
    /// Made by the first part, against the watch as it was then.
    plan: Mutex<Option<copy::Plan>>,
}

/// Runs the next part of `copy` on the watch keeper's thread. What happens
/// after it runs there too, once the keeper has looked at the watch again
/// (and taken it again after a break of a moment).
fn run_part(state: Arc<AppState>, copy: Arc<OneCopy>) {
    let keeper_state = state.clone();
    keeper_state.keeper.run_job(Box::new(move |session| {
        let end = {
            let mut plan = copy.plan.lock().unwrap();
            match session {
                Ok(session) => {
                    if plan.is_none() {
                        *plan = copy::begin(
                            &copy.library,
                            &copy.ids,
                            session,
                            &copy.store,
                            &state.tools,
                            &copy.progress,
                        );
                    }
                    match plan.as_ref() {
                        Some(plan) => {
                            copy::go_on(plan, session, &copy.store, &state.tools, &copy.progress)
                        }
                        None => copy::PartEnd::Over,
                    }
                }
                Err(error) if plan.is_some() && copy::is_cut(&error) => copy::PartEnd::Cut(error),
                Err(error) if plan.is_some() => {
                    copy::stop_cut(&copy.progress, &error);
                    copy::PartEnd::Over
                }
                Err(error) => {
                    copy.progress.refuse(error.to_string());
                    copy::PartEnd::Over
                }
            }
        };
        Box::new(move || after_part(state, copy, end))
    }));
}

/// After a part: the copy is over, or it waits for the watch (on a thread
/// of its own, so the keeper is free to take the watch again).
fn after_part(state: Arc<AppState>, copy: Arc<OneCopy>, end: copy::PartEnd) {
    let copy::PartEnd::Cut(error) = end else {
        return finish(&state, &copy);
    };
    let breaks = copy.progress.report().breaks;
    if breaks >= GOES_ON {
        copy::stop_cut(&copy.progress, &error);
        return finish(&state, &copy);
    }
    copy.progress.wait_for_watch();
    state.log.line(format!(
        "gmm: copy waiting: the connection to the watch broke ({} of {GOES_ON})",
        breaks + 1
    ));
    std::thread::Builder::new()
        .name("copy waiting for the watch".to_string())
        .spawn(move || wait_for_the_watch(state, copy, error))
        .expect("can start a thread");
}

/// Waits for the watch to be plugged in again, then goes on with the copy;
/// ends it when it is cancelled, or the watch is not back in time.
fn wait_for_the_watch(state: Arc<AppState>, copy: Arc<OneCopy>, error: crate::watch::WatchError) {
    let since = std::time::Instant::now();
    loop {
        if copy.progress.is_cancelled() {
            copy::cancel_waiting(&copy.progress);
            return finish(&state, &copy);
        }
        if matches!(state.keeper.seen(), Seen::PluggedIn(_)) {
            let left = copy.progress.went_on();
            state
                .log
                .line(format!("gmm: copy went on: {left} file(s) left"));
            return run_part(state, copy);
        }
        if since.elapsed() >= state.resume_within {
            copy::stop_cut(&copy.progress, &error);
            return finish(&state, &copy);
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// Ends the copy: the log gets its result, and the page sees it as over.
fn finish(state: &AppState, copy: &OneCopy) {
    state.log.line(format!(
        "gmm: copy ended: {}",
        ended(&copy.progress.report())
    ));
    state.copier.current.lock().unwrap().running = false;
}

/// How a copy ended, for the log: the report's result line, and the
/// reason it gives when that is not the line itself.
fn ended(report: &Report) -> String {
    match &report.reason {
        Some(reason) if *reason != report.line => format!("{} {reason}", report.line),
        _ => report.line.clone(),
    }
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
    if state.remover.is_running() {
        return copy_refused(
            &state,
            StatusCode::CONFLICT,
            crate::remove_api::REMOVAL_RUNS,
        );
    }
    let failed = state.copier.report().failed_ids();
    if failed.is_empty() {
        return copy_refused(
            &state,
            StatusCode::CONFLICT,
            "Nothing to retry: no pick failed.",
        );
    }
    start_copy(&state, failed)
}
