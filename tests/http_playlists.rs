//! Tests at the HTTP API seam for showing playlists (spec PV1 to PV4, PL4):
//! playlists in the library listing with their counts and their state
//! against the watch, one playlist with its entries, the playlists on the
//! watch, and the playlist folders in the status. The app runs over the
//! filter library (see `common::filter_library`) with a playlist folder.

mod common;

use std::path::Path;

use common::{
    filter_library, get_json, listed_ids, post_body, start, start_with_watch, wait_for_scan,
    wait_for_watch,
};
use garmin_music_manager::App;
use garmin_music_manager::watch::simulated::SimulatedWatch;
use serde_json::json;

/// The filter library's dotfile with the playlist folder `share/Playlists`
/// holding `Road Trip.m3u8` (Rain Song, a file that is not there, Evening
/// Song, the episode) and `Evening.m3u` (Evening Song).
fn with_playlists(dir: &Path) -> String {
    let mut config = filter_library(dir);
    let playlists = dir.join("share/Playlists");
    common::put_text(
        &playlists,
        "Road Trip.m3u8",
        "#EXTM3U\n../Music/rain.mp3\n../Music/missing.mp3\n\
         ../Music/Band/First Light/2.mp3\n../Podcasts/Show/ep.mp3\n",
    );
    common::put_text(
        &playlists,
        "Evening.m3u",
        "../Music/Band/First Light/2.mp3\n",
    );
    config.push_str(&format!(
        "playlists = [{:?}]\n",
        playlists.to_str().unwrap()
    ));
    config
}

const ROAD_TRIP: &str = "playlist:Road Trip.m3u8";
const EVENING: &str = "playlist:Evening.m3u";

#[tokio::test]
async fn the_listing_gives_playlists_first_as_rows_of_their_own_with_their_counts() {
    let dir = tempfile::tempdir().unwrap();
    let app = start(dir.path(), &with_playlists(dir.path()));
    wait_for_scan(&app).await;

    let (code, body) = get_json(&app, "/api/library").await;

    assert_eq!(code, 200, "{body}");
    assert_eq!(
        body["units"][1],
        json!({
            "unit": "playlist",
            "id": ROAD_TRIP,
            "name": "Road Trip",
            "readable": true,
            "entries": 4,
            "tracks": 2,
            "tracks_on_watch": 0,
            "not_found": 1,
            "left_out": 1,
            "on_watch": "no",
            "list": "not_on_watch",
            "warning": null
        })
    );
    assert_eq!(
        listed_ids(&app, "/api/library").await,
        [
            EVENING,
            ROAD_TRIP,
            "music:Band/First Light",
            "music:rain.mp3",
            "podcast:Show",
            "audiobook:Book",
            "audiobook:Single.m4b",
        ]
    );
}

#[tokio::test]
async fn the_kind_filter_playlists_lists_only_playlists_and_the_other_kinds_none() {
    let dir = tempfile::tempdir().unwrap();
    let app = start(dir.path(), &with_playlists(dir.path()));
    wait_for_scan(&app).await;

    let cases: [(&str, &[&str]); 4] = [
        ("?kind=playlists", &[EVENING, ROAD_TRIP]),
        ("?kind=music", &["music:Band/First Light", "music:rain.mp3"]),
        ("?kind=podcasts", &["podcast:Show"]),
        (
            "?kind=audiobooks",
            &["audiobook:Book", "audiobook:Single.m4b"],
        ),
    ];
    for (query, expected) in cases {
        let uri = format!("/api/library{query}");
        assert_eq!(listed_ids(&app, &uri).await, expected, "{uri}");
    }
}

#[tokio::test]
async fn the_search_finds_a_playlist_by_its_name_without_regard_to_case() {
    let dir = tempfile::tempdir().unwrap();
    let app = start(dir.path(), &with_playlists(dir.path()));
    wait_for_scan(&app).await;

    let cases: [(&str, &[&str]); 3] = [
        ("trip%20ROAD", &[ROAD_TRIP]),
        ("road%20home", &[]),
        // The name only: Rain Song is in Road Trip, which is not listed.
        ("rain", &["music:rain.mp3"]),
    ];
    for (q, expected) in cases {
        let uri = format!("/api/library?q={q}");
        assert_eq!(listed_ids(&app, &uri).await, expected, "{uri}");
    }
}

