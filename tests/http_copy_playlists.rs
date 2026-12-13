//! Tests at the HTTP API seam for copying playlists (spec PC1 to PC8, PN1,
//! PV4): the plan, the copy and Retry take playlist ids among the picks and
//! carry what happens to each playlist. The app runs over the filter library
//! (see `common::filter_library`) with a playlist folder, and a simulated
//! watch.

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

/// The app over the filter library, the playlist folder `share/Playlists`
/// holding `Road Trip.m3u8` (Rain Song, a file that is not there, Evening
/// Song, Rain Song), and `watch`; scanned and holding the watch.
async fn app_with(dir: &Path, watch: SimulatedWatch) -> App {
    let mut config = filter_library(dir);
    let playlists = dir.join("share/Playlists");
    common::put_text(
        &playlists,
        "Road Trip.m3u8",
        "../Music/rain.mp3\n../Music/missing.mp3\n../Music/Band/First Light/2.mp3\n\
         ../Music/rain.mp3\n",
    );
    config.push_str(&format!(
        "playlists = [{:?}]\n",
        playlists.to_str().unwrap()
    ));
    let app = start_with_watch(dir, &config, watch);
    wait_for_scan(&app).await;
    wait_for_watch(&app, "plugged_in").await;
    app
}

const ROAD_TRIP: &str = "playlist:Road Trip.m3u8";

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

#[tokio::test]
async fn a_playlist_is_planned_copied_with_its_list_and_then_already_on_the_watch() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    let app = app_with(dir.path(), watch).await;

    let (code, plan) = post_body(&app, "/api/copy/plan", json!({ "ids": [ROAD_TRIP] })).await;

    assert_eq!(code, 200, "{plan}");
    assert_eq!(plan["files"], 2);
    assert_eq!(plan["lists"], 1);
    assert_eq!(plan["bytes"], 3 * 32_768);
    assert_eq!(plan["items"][0]["id"], ROAD_TRIP);
    assert_eq!(
        plan["playlists"][0],
        json!({
            "id": ROAD_TRIP,
            "name": "Road Trip",
            "watch_path": "Music/Road Trip.m3u8",
            "entries": 4,
            "tracks": 3,
            "on_watch": 0,
            "to_copy": 3,
            "not_found": ["../Music/missing.mp3"],
            "left_out": [],
            "list": "write",
            "why": null,
            "warning": null,
            "line": "3 tracks: 3 to copy, 0 on the watch; 1 not found. The playlist will be written."
        })
    );

    let (code, started) = post_body(&app, "/api/copy", json!({ "ids": [ROAD_TRIP] })).await;
    let finished = wait_for_copy_end(&app).await;

    assert_eq!(code, 202, "{started}");
    assert_eq!(started["playlists"][0]["list"], "waiting");
    assert_eq!(finished["state"], "done");
    assert_eq!(finished["line"], "1 of 1 copied. 1 playlist written.");
    assert_eq!(
        finished["playlists"][0],
        json!({
            "id": ROAD_TRIP,
            "name": "Road Trip",
            "watch_path": "Music/Road Trip.m3u8",
            "entries": 4,
            "tracks": 3,
            "in_list": 3,
            "list": "written",
            "not_found": ["../Music/missing.mp3"],
            "left_out": [],
            "failed": [],
            "dropped": [],
            "why": null,
            "warning": null,
            "line": "3 of 4 tracks; 1 not found. The playlist is on the watch."
        })
    );

    // The preview plan uses the keeper's last look, which holds the list.
    let (_, again) = post_body(&app, "/api/copy/plan", json!({ "ids": [ROAD_TRIP] })).await;

    assert_eq!(again["playlists"][0]["list"], "already_on_watch");
    assert_eq!(again["files"], 0);
    assert_eq!(again["bytes"], 0);
}

#[tokio::test]
async fn a_list_of_that_name_another_tool_put_on_the_watch_leaves_the_playlist_out_of_the_plan() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    std::fs::write(
        dir.path().join("watch/Music/Road Trip.m3u8"),
        b"0:/MUSIC/SOMEONE/ELSE.MP3\r\n",
    )
    .unwrap();
    let app = app_with(dir.path(), watch).await;

    let (code, plan) = post_body(&app, "/api/copy/plan", json!({ "ids": [ROAD_TRIP] })).await;

    assert_eq!(code, 200, "{plan}");
    assert_eq!(plan["playlists"][0]["list"], "left_out");
    assert_eq!(
        plan["playlists"][0]["why"],
        "Left out: a playlist named Road Trip is on the watch and was not put there by \
         this tool, so it is left as it is."
    );
    assert_eq!(plan["items"], json!([]));
}

#[tokio::test]
async fn retry_takes_up_a_playlist_whose_track_failed_and_writes_its_list_anew() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    let switches = watch.clone();
    let app = app_with(dir.path(), watch).await;
    switches.drop_next_send();

    post_body(&app, "/api/copy", json!({ "ids": [ROAD_TRIP] })).await;
    let first = wait_for_copy_end(&app).await;

    assert_eq!(first["playlists"][0]["list"], "written");
    assert_eq!(first["playlists"][0]["failed"], json!(["Rain Song"]));
    assert_eq!(
        first["playlists"][0]["line"],
        "1 of 4 tracks; 1 not found; 1 not copied. The playlist is on the watch."
    );

    let (code, retrying) = common::post_json(&app, "/api/copy/retry").await;
    let retried = wait_for_copy_end(&app).await;

    assert_eq!(code, 202, "{retrying}");
    assert_eq!(retried["playlists"][0]["id"], ROAD_TRIP);
    assert_eq!(retried["playlists"][0]["list"], "written");
    assert_eq!(retried["playlists"][0]["in_list"], 3);
    assert_eq!(retried["playlists"][0]["failed"], json!([]));
    let list = std::fs::read_to_string(dir.path().join("watch/Music/Road Trip.m3u8")).unwrap();
    assert_eq!(
        list,
        "0:/MUSIC/OTHER BAND/SECOND WIND/RAIN-2.MP3\r\n\
         0:/MUSIC/FIXTURE BAND/FIRST LIGHT/2.MP3\r\n\
         0:/MUSIC/OTHER BAND/SECOND WIND/RAIN-2.MP3\r\n"
    );
}
