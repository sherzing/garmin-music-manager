//! Tests at the HTTP API seam for short breaks in the cable connection
//! (decision D-81): the app rides out a break of a moment without showing
//! the watch as unplugged, and a copy the break cut goes on by itself. The
//! app runs over the filter library (see `common::filter_library`) and a
//! simulated watch, with a log that collects its lines.

mod common;

use std::path::Path;

use common::{
    fast_watch_timing, filter_library, get_json, places, post_body, wait_for_scan, wait_for_watch,
};
use garmin_music_manager::watch::simulated::SimulatedWatch;
use garmin_music_manager::watch::{Watch, WatchTiming};
use garmin_music_manager::{App, Log};
use serde_json::json;

/// A simulated watch of 10,000,000 bytes in `dir/watch`.
fn simulated_watch(dir: &Path) -> SimulatedWatch {
    SimulatedWatch::with_capacity(&dir.join("watch"), 10_000_000).unwrap()
}

/// The app over the filter library (plus `config_more` in its `[library]`)
/// and `watch`, with `timing` and a log that collects its lines.
fn start_logged(dir: &Path, watch: impl Watch, timing: WatchTiming) -> (App, Log) {
    let config = dir.join("config.toml");
    std::fs::write(&config, filter_library(dir)).unwrap();
    let log = Log::collecting();
    let app = App::with_log(&config, watch, places(dir), timing, log.clone()).unwrap();
    (app, log)
}

/// The collected lines that start with `start`.
fn lines_starting(log: &Log, start: &str) -> Vec<String> {
    log.lines()
        .into_iter()
        .filter(|l| l.starts_with(start))
        .collect()
}

/// Waits until the log has a line that starts with `start` (5 s at most).
async fn wait_for_line(log: &Log, start: &str) {
    for _ in 0..250 {
        if log.lines().iter().any(|l| l.starts_with(start)) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("no line {start:?} within 5 s: {:?}", log.lines());
}

const BROKE: &str = "gmm: the connection to the watch broke for a moment (";
const UNPLUGGED: &str = "gmm: the watch was unplugged";

#[tokio::test]
async fn a_connection_that_breaks_for_a_moment_is_ridden_out_and_never_shown_as_unplugged() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    let switches = watch.clone();
    let (app, log) = start_logged(dir.path(), watch, fast_watch_timing());
    wait_for_scan(&app).await;
    wait_for_watch(&app, "plugged_in").await;

    switches.break_the_connection();
    wait_for_line(&log, BROKE).await;

    let broke = lines_starting(&log, BROKE);
    assert_eq!(broke.len(), 1, "{:?}", log.lines());
    assert!(broke[0].ends_with(" ms); it is back"), "{broke:?}");
    assert_eq!(lines_starting(&log, UNPLUGGED), Vec::<String>::new());
    let (_, status) = get_json(&app, "/api/status").await;
    assert_eq!(status["watch"]["state"], "plugged_in");
}

#[tokio::test]
async fn a_watch_not_back_within_the_ride_out_shows_as_unplugged_as_before() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    let switches = watch.clone();
    let (app, log) = start_logged(dir.path(), watch, fast_watch_timing());
    wait_for_watch(&app, "plugged_in").await;

    switches.unplug();
    wait_for_watch(&app, "unplugged").await;

    assert_eq!(lines_starting(&log, UNPLUGGED), [UNPLUGGED]);
    assert_eq!(lines_starting(&log, BROKE), Vec::<String>::new());
}

#[tokio::test]
async fn an_open_refused_right_after_a_break_is_tried_again_and_the_watch_is_back() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    let switches = watch.clone();
    let (app, log) = start_logged(dir.path(), watch, fast_watch_timing());
    wait_for_watch(&app, "plugged_in").await;
    switches.refuse_the_first_open_after_a_break();

    switches.break_the_connection();
    wait_for_line(&log, BROKE).await;

    assert_eq!(lines_starting(&log, BROKE).len(), 1);
    assert_eq!(
        lines_starting(&log, "gmm: the watch:"),
        Vec::<String>::new()
    );
    assert_eq!(lines_starting(&log, UNPLUGGED), Vec::<String>::new());
    let (_, status) = get_json(&app, "/api/status").await;
    assert_eq!(status["watch"]["state"], "plugged_in");
}