#[tokio::test]
async fn with_a_listening_filter_playlists_are_not_listed() {
    let dir = tempfile::tempdir().unwrap();
    let app = start(dir.path(), &with_playlists(dir.path()));
    wait_for_scan(&app).await;

    let listed = listed_ids(&app, "/api/library?listening=new").await;

    assert_eq!(
        listed,
        ["podcast:Show", "audiobook:Book", "audiobook:Single.m4b"]
    );
}

/// The app over the library with playlists and a simulated watch of
/// 10,000,000 bytes in `dir/watch`; scanned and holding the watch. Gives
/// the app and the watch's switches.
async fn app_with_watch(dir: &Path) -> (App, SimulatedWatch) {
    let watch = SimulatedWatch::with_capacity(&dir.join("watch"), 10_000_000).unwrap();
    let app = start_with_watch(dir, &with_playlists(dir), watch.clone());
    wait_for_scan(&app).await;
    wait_for_watch(&app, "plugged_in").await;
    (app, watch)
}

/// Copies `ids` and waits until the copy is over (10 s at most).
async fn copy(app: &App, ids: &[&str]) -> serde_json::Value {
    let (code, started) = post_body(app, "/api/copy", json!({ "ids": ids })).await;
    assert_eq!(code, 202, "{started}");
    for _ in 0..1000 {
        let (_, copy) = get_json(app, "/api/copy").await;
        if copy["state"] != "running" {
            assert_eq!(copy["state"], "done", "{copy}");
            return copy;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("the copy did not end within 10 s");
}

/// The playlist `id` as the listing gives it.
async fn listed_playlist(app: &App, id: &str) -> serde_json::Value {
    let (code, body) = get_json(app, "/api/library?kind=playlists").await;
    assert_eq!(code, 200, "{body}");
    body["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["id"] == id)
        .unwrap_or_else(|| panic!("{id} is not listed: {body}"))
        .clone()
}

/// `on_watch`, `list` and `tracks_on_watch` of the listed playlist `id`.
async fn state_of(app: &App, id: &str) -> serde_json::Value {
    let listed = listed_playlist(app, id).await;
    json!([
        listed["on_watch"],
        listed["list"],
        listed["tracks_on_watch"]
    ])
}

#[tokio::test]
async fn a_copied_playlist_is_on_the_watch_and_changed_once_its_file_changes() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _watch) = app_with_watch(dir.path()).await;
    assert_eq!(
        state_of(&app, ROAD_TRIP).await,
        json!(["no", "not_on_watch", 0])
    );

    copy(&app, &[ROAD_TRIP]).await;

    assert_eq!(
        state_of(&app, ROAD_TRIP).await,
        json!(["yes", "on_watch", 2])
    );
    // Evening Song came with Road Trip; Evening's own list did not.
    assert_eq!(
        state_of(&app, EVENING).await,
        json!(["partly", "not_on_watch", 1])
    );
    common::put_text(
        &dir.path().join("share/Playlists"),
        "Road Trip.m3u8",
        "../Music/Band/First Light/2.mp3\n../Music/rain.mp3\n",
    );
    common::post_json(&app, "/api/library/rescan").await;
    common::wait_for_scans(&app, 2).await;

    assert_eq!(
        state_of(&app, ROAD_TRIP).await,
        json!(["partly", "changed", 2])
    );
}

#[tokio::test]
async fn the_place_filter_applies_to_playlists_through_whether_they_are_on_the_watch() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _watch) = app_with_watch(dir.path()).await;
    copy(&app, &[ROAD_TRIP]).await;

    let cases: [(&str, &[&str]); 3] = [
        ("everything", &[EVENING, ROAD_TRIP]),
        ("on_watch", &[EVENING, ROAD_TRIP]),
        ("not_on_watch", &[EVENING]),
    ];
    for (place, expected) in cases {
        let uri = format!("/api/library?kind=playlists&place={place}");
        assert_eq!(listed_ids(&app, &uri).await, expected, "{uri}");
    }
    let (_, nothing_yet) = get_json(&app, "/api/library?kind=playlists").await;
    assert_eq!(nothing_yet["not_in_library"], json!([]));
}

