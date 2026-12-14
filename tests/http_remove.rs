//! Tests at the HTTP API seam for the removal: plan, start, follow the
//! progress to the end, cancel, the way the page will drive them; and one
//! job on the watch at a time (spec RP5). The app runs over the filter
//! library (see `common::filter_library`) and a simulated watch, with a log
//! that collects its lines.

mod common;

use std::path::Path;

use common::{
    fast_watch_timing, filter_library, get_json, places, post_body, post_json, wait_for_scan,
    wait_for_watch,
};
use garmin_music_manager::watch::simulated::SimulatedWatch;
use garmin_music_manager::watch::{Watch, WatchTiming};
use garmin_music_manager::{App, Log};
use serde_json::{Value, json};

const ALBUM: &str = "music:Band/First Light";
const RAIN: &str = "music:rain.mp3";
const ALBUM_ON_WATCH: [&str; 2] = [
    "Music/Fixture Band/First Light/1.mp3",
    "Music/Fixture Band/First Light/2.mp3",
];
const RAIN_ON_WATCH: &str = "Music/Other Band/Second Wind/rain.mp3";
const CHANGED: &str = "The watch changed. Look again.";

/// A simulated watch of 10,000,000 bytes in `dir/watch`.
fn simulated_watch(dir: &Path) -> SimulatedWatch {
    SimulatedWatch::with_capacity(&dir.join("watch"), 10_000_000).unwrap()
}

/// The app over the filter library and `watch`, with `timing` and a log
/// that collects its lines.
fn start_logged(dir: &Path, watch: impl Watch, timing: WatchTiming) -> (App, Log) {
    let config = dir.join("config.toml");
    std::fs::write(&config, filter_library(dir)).unwrap();
    let log = Log::collecting();
    let app = App::with_log(&config, watch, places(dir), timing, log.clone()).unwrap();
    (app, log)
}

/// The app over the filter library and `watch`, scanned and holding the
/// watch, with the album and rain.mp3 copied to it.
async fn app_with_copies(dir: &Path, watch: SimulatedWatch, timing: WatchTiming) -> (App, Log) {
    let (app, log) = start_logged(dir, watch, timing);
    wait_for_scan(&app).await;
    wait_for_watch(&app, "plugged_in").await;
    let (code, body) = post_body(&app, "/api/copy", json!({ "ids": [ALBUM, RAIN] })).await;
    assert_eq!(code, 202, "{body}");
    let copied = wait_for("/api/copy", &app, |c| c["state"] != "running").await;
    assert_eq!(copied["line"], "2 of 2 copied.", "{copied}");
    (app, log)
}