#[tokio::test]
async fn a_watch_that_comes_back_not_offering_its_storage_is_shown_as_not_offering() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    let switches = watch.clone();
    let (app, log) = start_logged(dir.path(), watch, fast_watch_timing());
    wait_for_watch(&app, "plugged_in").await;

    // A break of seconds: the watch starts over without MTP.
    switches.not_offering_even_when_woken();
    switches.break_the_connection();
    wait_for_watch(&app, "not_offering").await;

    assert_eq!(lines_starting(&log, BROKE), Vec::<String>::new());
    assert_eq!(lines_starting(&log, UNPLUGGED), Vec::<String>::new());
}

/// Polls `GET /api/copy` until the copy is no longer running (10 s at
/// most), and gives it.
async fn wait_for_copy_end(app: &App) -> serde_json::Value {
    let mut last = serde_json::Value::Null;
    for _ in 0..1000 {
        let (_, copy) = get_json(app, "/api/copy").await;
        if copy["state"] != "running" {
            return copy;
        }
        last = copy;
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("the copy did not end within 10 s; last: {last}");
}

/// The files below the watch's music folder with their sizes, sorted.
fn music_on_watch(dir: &Path) -> Vec<(String, u64)> {
    let top = dir.join("watch");
    let mut found = Vec::new();
    let mut folders = vec![top.join("Music")];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).unwrap().flatten() {
            if entry.file_type().unwrap().is_dir() {
                folders.push(entry.path());
            } else {
                let rel = entry.path().strip_prefix(&top).unwrap().to_path_buf();
                let size = entry.metadata().unwrap().len();
                found.push((rel.to_string_lossy().replace('\\', "/"), size));
            }
        }
    }
    found.sort();
    found
}

const THREE: [&str; 3] = [
    "music:rain.mp3",
    "music:Band/First Light/1.mp3",
    "music:Band/First Light/2.mp3",
];

#[tokio::test]
async fn a_copy_cut_by_a_break_goes_on_by_itself_and_copies_each_file_once() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    let switches = watch.clone();
    let (app, log) = start_logged(dir.path(), watch, fast_watch_timing());
    wait_for_scan(&app).await;
    wait_for_watch(&app, "plugged_in").await;
    // rain.mp3 (1467 bytes) arrives; 1.mp3 is cut after 500 bytes.
    switches.break_the_connection_after_bytes(&[1467 + 500]);

    post_body(&app, "/api/copy", json!({ "ids": THREE })).await;
    let finished = wait_for_copy_end(&app).await;

    assert_eq!(finished["state"], "done", "{finished}");
    assert_eq!(finished["breaks"], 1);
    assert_eq!(
        finished["line"],
        "3 of 3 copied. The connection broke 1 time; the copy went on by itself."
    );
    assert_eq!(
        music_on_watch(dir.path()),
        [
            ("Music/Fixture Band/First Light/1-2.mp3".to_string(), 1472),
            ("Music/Fixture Band/First Light/2.mp3".to_string(), 1472),
            ("Music/Other Band/Second Wind/rain.mp3".to_string(), 1467),
        ]
    );
    assert_eq!(
        lines_starting(&log, "gmm: copy "),
        [
            "gmm: copy started: 3 item(s), 3 file(s), 0 list(s)",
            "gmm: copy waiting: the connection to the watch broke (1 of 3)",
            "gmm: copy went on: 2 file(s) left",
            "gmm: copy ended: 3 of 3 copied. The connection broke 1 time; the copy went on by itself.",
        ]
    );
}

#[tokio::test]
async fn after_going_on_three_times_a_fourth_break_ends_the_copy_and_retry_copies_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    let switches = watch.clone();
    let (app, _log) = start_logged(dir.path(), watch, fast_watch_timing());
    wait_for_scan(&app).await;
    wait_for_watch(&app, "plugged_in").await;
    // rain.mp3 arrives; then 1.mp3 is cut four times in a row.
    switches.break_the_connection_after_bytes(&[1467 + 500, 500, 500, 500]);

    post_body(&app, "/api/copy", json!({ "ids": THREE })).await;
    let broken = wait_for_copy_end(&app).await;

    assert_eq!(broken["state"], "stopped", "{broken}");
    assert_eq!(broken["breaks"], 3);
    assert_eq!(
        broken["line"],
        "1 of 3 copied. The connection broke 3 times; the copy went on by itself."
    );
    assert_eq!(broken["reason"], "The watch was unplugged.");

    let (code, _) = common::post_json(&app, "/api/copy/retry").await;
    let retried = wait_for_copy_end(&app).await;

    assert_eq!(code, 202);
    assert_eq!(retried["line"], "2 of 2 copied.");
    let files: Vec<String> = music_on_watch(dir.path())
        .into_iter()
        .map(|(p, _)| p)
        .collect();
    assert_eq!(files.len(), 3, "each file once, no part left: {files:?}");
}

