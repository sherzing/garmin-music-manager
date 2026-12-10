//! Tests at the HTTP API seam for the copy: plan, start, follow the progress
//! to the end, cancel, retry, the way the UI drives them. The app runs over
//! the filter library (see `common::filter_library`) and a simulated watch.

mod common;

use std::path::Path;

use common::{
    filter_library, get_json, post_body, start_with_watch, wait_for_scan, wait_for_watch,
};
use garmin_music_manager::App;
use garmin_music_manager::watch::simulated::SimulatedWatch;
use serde_json::json;

/// A simulated watch of 10,000,000 bytes in `dir/watch`.
fn simulated_watch(dir: &Path) -> SimulatedWatch {
    SimulatedWatch::with_capacity(&dir.join("watch"), 10_000_000).unwrap()
}

/// The app over the filter library and `watch`, scanned and holding the
/// watch.
async fn app_with(dir: &Path, watch: SimulatedWatch) -> App {
    let app = start_with_watch(dir, &filter_library(dir), watch);
    wait_for_scan(&app).await;
    wait_for_watch(&app, "plugged_in").await;
    app
}

#[tokio::test]
async fn the_plan_gives_the_count_the_bytes_and_the_free_space_after_the_copy() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    let app = app_with(dir.path(), watch).await;
    let (_, status) = get_json(&app, "/api/status").await;
    let free = status["watch"]["free"].as_u64().unwrap();

    let (code, plan) = post_body(
        &app,
        "/api/copy/plan",
        json!({ "ids": ["music:Band/First Light", "podcast:Show/ep.mp3"] }),
    )
    .await;

    assert_eq!(code, 200, "{plan}");
    assert_eq!(plan["files"], 3);
    // Three files of under 32 KiB, each taking 32 KiB on the watch.
    assert_eq!(plan["bytes"], 98_304);
    assert_eq!(plan["free"], free);
    assert_eq!(plan["free_after"], free - 98_304);
    assert_eq!(plan["fits"], true);
    assert_eq!(plan["warning"], serde_json::Value::Null);
    assert_eq!(plan["items"][0]["id"], "music:Band/First Light");
    assert_eq!(plan["items"][0]["files"][0]["action"], "copy");
}