/// Polls `uri` until `wanted` holds (10 s at most), and gives the body.
async fn wait_for(uri: &str, app: &App, wanted: impl Fn(&Value) -> bool) -> Value {
    let mut last = Value::Null;
    for _ in 0..1000 {
        let (_, body) = get_json(app, uri).await;
        if wanted(&body) {
            return body;
        }
        last = body;
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("not reached within 10 s; last: {last}");
}

/// Polls `GET /api/remove` until the removal is no longer running.
async fn wait_for_removal_end(app: &App) -> Value {
    wait_for("/api/remove", app, |r| r["state"] != "running").await
}

/// Plans the removal of `ids` and starts it with the plan's key; gives the
/// answer to the start.
async fn remove(app: &App, ids: &[&str]) -> (u16, Value) {
    let (code, plan) = post_body(app, "/api/remove/plan", json!({ "ids": ids })).await;
    assert_eq!(code, 200, "{plan}");
    let (code, started) = post_body(
        app,
        "/api/remove",
        json!({ "ids": ids, "key": plan["key"] }),
    )
    .await;
    (code.as_u16(), started)
}

/// The audio files under `dir/watch/Music`, by path from the top of the
/// watch, sorted.
fn music_on_watch(dir: &Path) -> Vec<String> {
    let top = dir.join("watch");
    let mut found = Vec::new();
    let mut folders = vec![top.join("Music")];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|e| e == "mp3") {
                let rel = path.strip_prefix(&top).unwrap();
                found.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    found.sort();
    found
}

/// The `on_watch` of the unit `id` in the library listing.
async fn on_watch(app: &App, id: &str) -> Value {
    let (_, body) = get_json(app, "/api/library").await;
    body["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["id"] == id)
        .unwrap_or_else(|| panic!("{id} not in {body}"))["on_watch"]
        .clone()
}

/// The paths `GET /api/watch/files` lists in `music`.
async fn listed_music(app: &App) -> Vec<String> {
    let (_, body) = get_json(app, "/api/watch/files").await;
    let mut paths: Vec<String> = body["music"]
        .as_array()
        .unwrap_or_else(|| panic!("no music in {body}"))
        .iter()
        .map(|f| f["path"].as_str().unwrap().to_string())
        .collect();
    paths.sort();
    paths
}

/// The collected lines that start with `start`.
fn lines_starting(log: &Log, start: &str) -> Vec<String> {
    log.lines()
        .into_iter()
        .filter(|l| l.starts_with(start))
        .collect()
}

#[tokio::test]
async fn before_the_first_removal_the_removal_is_idle() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _log) = start_logged(dir.path(), simulated_watch(dir.path()), fast_watch_timing());

    let (code, removal) = get_json(&app, "/api/remove").await;

    assert_eq!(code, 200);
    assert_eq!(removal["state"], "idle", "{removal}");
}

#[tokio::test]
async fn the_plan_names_what_would_go_and_removes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _log) =
        app_with_copies(dir.path(), simulated_watch(dir.path()), fast_watch_timing()).await;
    let (_, status) = get_json(&app, "/api/status").await;

    let (code, plan) = post_body(&app, "/api/remove/plan", json!({ "ids": [ALBUM] })).await;

    assert_eq!(code, 200, "{plan}");
    assert_eq!(plan["files"], 2);
    assert_eq!(plan["free"], status["watch"]["free"]);
    assert_eq!(plan["items"][0]["id"], ALBUM);
    assert_eq!(
        plan["items"][0]["files"][0]["watch_path"],
        ALBUM_ON_WATCH[0]
    );
    assert!(!plan["key"].as_str().unwrap().is_empty(), "{plan}");
    assert_eq!(music_on_watch(dir.path()).len(), 3);
}

/// Spec RR2, RR3.
#[tokio::test]
async fn a_removal_runs_to_the_end_and_the_rows_show_as_not_on_the_watch_when_it_is_over() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _log) =
        app_with_copies(dir.path(), simulated_watch(dir.path()), fast_watch_timing()).await;
    assert_eq!(on_watch(&app, ALBUM).await, "yes");

    let (code, started) = remove(&app, &[ALBUM]).await;
    let ended = wait_for_removal_end(&app).await;

    assert_eq!(code, 202, "{started}");
    assert_eq!(started["state"], "running");
    assert_eq!(started["items"][0]["id"], ALBUM);
    assert_eq!(ended["state"], "done", "{ended}");
    let line = ended["line"].as_str().unwrap();
    assert!(line.starts_with("2 of 2 removed. "), "{line}");
    assert!(line.ends_with(" free now."), "{line}");
    assert_eq!(ended["items"][0]["step"], "removed");
    assert_eq!(music_on_watch(dir.path()), [RAIN_ON_WATCH]);
    // Once the removal shows as over, the watch has been listed again.
    assert_eq!(on_watch(&app, ALBUM).await, "no");
    assert_eq!(on_watch(&app, RAIN).await, "yes");
    assert_eq!(listed_music(&app).await, [RAIN_ON_WATCH]);
}

