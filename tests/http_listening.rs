//! Tests at the HTTP API seam for the listening state (spec S1, S2): every
//! episode and book is new, started or finished, kept next to the library.

mod common;

use common::{filter_library, get_json, post_body, start, wait_for_scan};
use garmin_music_manager::App;
use serde_json::json;

/// The listening state the listing gives for an episode of the show, or a
/// book.
async fn listening_of(app: &App, id: &str) -> serde_json::Value {
    let (_, body) = get_json(app, "/api/library").await;
    for unit in body["units"].as_array().unwrap() {
        if unit["id"] == id {
            return unit["listening"].clone();
        }
        for episode in unit["episodes"].as_array().into_iter().flatten() {
            if episode["id"] == id {
                return episode["listening"].clone();
            }
        }
    }
    panic!("{id} is not listed: {body}");
}

#[tokio::test]
async fn one_call_steps_an_episode_or_book_from_new_to_started_to_finished_and_back_to_new() {
    let dir = tempfile::tempdir().unwrap();
    let app = start(dir.path(), &filter_library(dir.path()));
    wait_for_scan(&app).await;

    for id in ["podcast:Show/ep.mp3", "audiobook:Book"] {
        assert_eq!(listening_of(&app, id).await, "new", "{id}");
        for expected in ["started", "finished", "new"] {
            let (status, body) = post_body(&app, "/api/listening/step", json!({ "id": id })).await;
            assert_eq!(status, 200, "{body}");
            assert_eq!(body, json!({ "id": id, "listening": expected }));
            assert_eq!(listening_of(&app, id).await, expected, "{id}");
        }
    }
    assert_eq!(listening_of(&app, "podcast:Show/chat.mp3").await, "new");
}

#[tokio::test]
async fn one_call_sets_a_state_for_several_episodes_and_books_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let app = start(dir.path(), &filter_library(dir.path()));
    wait_for_scan(&app).await;
    let picked = [
        "podcast:Show/ep.mp3",
        "podcast:Show/chat.mp3",
        "audiobook:Book",
    ];

    let (status, body) = post_body(
        &app,
        "/api/listening/set",
        json!({ "ids": picked, "listening": "finished" }),
    )
    .await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body,
        json!({ "listening": {
            "podcast:Show/ep.mp3": "finished",
            "podcast:Show/chat.mp3": "finished",
            "audiobook:Book": "finished",
        }})
    );
    for id in picked {
        assert_eq!(listening_of(&app, id).await, "finished", "{id}");
    }
    assert_eq!(listening_of(&app, "audiobook:Single.m4b").await, "new");

    post_body(
        &app,
        "/api/listening/set",
        json!({ "ids": ["podcast:Show/chat.mp3"], "listening": "new" }),
    )
    .await;
    assert_eq!(listening_of(&app, "podcast:Show/chat.mp3").await, "new");
}

#[tokio::test]
async fn music_and_unknown_ids_are_refused_and_nothing_of_that_call_changes() {
    let dir = tempfile::tempdir().unwrap();
    let app = start(dir.path(), &filter_library(dir.path()));
    wait_for_scan(&app).await;

    let (status, body) = post_body(
        &app,
        "/api/listening/set",
        json!({ "ids": ["audiobook:Book", "music:rain.mp3"], "listening": "started" }),
    )
    .await;
    assert_eq!(status, 400);
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .contains("music has no listening state"),
        "{body}"
    );
    assert_eq!(listening_of(&app, "audiobook:Book").await, "new");

    let (status, _) = post_body(
        &app,
        "/api/listening/step",
        json!({ "id": "podcast:No Such" }),
    )
    .await;
    assert_eq!(status, 404);
    let (status, _) = post_body(
        &app,
        "/api/listening/step",
        json!({ "id": "music:Band/First Light" }),
    )
    .await;
    assert_eq!(status, 400);
}