#[tokio::test]
async fn a_copy_whose_watch_is_not_back_in_time_ends_as_before() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    let switches = watch.clone();
    let (app, _log) = start_logged(dir.path(), watch, fast_watch_timing());
    wait_for_scan(&app).await;
    wait_for_watch(&app, "plugged_in").await;
    // rain.mp3 arrives; then the cable is pulled and stays out.
    switches.unplug_after_bytes(1467 + 500);

    post_body(&app, "/api/copy", json!({ "ids": THREE })).await;
    let waiting = wait_for_copy(&app, |c| c["waiting_for_watch"] == true).await;
    let ended = wait_for_copy_end(&app).await;

    assert_eq!(waiting["state"], "running");
    assert_eq!(
        waiting["line"],
        "The connection to the watch broke. Waiting for the watch to come back."
    );
    assert_eq!(ended["state"], "stopped");
    assert_eq!(ended["breaks"], 0);
    assert_eq!(ended["waiting_for_watch"], false);
    assert_eq!(ended["line"], "1 of 3 copied.");
    assert_eq!(ended["reason"], "The watch was unplugged.");
}

/// Polls `GET /api/copy` until `wanted` holds (10 s at most).
async fn wait_for_copy(
    app: &App,
    wanted: impl Fn(&serde_json::Value) -> bool,
) -> serde_json::Value {
    let mut last = serde_json::Value::Null;
    for _ in 0..1000 {
        let (_, copy) = get_json(app, "/api/copy").await;
        if wanted(&copy) {
            return copy;
        }
        last = copy;
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("not reached within 10 s; last: {last}");
}

#[tokio::test]
async fn cancel_while_the_copy_waits_for_the_watch_ends_it_as_cancelled() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    let switches = watch.clone();
    let mut timing = fast_watch_timing();
    timing.resume_within = std::time::Duration::from_secs(30);
    let (app, log) = start_logged(dir.path(), watch, timing);
    wait_for_scan(&app).await;
    wait_for_watch(&app, "plugged_in").await;
    switches.unplug_after_bytes(1467 + 500);

    post_body(&app, "/api/copy", json!({ "ids": THREE })).await;
    wait_for_copy(&app, |c| c["waiting_for_watch"] == true).await;
    let (code, _) = common::post_json(&app, "/api/copy/cancel").await;
    let ended = wait_for_copy_end(&app).await;

    assert_eq!(code, 202);
    assert_eq!(ended["state"], "cancelled", "{ended}");
    assert_eq!(ended["waiting_for_watch"], false);
    assert_eq!(ended["line"], "1 of 3 copied.");
    let steps: Vec<&str> = ended["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["step"].as_str().unwrap())
        .collect();
    assert_eq!(steps, ["done", "not_copied", "not_copied"]);
    assert_eq!(lines_starting(&log, "gmm: copy ended: ").len(), 1);
}

/// The app over the filter library with the playlist folder
/// `share/Playlists` holding `Road Trip.m3u8` (Evening Song, Rain Song,
/// Evening Song), and `watch`; scanned and holding the watch.
async fn app_with_playlist(dir: &Path, watch: SimulatedWatch) -> App {
    let config = dir.join("config.toml");
    let playlists = dir.join("share/Playlists");
    common::put_text(
        &playlists,
        "Road Trip.m3u8",
        "../Music/Band/First Light/2.mp3\n../Music/rain.mp3\n../Music/Band/First Light/2.mp3\n",
    );
    let mut text = filter_library(dir);
    text.push_str(&format!(
        "playlists = [{:?}]\n",
        playlists.to_str().unwrap()
    ));
    std::fs::write(&config, text).unwrap();
    let log = Log::collecting();
    let app = App::with_log(&config, watch, places(dir), fast_watch_timing(), log).unwrap();
    wait_for_scan(&app).await;
    wait_for_watch(&app, "plugged_in").await;
    app
}

const ROAD_TRIP_ON_WATCH: &str = "0:/MUSIC/FIXTURE BAND/FIRST LIGHT/2.MP3\r\n\
    0:/MUSIC/OTHER BAND/SECOND WIND/RAIN.MP3\r\n\
    0:/MUSIC/FIXTURE BAND/FIRST LIGHT/2.MP3\r\n";

#[tokio::test]
async fn a_playlist_whose_tracks_a_break_cut_gets_its_list_once_and_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    let switches = watch.clone();
    let app = app_with_playlist(dir.path(), watch).await;
    // Evening Song (2.mp3) is cut after 500 bytes.
    switches.break_the_connection_after_bytes(&[500]);

    post_body(
        &app,
        "/api/copy",
        json!({ "ids": ["playlist:Road Trip.m3u8"] }),
    )
    .await;
    let finished = wait_for_copy_end(&app).await;

    let playlist = &finished["playlists"][0];
    assert_eq!(playlist["list"], "written", "{finished}");
    assert_eq!(playlist["why"], serde_json::Value::Null);
    assert_eq!(
        playlist["line"],
        "3 of 3 tracks. The playlist is on the watch."
    );
    assert_eq!(
        finished["line"],
        "1 of 1 copied. 1 playlist written. The connection broke 1 time; the copy went on by itself."
    );
    let (code, _) = common::post_json(&app, "/api/copy/retry").await;
    assert_eq!(code, 409, "nothing to retry");
    let lists: Vec<String> = music_on_watch(dir.path())
        .into_iter()
        .map(|(p, _)| p)
        .filter(|p| p.ends_with(".m3u8"))
        .collect();
    assert_eq!(lists, ["Music/Road Trip.m3u8"]);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("watch/Music/Road Trip.m3u8")).unwrap(),
        "0:/MUSIC/FIXTURE BAND/FIRST LIGHT/2-2.MP3\r\n\
         0:/MUSIC/OTHER BAND/SECOND WIND/RAIN.MP3\r\n\
         0:/MUSIC/FIXTURE BAND/FIRST LIGHT/2-2.MP3\r\n"
    );
}