/// Spec RR3.
#[tokio::test]
async fn removing_the_same_again_removes_nothing_and_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _log) =
        app_with_copies(dir.path(), simulated_watch(dir.path()), fast_watch_timing()).await;
    remove(&app, &[ALBUM]).await;
    wait_for_removal_end(&app).await;

    let (code, _) = remove(&app, &[ALBUM]).await;
    let again = wait_for_removal_end(&app).await;

    assert_eq!(code, 202);
    assert_eq!(again["state"], "done", "{again}");
    assert_eq!(
        again["line"],
        "Nothing removed: nothing picked is on the watch."
    );
    assert_eq!(music_on_watch(dir.path()), [RAIN_ON_WATCH]);
}

/// Spec RP4: against the watch as last seen.
#[tokio::test]
async fn a_key_that_no_longer_fits_removes_nothing_and_says_the_watch_changed() {
    let dir = tempfile::tempdir().unwrap();
    let (app, log) =
        app_with_copies(dir.path(), simulated_watch(dir.path()), fast_watch_timing()).await;
    let (_, plan) = post_body(&app, "/api/remove/plan", json!({ "ids": [ALBUM] })).await;

    // The plan the owner saw was of the album and rain.mp3.
    let (code, refused) = post_body(
        &app,
        "/api/remove",
        json!({ "ids": [ALBUM, RAIN], "key": plan["key"] }),
    )
    .await;

    assert_eq!(code, 409, "{refused}");
    assert_eq!(refused["error"], CHANGED);
    assert_eq!(music_on_watch(dir.path()).len(), 3);
    assert_eq!(
        lines_starting(&log, "gmm: removal "),
        [format!("gmm: removal refused: {CHANGED}")]
    );
}

/// Spec RP4: the removal looks at the watch afresh before it removes.
#[tokio::test]
async fn a_watch_that_changed_after_the_plan_gets_nothing_removed() {
    let dir = tempfile::tempdir().unwrap();
    let (app, log) =
        app_with_copies(dir.path(), simulated_watch(dir.path()), fast_watch_timing()).await;
    let (_, plan) = post_body(&app, "/api/remove/plan", json!({ "ids": [ALBUM] })).await;
    // Behind the app's back: the watch as last seen still has it.
    std::fs::remove_file(dir.path().join("watch").join(ALBUM_ON_WATCH[1])).unwrap();

    let (code, _) = post_body(
        &app,
        "/api/remove",
        json!({ "ids": [ALBUM], "key": plan["key"] }),
    )
    .await;
    let ended = wait_for_removal_end(&app).await;

    assert_eq!(code, 202);
    assert_eq!(ended["state"], "refused", "{ended}");
    assert_eq!(ended["line"], CHANGED);
    assert_eq!(
        music_on_watch(dir.path()),
        [ALBUM_ON_WATCH[0], RAIN_ON_WATCH]
    );
    assert_eq!(
        lines_starting(&log, "gmm: removal "),
        [
            "gmm: removal started: 2 file(s), 0 list(s)".to_string(),
            format!("gmm: removal refused: {CHANGED}"),
        ]
    );
}

/// Spec RM3.
#[tokio::test]
async fn a_pick_outside_the_music_folders_is_refused_as_a_whole_and_nothing_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let (app, log) =
        app_with_copies(dir.path(), simulated_watch(dir.path()), fast_watch_timing()).await;
    let picks = json!({ "ids": [ALBUM], "watch_paths": ["Garmin/Apps/app.prg"] });

    let (plan_code, plan) = post_body(&app, "/api/remove/plan", picks.clone()).await;
    let mut start = picks;
    start["key"] = json!("any");
    let (code, refused) = post_body(&app, "/api/remove", start).await;

    assert_eq!(plan_code, 400, "{plan}");
    assert!(
        plan["error"]
            .as_str()
            .unwrap()
            .contains("Garmin/Apps/app.prg"),
        "{plan}"
    );
    assert_eq!(code, 400, "{refused}");
    assert_eq!(refused["error"], plan["error"]);
    assert_eq!(music_on_watch(dir.path()).len(), 3);
    let (_, removal) = get_json(&app, "/api/remove").await;
    assert_eq!(removal["state"], "idle");
    assert_eq!(
        lines_starting(&log, "gmm: removal "),
        [format!(
            "gmm: removal refused: {}",
            refused["error"].as_str().unwrap()
        )]
    );
}