/// Waits until the listing gives `expected` for `id`: the kept state is read
/// in the background at start.
async fn wait_for_listening(app: &App, id: &str, expected: &str) {
    let mut last = serde_json::Value::Null;
    for _ in 0..250 {
        last = listening_of(app, id).await;
        if last == expected {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("{id} did not become {expected} within 5 s; last: {last}");
}

#[tokio::test]
async fn the_listening_state_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let config = filter_library(dir.path());
    let app = start(dir.path(), &config);
    wait_for_scan(&app).await;
    post_body(
        &app,
        "/api/listening/step",
        json!({ "id": "podcast:Show/ep.mp3" }),
    )
    .await;
    post_body(
        &app,
        "/api/listening/set",
        json!({ "ids": ["audiobook:Book"], "listening": "finished" }),
    )
    .await;
    drop(app);

    let app = start(dir.path(), &config);
    wait_for_scan(&app).await;

    wait_for_listening(&app, "podcast:Show/ep.mp3", "started").await;
    wait_for_listening(&app, "audiobook:Book", "finished").await;
    assert_eq!(listening_of(&app, "podcast:Show/chat.mp3").await, "new");
}

#[cfg(unix)]
#[tokio::test]
async fn a_second_computer_that_mounts_the_library_elsewhere_sees_the_same_state() {
    let dir = tempfile::tempdir().unwrap();
    let first_computer = dir.path().join("first");
    let app = start(&first_computer, &filter_library(&first_computer));
    wait_for_scan(&app).await;
    post_body(
        &app,
        "/api/listening/step",
        json!({ "id": "podcast:Show/ep.mp3" }),
    )
    .await;
    post_body(
        &app,
        "/api/listening/set",
        json!({ "ids": ["audiobook:Book"], "listening": "finished" }),
    )
    .await;
    // The second computer reaches the same share through another path, and
    // has its own home and cache folders.
    let second_computer = dir.path().join("second");
    let mount = second_computer.join("mnt").join("nas");
    std::fs::create_dir_all(mount.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(first_computer.join("share"), &mount).unwrap();
    let config = common::library_config(
        Some(&mount.join("Music")),
        Some(&mount.join("Podcasts")),
        Some(&mount.join("Books")),
    );

    let second = start(&second_computer, &config);
    wait_for_scan(&second).await;

    wait_for_listening(&second, "podcast:Show/ep.mp3", "started").await;
    wait_for_listening(&second, "audiobook:Book", "finished").await;
    post_body(
        &second,
        "/api/listening/step",
        json!({ "id": "podcast:Show/chat.mp3" }),
    )
    .await;
    post_body(
        &app,
        "/api/listening/step",
        json!({ "id": "audiobook:Single.m4b" }),
    )
    .await;
    drop((app, second));
    let again = start(&first_computer, &filter_library(&first_computer));
    wait_for_scan(&again).await;
    wait_for_listening(&again, "audiobook:Single.m4b", "started").await;
    wait_for_listening(&again, "podcast:Show/chat.mp3", "started").await;
    wait_for_listening(&again, "podcast:Show/ep.mp3", "started").await;
}

#[tokio::test]
async fn with_a_library_that_cannot_be_written_the_state_is_kept_in_the_config_folder_and_the_status_says_so()
 {
    let dir = tempfile::tempdir().unwrap();
    let config = filter_library(dir.path());
    // A file where the state folder would go: nobody, not even root, can
    // make the folder there, as on a read-only share.
    common::put_text(
        &dir.path().join("share/Music"),
        ".garmin-music-manager",
        "x",
    );
    let app = start(dir.path(), &config);
    wait_for_scan(&app).await;

    let (stepped, _) = post_body(
        &app,
        "/api/listening/step",
        json!({ "id": "podcast:Show/ep.mp3" }),
    )
    .await;

    assert_eq!(stepped, 200);
    let (_, status) = get_json(&app, "/api/status").await;
    let kept_in = dir
        .path()
        .join("home/.config/garmin-music-manager/state.json");
    assert_eq!(
        status["state_file"]["path"],
        kept_in.to_str().unwrap(),
        "{status}"
    );
    assert_eq!(status["state_file"]["in_library"], false);
    let note = status["state_file"]["note"].as_str().unwrap();
    assert!(note.contains("this computer only"), "{note}");
    drop(app);
    let app = start(dir.path(), &config);
    wait_for_scan(&app).await;
    wait_for_listening(&app, "podcast:Show/ep.mp3", "started").await;
    let (_, status) = get_json(&app, "/api/status").await;
    assert_eq!(status["state_file"]["in_library"], false);
}

#[tokio::test]
async fn with_no_music_folder_the_state_is_kept_in_the_config_folder() {
    let dir = tempfile::tempdir().unwrap();
    let share = dir.path().join("share");
    put_episode(&share);
    let config = common::library_config(None, Some(&share.join("Podcasts")), None);
    let app = start(dir.path(), &config);
    wait_for_scan(&app).await;

    post_body(
        &app,
        "/api/listening/step",
        json!({ "id": "podcast:Show/ep.mp3" }),
    )
    .await;

    let (_, status) = get_json(&app, "/api/status").await;
    assert_eq!(status["state_file"]["in_library"], false, "{status}");
    assert!(
        status["state_file"]["note"]
            .as_str()
            .unwrap()
            .contains("no music folder")
    );
    drop(app);
    let app = start(dir.path(), &config);
    wait_for_scan(&app).await;
    wait_for_listening(&app, "podcast:Show/ep.mp3", "started").await;
}

fn put_episode(share: &std::path::Path) {
    common::put(share, "Podcasts/Show/ep.mp3", "episode.mp3");
}

#[cfg(unix)]
#[tokio::test]
async fn a_read_only_music_folder_moves_the_state_to_the_config_folder_at_the_first_change() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let config = filter_library(dir.path());
    let music = dir.path().join("share/Music");
    std::fs::set_permissions(&music, std::fs::Permissions::from_mode(0o555)).unwrap();
    if std::fs::write(music.join("probe"), "x").is_ok() {
        eprintln!("skipped: running as a user that can write into a read-only folder");
        return;
    }
    let app = start(dir.path(), &config);
    wait_for_scan(&app).await;

    let (stepped, body) = post_body(
        &app,
        "/api/listening/step",
        json!({ "id": "audiobook:Book" }),
    )
    .await;

    std::fs::set_permissions(&music, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(stepped, 200, "{body}");
    assert_eq!(listening_of(&app, "audiobook:Book").await, "started");
    let (_, status) = get_json(&app, "/api/status").await;
    assert_eq!(status["state_file"]["in_library"], false, "{status}");
    assert!(!music.join(".garmin-music-manager").exists());
}