#[tokio::test]
async fn a_list_of_its_name_another_tool_put_on_the_watch_makes_the_name_taken() {
    let dir = tempfile::tempdir().unwrap();
    common::put_bytes(
        dir.path(),
        "watch/Music/Evening.m3u8",
        b"0:/MUSIC/SOMEONE/ELSE.MP3\r\n",
    );
    let (app, _watch) = app_with_watch(dir.path()).await;

    assert_eq!(
        state_of(&app, EVENING).await,
        json!(["no", "name_taken", 0])
    );
    assert_eq!(
        state_of(&app, ROAD_TRIP).await,
        json!(["no", "not_on_watch", 0])
    );
}

#[tokio::test]
async fn a_playlist_of_more_than_200_tracks_gets_the_warning_and_one_of_200_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = with_playlists(dir.path());
    let long = dir.path().join("share/Long");
    common::put_text(&long, "Long.m3u8", &"../Music/rain.mp3\n".repeat(201));
    common::put_text(&long, "Just.m3u8", &"../Music/rain.mp3\n".repeat(200));
    config = config.replace(
        "playlists = [",
        &format!("playlists = [{:?}, ", long.to_str().unwrap()),
    );
    let app = start(dir.path(), &config);
    wait_for_scan(&app).await;

    let long = listed_playlist(&app, "playlist:Long.m3u8").await;
    let just = listed_playlist(&app, "playlist:Just.m3u8").await;

    assert_eq!(long["tracks"], 201);
    assert_eq!(
        long["warning"],
        "This playlist has 201 tracks. Some watches are reported to freeze with more than \
         200 in one playlist."
    );
    assert_eq!(just["tracks"], 200);
    assert_eq!(just["warning"], json!(null));
}

#[tokio::test]
async fn a_playlist_file_that_cannot_be_read_is_listed_as_not_readable() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let config = with_playlists(dir.path());
    let locked = dir.path().join("share/Playlists/Evening.m3u");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&locked).is_ok() {
        // Run as a user who reads every file: nothing to check here.
        eprintln!("NOT RUN: this user can read a file with no read permission");
        return;
    }
    let app = start(dir.path(), &config);
    wait_for_scan(&app).await;

    let evening = listed_playlist(&app, EVENING).await;

    assert_eq!(evening["readable"], false);
    assert_eq!(evening["entries"], 0);
}

#[tokio::test]
async fn a_playlist_gives_its_entries_in_order_each_with_its_state() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _watch) = app_with_watch(dir.path()).await;
    copy(&app, &[EVENING]).await;

    let (code, body) = get_json(&app, "/api/library/playlist?id=playlist%3ARoad%20Trip.m3u8").await;

    assert_eq!(code, 200, "{body}");
    assert_eq!(
        body,
        json!({
            "id": ROAD_TRIP,
            "name": "Road Trip",
            "readable": true,
            "entries": [
                {
                    "entry": "track",
                    "id": "music:rain.mp3",
                    "title": "Rain Song",
                    "artist": "Other Band",
                    "album": "Second Wind",
                    "size": 1467,
                    "format": "mp3",
                    "needs_converting": false,
                    "on_watch": "no"
                },
                { "entry": "not_found", "written": "../Music/missing.mp3" },
                {
                    "entry": "track",
                    "id": "music:Band/First Light/2.mp3",
                    "title": "Evening Song",
                    "artist": "Fixture Band",
                    "album": "First Light",
                    "size": 1472,
                    "format": "mp3",
                    "needs_converting": false,
                    "on_watch": "yes"
                },
                { "entry": "left_out", "written": "../Podcasts/Show/ep.mp3", "kind": "podcast" }
            ]
        })
    );
}

#[tokio::test]
async fn an_unknown_playlist_id_is_not_found() {
    let dir = tempfile::tempdir().unwrap();
    let app = start(dir.path(), &with_playlists(dir.path()));
    wait_for_scan(&app).await;

    let (code, body) = get_json(&app, "/api/library/playlist?id=playlist%3ANone.m3u8").await;

    assert_eq!(code, 404, "{body}");
    assert_eq!(
        body,
        json!({ "error": "No playlist with id playlist:None.m3u8 in the library." })
    );
}