#[tokio::test]
async fn nothing_picked_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _log) =
        app_with_copies(dir.path(), simulated_watch(dir.path()), fast_watch_timing()).await;

    let (code, refused) = post_body(&app, "/api/remove", json!({ "ids": [], "key": "" })).await;

    assert_eq!(code, 400);
    assert_eq!(refused["error"], "Nothing picked.");
}

/// Spec RP5.
#[tokio::test]
async fn with_no_watch_a_removal_is_refused_with_a_line() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    watch.unplug();
    let (app, log) = start_logged(dir.path(), watch, fast_watch_timing());
    wait_for_scan(&app).await;
    wait_for_watch(&app, "none").await;

    let (plan_code, plan) = post_body(&app, "/api/remove/plan", json!({ "ids": [ALBUM] })).await;
    let (code, refused) =
        post_body(&app, "/api/remove", json!({ "ids": [ALBUM], "key": "k" })).await;

    assert_eq!(plan_code, 409);
    assert_eq!(plan["error"], "Plug in the watch to remove.");
    assert_eq!(code, 409);
    assert_eq!(refused["error"], "Plug in the watch to remove.");
    assert_eq!(
        lines_starting(&log, "gmm: removal "),
        ["gmm: removal refused: Plug in the watch to remove."]
    );
}

/// Spec RP5.
#[tokio::test]
async fn with_a_watch_not_offering_its_music_storage_a_removal_is_refused_with_a_line() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    watch.not_offering_even_when_woken();
    let (app, _log) = start_logged(dir.path(), watch, fast_watch_timing());
    wait_for_scan(&app).await;
    wait_for_watch(&app, "not_offering").await;

    let (code, refused) =
        post_body(&app, "/api/remove", json!({ "ids": [ALBUM], "key": "k" })).await;

    assert_eq!(code, 409);
    assert_eq!(
        refused["error"],
        "The watch does not offer its music storage yet, so nothing can be removed."
    );
}

/// Spec RP5: a removal is refused while a copy runs.
#[tokio::test]
async fn a_removal_is_refused_while_a_copy_runs() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    let switches = watch.clone();
    let (app, log) = app_with_copies(dir.path(), watch, fast_watch_timing()).await;
    switches.hold_sends(true);
    post_body(&app, "/api/copy", json!({ "ids": ["podcast:Show/ep.mp3"] })).await;

    let (code, refused) = remove(&app, &[ALBUM]).await;
    switches.hold_sends(false);
    wait_for("/api/copy", &app, |c| c["state"] != "running").await;

    assert_eq!(code, 409, "{refused}");
    assert_eq!(
        refused["error"],
        "A copy is running. Remove is off until it ends."
    );
    assert_eq!(music_on_watch(dir.path()).len(), 3);
    assert_eq!(
        lines_starting(&log, "gmm: removal "),
        ["gmm: removal refused: A copy is running. Remove is off until it ends."]
    );
}

/// Spec RP5: the status says a copy runs (or waits for the watch), so the
/// page can turn Remove off and say why, also for a copy another window
/// started.
#[tokio::test]
async fn the_status_says_a_copy_runs() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    let switches = watch.clone();
    let (app, _log) = app_with_copies(dir.path(), watch, fast_watch_timing()).await;
    let (_, before) = get_json(&app, "/api/status").await;
    switches.hold_sends(true);
    post_body(&app, "/api/copy", json!({ "ids": ["podcast:Show/ep.mp3"] })).await;

    let (_, status) = get_json(&app, "/api/status").await;
    switches.hold_sends(false);
    wait_for("/api/copy", &app, |c| c["state"] != "running").await;
    let (_, after) = get_json(&app, "/api/status").await;

    assert_eq!(before["copying"], false, "{before}");
    assert_eq!(status["copying"], true, "{status}");
    assert_eq!(after["copying"], false, "{after}");
}