#[tokio::test]
async fn a_list_whose_send_a_break_cut_is_sent_again_once_the_watch_is_back() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    let switches = watch.clone();
    let app = app_with_playlist(dir.path(), watch).await;
    // Both tracks arrive (1472 and 1467 bytes); the list is cut after 20.
    switches.break_the_connection_after_bytes(&[1472 + 1467 + 20]);

    post_body(
        &app,
        "/api/copy",
        json!({ "ids": ["playlist:Road Trip.m3u8"] }),
    )
    .await;
    let finished = wait_for_copy_end(&app).await;

    assert_eq!(finished["state"], "done", "{finished}");
    assert_eq!(finished["breaks"], 1);
    assert_eq!(finished["playlists"][0]["list"], "written");
    assert_eq!(finished["playlists"][0]["why"], serde_json::Value::Null);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("watch/Music/Road Trip.m3u8")).unwrap(),
        ROAD_TRIP_ON_WATCH
    );
}

#[tokio::test]
async fn a_list_being_replaced_when_a_break_cut_its_send_is_written_once_the_watch_is_back() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    let switches = watch.clone();
    let app = app_with_playlist(dir.path(), watch).await;
    post_body(
        &app,
        "/api/copy",
        json!({ "ids": ["playlist:Road Trip.m3u8"] }),
    )
    .await;
    wait_for_copy_end(&app).await;
    common::put_text(
        &dir.path().join("share/Playlists"),
        "Road Trip.m3u8",
        "../Music/rain.mp3\n../Music/Band/First Light/2.mp3\n",
    );
    common::post_json(&app, "/api/library/rescan").await;
    common::wait_for_scans(&app, 2).await;
    // Nothing to copy but the list: its send is cut after 20 bytes.
    switches.break_the_connection_after_bytes(&[20]);

    post_body(
        &app,
        "/api/copy",
        json!({ "ids": ["playlist:Road Trip.m3u8"] }),
    )
    .await;
    let finished = wait_for_copy_end(&app).await;

    assert_eq!(finished["playlists"][0]["list"], "written", "{finished}");
    assert_eq!(finished["breaks"], 1);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("watch/Music/Road Trip.m3u8")).unwrap(),
        "0:/MUSIC/OTHER BAND/SECOND WIND/RAIN.MP3\r\n0:/MUSIC/FIXTURE BAND/FIRST LIGHT/2.MP3\r\n"
    );
}