#[tokio::test]
async fn the_watch_files_give_the_playlists_on_the_watch_and_whether_this_tool_wrote_them() {
    let dir = tempfile::tempdir().unwrap();
    common::put(dir.path(), "watch/Music/Other/mixtape.ogg", "untagged.ogg");
    common::put_bytes(dir.path(), "watch/Music/Mixed.m3u", b"Other/mixtape.ogg\n");
    let (app, _watch) = app_with_watch(dir.path()).await;
    copy(&app, &[ROAD_TRIP]).await;

    let (code, body) = get_json(&app, "/api/watch/files").await;

    assert_eq!(code, 200, "{body}");
    assert_eq!(
        body["playlists"],
        json!([
            { "path": "Music/Mixed.m3u", "name": "Mixed", "tracks": 1, "readable": true, "ours": false },
            {
                "path": "Music/Road Trip.m3u8",
                "name": "Road Trip",
                "tracks": 2,
                "readable": true,
                "ours": true
            }
        ])
    );
    assert_eq!(body["music"].as_array().unwrap().len(), 3, "{body}");
}

#[tokio::test]
async fn the_status_lists_the_playlist_folders_with_whether_each_can_be_reached() {
    let dir = tempfile::tempdir().unwrap();
    let gone = dir.path().join("share/Gone");
    let config = with_playlists(dir.path()).replace(
        "playlists = [",
        &format!("playlists = [{:?}, ", gone.to_str().unwrap()),
    );
    let app = start(dir.path(), &config);

    let status = wait_for_scan(&app).await;

    assert_eq!(
        status["library"]["playlists"],
        json!([
            { "path": gone, "reachable": false },
            { "path": dir.path().join("share/Playlists"), "reachable": true }
        ])
    );
}

/// The app over the library with playlists, plus `Far.m3u8` naming
/// `share/Elsewhere/far.mp3` ("Far Song" by Far Band on "Away"), outside
/// every music folder; and a simulated watch holding `Music/Other/mixtape.ogg`,
/// which matches nothing in the library.
async fn app_with_a_track_outside(dir: &Path) -> App {
    let far = common::put(&dir.join("share"), "Elsewhere/far.mp3", "untagged.mp3");
    common::set_tags(&far, "Far Song", "Far Band", "Away");
    common::put_text(
        &dir.join("share/Playlists"),
        "Far.m3u8",
        "../Elsewhere/far.mp3\n",
    );
    common::put(dir, "watch/Music/Other/mixtape.ogg", "untagged.ogg");
    let (app, _watch) = app_with_watch(dir).await;
    app
}

/// The paths of the files the listing `uri` gives as not in the library.
async fn not_in_library(app: &App, uri: &str) -> Vec<String> {
    let (code, body) = get_json(app, uri).await;
    assert_eq!(code, 200, "{body}");
    body["not_in_library"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn a_track_copied_for_a_playlist_from_outside_the_music_folders_is_not_listed_as_not_in_the_library()
 {
    let dir = tempfile::tempdir().unwrap();
    let app = app_with_a_track_outside(dir.path()).await;
    copy(&app, &["playlist:Far.m3u8"]).await;

    for uri in [
        "/api/library",
        "/api/library?kind=music",
        "/api/library?q=far",
        "/api/library?place=on_watch",
    ] {
        let listed = not_in_library(&app, uri).await;
        assert!(
            !listed.iter().any(|p| p.contains("far.mp3")),
            "{uri}: {listed:?}"
        );
    }
    assert_eq!(
        not_in_library(&app, "/api/library").await,
        ["Music/Other/mixtape.ogg"]
    );
}

#[tokio::test]
async fn the_watch_files_give_a_track_copied_for_a_playlist_from_outside_the_music_folders_as_in_the_library()
 {
    let dir = tempfile::tempdir().unwrap();
    let app = app_with_a_track_outside(dir.path()).await;
    copy(&app, &["playlist:Far.m3u8"]).await;

    let (code, body) = get_json(&app, "/api/watch/files").await;

    assert_eq!(code, 200, "{body}");
    let in_library: Vec<(String, bool)> = body["music"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["path"].as_str().unwrap().to_string(),
                f["in_library"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        in_library,
        [
            ("Music/Far Band/Away/far.mp3".to_string(), true),
            ("Music/Other/mixtape.ogg".to_string(), false),
        ]
    );
}

#[tokio::test]
async fn a_file_on_the_watch_with_the_tags_of_a_playlists_track_from_outside_is_in_the_library() {
    let dir = tempfile::tempdir().unwrap();
    let on_watch = common::put(dir.path(), "watch/Music/Mine/far song.mp3", "untagged.mp3");
    common::set_tags(&on_watch, "Far Song", "Far Band", "Away");
    let app = app_with_a_track_outside(dir.path()).await;

    assert_eq!(
        not_in_library(&app, "/api/library").await,
        ["Music/Other/mixtape.ogg"]
    );
}