/// Spec RP5: also while a copy the connection broke waits for the watch.
#[tokio::test]
async fn a_removal_is_refused_while_a_copy_waits_for_the_watch_to_come_back() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    let switches = watch.clone();
    let mut timing = fast_watch_timing();
    timing.resume_within = std::time::Duration::from_secs(30);
    let (app, _log) = app_with_copies(dir.path(), watch, timing).await;
    switches.unplug_after_bytes(500);
    post_body(&app, "/api/copy", json!({ "ids": ["podcast:Show/ep.mp3"] })).await;
    wait_for("/api/copy", &app, |c| c["waiting_for_watch"] == true).await;

    let (code, refused) =
        post_body(&app, "/api/remove", json!({ "ids": [ALBUM], "key": "k" })).await;
    post_json(&app, "/api/copy/cancel").await;

    assert_eq!(code, 409, "{refused}");
    assert_eq!(
        refused["error"],
        "A copy is running. Remove is off until it ends."
    );
}

/// Spec RP5: a copy (start and retry) is refused while a removal runs, and
/// the status says a removal runs.
#[tokio::test]
async fn a_copy_is_refused_while_a_removal_runs() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    let switches = watch.clone();
    let (app, log) = app_with_copies(dir.path(), watch, fast_watch_timing()).await;
    let (_, before) = get_json(&app, "/api/status").await;
    switches.hold_deletes(true);
    remove(&app, &[ALBUM]).await;

    let (_, status) = get_json(&app, "/api/status").await;
    let (copy_code, copy) =
        post_body(&app, "/api/copy", json!({ "ids": ["podcast:Show/ep.mp3"] })).await;
    let (retry_code, retry) = post_json(&app, "/api/copy/retry").await;
    let (again_code, again) = remove(&app, &[RAIN]).await;
    switches.hold_deletes(false);
    let ended = wait_for_removal_end(&app).await;
    let (_, after) = get_json(&app, "/api/status").await;

    assert_eq!(before["removing"], false);
    assert_eq!(status["removing"], true, "{status}");
    assert_eq!(after["removing"], false);
    let line = "A removal is running. Copy is off until it ends.";
    assert_eq!(
        (copy_code.as_u16(), copy["error"].clone()),
        (409, json!(line))
    );
    assert_eq!(
        (retry_code.as_u16(), retry["error"].clone()),
        (409, json!(line))
    );
    assert_eq!(again_code, 409);
    assert_eq!(
        again["error"],
        "A removal is running. Wait for it to end, or cancel it."
    );
    assert_eq!(ended["state"], "done", "{ended}");
    assert_eq!(music_on_watch(dir.path()), [RAIN_ON_WATCH]);
    assert_eq!(
        lines_starting(&log, "gmm: copy refused: "),
        [
            format!("gmm: copy refused: {line}"),
            format!("gmm: copy refused: {line}")
        ]
    );
}

/// Spec RR8.
#[tokio::test]
async fn cancel_stops_after_the_file_being_removed() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    let switches = watch.clone();
    let (app, _log) = app_with_copies(dir.path(), watch, fast_watch_timing()).await;
    switches.hold_deletes(true);
    remove(&app, &[ALBUM, RAIN]).await;
    while !switches.holding_a_delete() {
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    }

    let (code, cancelling) = post_json(&app, "/api/remove/cancel").await;
    switches.hold_deletes(false);
    let ended = wait_for_removal_end(&app).await;
    let (nothing_code, nothing) = post_json(&app, "/api/remove/cancel").await;

    assert_eq!(code, 202, "{cancelling}");
    assert_eq!(ended["state"], "cancelled", "{ended}");
    let line = ended["line"].as_str().unwrap();
    assert!(
        line.starts_with("Cancelled. 1 of 3 removed, 2 left. "),
        "{line}"
    );
    assert_eq!(music_on_watch(dir.path()).len(), 2);
    assert_eq!(nothing_code, 409);
    assert_eq!(nothing["error"], "No removal is running.");
}