/// Polls `GET /api/copy` until the copy is no longer running (10 s at
/// most), and gives it.
async fn wait_for_copy_end(app: &App) -> serde_json::Value {
    let mut last = serde_json::Value::Null;
    for _ in 0..1000 {
        let (code, copy) = get_json(app, "/api/copy").await;
        assert_eq!(code, 200, "{copy}");
        if copy["state"] != "running" {
            return copy;
        }
        last = copy;
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("the copy did not end within 10 s; last: {last}");
}

/// The `on_watch` of the unit `id` in the library listing.
async fn on_watch(app: &App, id: &str) -> serde_json::Value {
    let (_, body) = get_json(app, "/api/library").await;
    body["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["id"] == id)
        .unwrap_or_else(|| panic!("{id} not in {body}"))["on_watch"]
        .clone()
}

#[tokio::test]
async fn a_copy_runs_to_the_end_and_its_items_then_show_as_on_the_watch() {
    let dir = tempfile::tempdir().unwrap();
    let app = app_with(dir.path(), simulated_watch(dir.path())).await;

    let (code, started) = post_body(
        &app,
        "/api/copy",
        json!({ "ids": ["music:Band/First Light", "audiobook:Book"] }),
    )
    .await;
    let finished = wait_for_copy_end(&app).await;

    assert_eq!(code, 202, "{started}");
    assert_eq!(started["state"], "running");
    assert_eq!(finished["state"], "done");
    assert_eq!(finished["line"], "2 of 2 copied.");
    assert_eq!(
        finished["unplug"],
        "Unplug the watch so it can index the new files."
    );
    // 1472 + 1472 for the music, and the book's file as it arrived: it
    // carries the kind tag.
    let book = std::fs::metadata(dir.path().join("watch/Audiobooks/Fixture Book/01.m4b"))
        .unwrap()
        .len();
    let sent = 1472 + 1472 + book;
    assert_eq!(
        finished["totals"],
        json!({ "files": 3, "files_done": 3, "bytes": sent, "bytes_done": sent })
    );
    assert_eq!(finished["items"][0]["step"], "done");
    assert_eq!(
        finished["items"][1]["files"][0]["watch_path"],
        "Audiobooks/Fixture Book/01.m4b"
    );
    // Once the copy is over, the watch's files have been listed again.
    assert_eq!(on_watch(&app, "music:Band/First Light").await, "yes");
    assert_eq!(on_watch(&app, "audiobook:Book").await, "yes");
    assert_eq!(on_watch(&app, "music:rain.mp3").await, "no");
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
async fn a_second_copy_while_one_runs_is_refused_with_a_clear_message() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    let switches = watch.clone();
    let app = app_with(dir.path(), watch).await;
    switches.hold_sends(true);

    post_body(&app, "/api/copy", json!({ "ids": ["music:rain.mp3"] })).await;
    let mid_file = wait_for_copy(&app, |c| c["items"][0]["step"] == "copying").await;
    let (code, second) = post_body(&app, "/api/copy", json!({ "ids": ["audiobook:Book"] })).await;
    switches.hold_sends(false);
    let finished = wait_for_copy_end(&app).await;

    assert_eq!(mid_file["state"], "running");
    assert_eq!(mid_file["line"], "Copying: 0 of 1 copied.");
    assert_eq!(code, 409);
    assert_eq!(
        second["error"],
        "A copy is running. Wait for it to end, or cancel it."
    );
    assert_eq!(finished["line"], "1 of 1 copied.");
    assert_eq!(finished["items"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn cancel_stops_the_copy_after_the_file_it_is_on() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    let switches = watch.clone();
    let app = app_with(dir.path(), watch).await;
    switches.hold_sends(true);

    post_body(
        &app,
        "/api/copy",
        json!({ "ids": ["music:rain.mp3", "podcast:Show/ep.mp3", "audiobook:Book"] }),
    )
    .await;
    wait_for_copy(&app, |c| c["items"][0]["step"] == "copying").await;
    let (code, cancelled) = common::post_json(&app, "/api/copy/cancel").await;
    switches.hold_sends(false);
    let finished = wait_for_copy_end(&app).await;

    assert_eq!(code, 202, "{cancelled}");
    assert_eq!(finished["state"], "cancelled");
    let steps: Vec<&str> = finished["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["step"].as_str().unwrap())
        .collect();
    assert_eq!(steps, ["done", "not_copied", "not_copied"]);
    assert_eq!(finished["line"], "1 of 3 copied.");
    let (code, after) = common::post_json(&app, "/api/copy/cancel").await;
    assert_eq!(code, 409);
    assert_eq!(after["error"], "No copy is running.");
}

#[tokio::test]
async fn a_copy_broken_by_an_unplug_says_n_of_m_and_retry_copies_only_the_failed_picks() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    let switches = watch.clone();
    let app = app_with(dir.path(), watch).await;
    // rain.mp3 arrives; the book's file is cut off after 1000 bytes.
    switches.unplug_after_bytes(1467 + 1000);

    post_body(
        &app,
        "/api/copy",
        json!({ "ids": ["music:rain.mp3", "audiobook:Book", "podcast:Show/ep.mp3"] }),
    )
    .await;
    let broken = wait_for_copy_end(&app).await;

    assert_eq!(broken["state"], "stopped");
    assert_eq!(broken["line"], "1 of 3 copied.");
    assert_eq!(broken["reason"], "The watch was unplugged.");
    assert_eq!(
        broken["unplug"],
        "Unplug the watch so it can index the new files."
    );
    let failed: Vec<(&str, &str)> = broken["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["step"] == "failed")
        .map(|i| (i["id"].as_str().unwrap(), i["why"].as_str().unwrap()))
        .collect();
    assert_eq!(
        failed,
        [
            ("audiobook:Book", "the watch was unplugged"),
            ("podcast:Show/ep.mp3", "the watch was unplugged"),
        ]
    );
    let partial = switches.folder().join("Audiobooks/Fixture Book/01.m4b");
    assert_eq!(std::fs::metadata(&partial).unwrap().len(), 1000);
    wait_for_watch(&app, "unplugged").await;

    switches.plug_in();
    wait_for_watch(&app, "plugged_in").await;

    assert!(!partial.exists(), "the part the unplug left is still there");

    let (code, retrying) = common::post_json(&app, "/api/copy/retry").await;
    let retried = wait_for_copy_end(&app).await;

    assert_eq!(code, 202, "{retrying}");
    let ids: Vec<&str> = retried["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["audiobook:Book", "podcast:Show/ep.mp3"]);
    assert_eq!(retried["line"], "2 of 2 copied.");
    assert_eq!(
        retried["items"][0]["files"][0]["watch_path"],
        "Audiobooks/Fixture Book/01-2.m4b"
    );
    assert_eq!(on_watch(&app, "audiobook:Book").await, "yes");
    let (code, nothing) = common::post_json(&app, "/api/copy/retry").await;
    assert_eq!(code, 409);
    assert_eq!(nothing["error"], "Nothing to retry: no pick failed.");
}

#[tokio::test]
async fn picks_that_do_not_fit_are_refused_and_nothing_is_copied() {
    let dir = tempfile::tempdir().unwrap();
    let watch = SimulatedWatch::with_capacity(&dir.path().join("watch"), 3000).unwrap();
    let app = app_with(dir.path(), watch).await;

    let (code, refused) = post_body(
        &app,
        "/api/copy",
        json!({ "ids": ["music:Band/First Light"] }),
    )
    .await;
    let (_, copy) = get_json(&app, "/api/copy").await;

    assert_eq!(code, 409);
    assert!(
        refused["error"]
            .as_str()
            .unwrap()
            .starts_with("Does not fit: "),
        "{refused}"
    );
    assert_eq!(refused["plan"]["fits"], false);
    assert_eq!(copy["state"], "idle");
    assert_eq!(on_watch(&app, "music:Band/First Light").await, "no");
}

#[tokio::test]
async fn without_a_watch_or_with_an_unknown_id_nothing_is_planned_or_copied() {
    let dir = tempfile::tempdir().unwrap();
    let app = start_with_watch(
        dir.path(),
        &filter_library(dir.path()),
        garmin_music_manager::watch::NoWatch,
    );
    wait_for_scan(&app).await;
    wait_for_watch(&app, "none").await;

    let (plan_code, plan) =
        post_body(&app, "/api/copy/plan", json!({ "ids": ["music:rain.mp3"] })).await;
    let (copy_code, copy) =
        post_body(&app, "/api/copy", json!({ "ids": ["music:rain.mp3"] })).await;

    assert_eq!(
        (plan_code, &plan["error"]),
        (
            409.try_into().unwrap(),
            &json!("Plug in the watch to copy.")
        )
    );
    assert_eq!(
        (copy_code, &copy["error"]),
        (
            409.try_into().unwrap(),
            &json!("Plug in the watch to copy.")
        )
    );

    let dir = tempfile::tempdir().unwrap();
    let app = app_with(dir.path(), simulated_watch(dir.path())).await;
    let (code, unknown) =
        post_body(&app, "/api/copy/plan", json!({ "ids": ["music:nothing"] })).await;
    assert_eq!(code, 404);
    assert_eq!(
        unknown["error"],
        "Nothing with id music:nothing in the library."
    );
}

#[tokio::test]
async fn the_status_says_whether_converting_is_available() {
    let dir = tempfile::tempdir().unwrap();
    let app = app_with(dir.path(), simulated_watch(dir.path())).await;
    let (_, status) = get_json(&app, "/api/status").await;

    assert_eq!(
        status["convert"]["available"], true,
        "{}",
        status["convert"]
    );
    assert_eq!(status["convert"]["note"], serde_json::Value::Null);

    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("no-such-ffmpeg");
    let config = format!(
        "{}\n[convert]\nffmpeg = {:?}\n",
        filter_library(dir.path()),
        missing.to_str().unwrap()
    );
    let app = start_with_watch(dir.path(), &config, simulated_watch(dir.path()));
    let (_, status) = get_json(&app, "/api/status").await;

    assert_eq!(status["convert"]["available"], false);
    let note = status["convert"]["note"].as_str().unwrap();
    assert!(
        note.contains("[convert] ffmpeg") && note.contains("no-such-ffmpeg"),
        "{note}"
    );
}

#[tokio::test]
async fn the_plan_and_the_progress_show_a_file_being_converted() {
    let dir = tempfile::tempdir().unwrap();
    let gate = dir.path().join("gate");
    let ffmpeg = common::gated_ffmpeg(dir.path(), &gate);
    let mut config = filter_library(dir.path());
    common::put(
        &dir.path().join("share"),
        "Music/Flac Album/1.flac",
        "tagged.flac",
    );
    config.push_str(&format!(
        "\n[convert]\nffmpeg = {:?}\n",
        ffmpeg.to_str().unwrap()
    ));
    let app = start_with_watch(dir.path(), &config, simulated_watch(dir.path()));
    wait_for_scan(&app).await;
    wait_for_watch(&app, "plugged_in").await;

    let (code, plan) = post_body(
        &app,
        "/api/copy/plan",
        json!({ "ids": ["music:Flac Album"] }),
    )
    .await;
    post_body(&app, "/api/copy", json!({ "ids": ["music:Flac Album"] })).await;
    let converting = wait_for_copy(&app, |c| c["items"][0]["step"] == "converting").await;
    std::fs::write(&gate, b"").unwrap();
    let finished = wait_for_copy_end(&app).await;

    assert_eq!(code, 200, "{plan}");
    // 30 % of the FLAC file's 12068 bytes, rounded up, is 3621; it takes
    // 32 KiB on the watch.
    assert_eq!(
        (
            &plan["files"],
            &plan["converting"],
            &plan["bytes"],
            &plan["estimated"]
        ),
        (&json!(1), &json!(1), &json!(32_768), &json!(true))
    );
    assert_eq!(plan["items"][0]["files"][0]["action"], "convert");
    assert_eq!(plan["items"][0]["files"][0]["estimated"], true);
    assert_eq!(converting["state"], "running");
    assert_eq!(converting["items"][0]["files"][0]["step"], "converting");
    assert_eq!(finished["line"], "1 of 1 copied.");
    assert_eq!(
        finished["items"][0]["files"][0]["watch_path"],
        "Music/Fixture Band/First Light/1.mp3"
    );
    assert_eq!(on_watch(&app, "music:Flac Album").await, "yes");
    assert!(
        !dir.path().join("temp").exists()
            || std::fs::read_dir(dir.path().join("temp"))
                .unwrap()
                .next()
                .is_none(),
        "a temp file is left"
    );
}