/// Spec RR5: an unplug stops the removal with the numbers.
#[tokio::test]
async fn an_unplug_stops_the_removal_and_the_result_says_how_many_were_removed_and_left() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    let switches = watch.clone();
    let (app, log) = app_with_copies(dir.path(), watch, fast_watch_timing()).await;
    switches.unplug_after_deletes(1);

    remove(&app, &[ALBUM, RAIN]).await;
    let ended = wait_for_removal_end(&app).await;

    assert_eq!(ended["state"], "stopped", "{ended}");
    assert_eq!(ended["reason"], "The watch was unplugged.");
    let line = ended["line"].as_str().unwrap();
    assert!(line.ends_with(" 1 of 3 removed, 2 left."), "{line}");
    assert_eq!(music_on_watch(dir.path()).len(), 2);
    wait_for_watch(&app, "unplugged").await;
    assert_eq!(
        lines_starting(&log, "gmm: removal "),
        [
            "gmm: removal started: 3 file(s), 0 list(s)".to_string(),
            format!("gmm: removal ended: {line}"),
        ]
    );
}

/// Spec RR5: a break of a moment, shorter than the keeper's ride-out, also
/// stops the removal (it does not go on by itself, unlike a copy); the
/// watch is taken again and never shows as unplugged, and the owner can
/// remove the rest.
#[tokio::test]
async fn a_break_of_a_moment_stops_the_removal_and_the_rest_can_be_removed_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    let switches = watch.clone();
    let (app, log) = app_with_copies(dir.path(), watch, fast_watch_timing()).await;
    switches.break_the_connection_after_deletes(1);

    remove(&app, &[ALBUM, RAIN]).await;
    let ended = wait_for_removal_end(&app).await;
    // Longer than the ride-out: the removal has not gone on.
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;

    assert_eq!(ended["state"], "stopped", "{ended}");
    assert!(
        ended["line"]
            .as_str()
            .unwrap()
            .ends_with(" 1 of 3 removed, 2 left."),
        "{ended}"
    );
    assert_eq!(music_on_watch(dir.path()).len(), 2);
    let (_, status) = get_json(&app, "/api/status").await;
    assert_eq!(status["watch"]["state"], "plugged_in");
    assert_eq!(
        lines_starting(&log, "gmm: the watch was unplugged").len(),
        0
    );
    assert_eq!(
        lines_starting(&log, "gmm: the connection to the watch broke for a moment").len(),
        1
    );

    let (code, _) = remove(&app, &[ALBUM, RAIN]).await;
    let rest = wait_for_removal_end(&app).await;

    assert_eq!(code, 202);
    assert!(
        rest["line"]
            .as_str()
            .unwrap()
            .starts_with("2 of 2 removed. "),
        "{rest}"
    );
    assert!(music_on_watch(dir.path()).is_empty());
}

#[tokio::test]
async fn a_removal_writes_a_line_when_it_starts_and_one_with_its_result_when_it_ends() {
    let dir = tempfile::tempdir().unwrap();
    let (app, log) =
        app_with_copies(dir.path(), simulated_watch(dir.path()), fast_watch_timing()).await;

    remove(&app, &[ALBUM, RAIN]).await;
    let ended = wait_for_removal_end(&app).await;

    assert_eq!(
        lines_starting(&log, "gmm: removal "),
        [
            "gmm: removal started: 3 file(s), 0 list(s)".to_string(),
            format!("gmm: removal ended: {}", ended["line"].as_str().unwrap()),
        ]
    );
}
