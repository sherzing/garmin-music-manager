//! Tests at the HTTP API seam for the library filters (spec F1 to F5): kind,
//! place and listening, alone, together and with search.

mod common;

use common::{filter_library, listed_ids, start, start_with_watch, wait_for_scan, wait_for_watch};
use garmin_music_manager::store::Copied;
use garmin_music_manager::watch::simulated::SimulatedWatch;

#[tokio::test]
async fn the_kind_filter_lists_only_music_podcasts_or_audiobooks() {
    let dir = tempfile::tempdir().unwrap();
    let app = start(dir.path(), &filter_library(dir.path()));
    wait_for_scan(&app).await;

    let cases: [(&str, &[&str]); 5] = [
        (
            "",
            &[
                "music:Band/First Light",
                "music:rain.mp3",
                "podcast:Show",
                "audiobook:Book",
                "audiobook:Single.m4b",
            ],
        ),
        (
            "?kind=all",
            &[
                "music:Band/First Light",
                "music:rain.mp3",
                "podcast:Show",
                "audiobook:Book",
                "audiobook:Single.m4b",
            ],
        ),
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

/// The units a listing gives, each with the ids of its listed episodes:
/// `"podcast:Show [podcast:Show/ep.mp3]"`.
async fn listed(app: &garmin_music_manager::App, uri: &str) -> Vec<String> {
    let (status, body) = common::get_json(app, uri).await;
    assert_eq!(status, 200, "{uri}: {body}");
    body["units"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| {
            let id = u["id"].as_str().unwrap();
            match u["episodes"].as_array() {
                Some(episodes) => {
                    let ids: Vec<&str> =
                        episodes.iter().map(|e| e["id"].as_str().unwrap()).collect();
                    format!("{id} [{}]", ids.join(", "))
                }
                None => id.to_string(),
            }
        })
        .collect()
}

#[tokio::test]
async fn the_listening_filter_lists_episodes_and_books_by_state_and_hides_music() {
    let dir = tempfile::tempdir().unwrap();
    let app = start(dir.path(), &filter_library(dir.path()));
    wait_for_scan(&app).await;
    common::post_body(
        &app,
        "/api/listening/step",
        serde_json::json!({ "id": "podcast:Show/ep.mp3" }),
    )
    .await;
    common::post_body(
        &app,
        "/api/listening/set",
        serde_json::json!({ "ids": ["audiobook:Book"], "listening": "finished" }),
    )
    .await;

    let cases: [(&str, &[&str]); 3] = [
        (
            "new",
            &[
                "podcast:Show [podcast:Show/chat.mp3]",
                "audiobook:Single.m4b",
            ],
        ),
        (
            "not_finished",
            &[
                "podcast:Show [podcast:Show/ep.mp3, podcast:Show/chat.mp3]",
                "audiobook:Single.m4b",
            ],
        ),
        ("finished", &["audiobook:Book"]),
    ];
    for (listening, expected) in cases {
        let uri = format!("/api/library?listening={listening}");
        assert_eq!(listed(&app, &uri).await, expected, "{uri}");
    }
}

/// A simulated watch of 1,000,000 bytes in `dir/watch`.
fn simulated_watch(dir: &std::path::Path) -> SimulatedWatch {
    SimulatedWatch::with_capacity(&dir.join("watch"), 1_000_000).unwrap()
}

/// The unit with `id` from a listing.
async fn unit(app: &garmin_music_manager::App, uri: &str, id: &str) -> serde_json::Value {
    let (_, body) = common::get_json(app, uri).await;
    body["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["id"] == id)
        .unwrap_or_else(|| panic!("{id} not in {body}"))
        .clone()
}

#[tokio::test]
async fn a_watch_file_with_the_same_artist_album_and_title_puts_its_item_on_the_watch() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    // Under other names than in the library, so only the tags can match.
    common::put(watch.folder(), "Music/Some Folder/a.mp3", "morning.mp3");
    common::put(watch.folder(), "Podcasts/x/y.mp3", "episode.mp3");
    common::put(watch.folder(), "Audiobooks/b/c.m4b", "book.m4b");
    let app = start_with_watch(dir.path(), &filter_library(dir.path()), watch);
    wait_for_scan(&app).await;
    wait_for_watch(&app, "plugged_in").await;

    assert_eq!(
        listed(&app, "/api/library?place=on_watch").await,
        [
            "music:Band/First Light",
            "podcast:Show [podcast:Show/ep.mp3]",
            "audiobook:Book"
        ]
    );
    assert_eq!(
        listed(&app, "/api/library?place=not_on_watch").await,
        [
            "music:Band/First Light",
            "music:rain.mp3",
            "podcast:Show [podcast:Show/chat.mp3]",
            "audiobook:Single.m4b"
        ]
    );
    assert_eq!(listed(&app, "/api/library?place=everything").await.len(), 5);
    let album = unit(&app, "/api/library", "music:Band/First Light").await;
    assert_eq!(album["on_watch"], "partly");
    assert_eq!(album["tracks_on_watch"], 1);
    let track = unit(&app, "/api/library", "music:rain.mp3").await;
    assert_eq!(track["on_watch"], "no");
    let show = unit(&app, "/api/library", "podcast:Show").await;
    assert_eq!(show["on_watch"], "partly");
    assert_eq!(show["episodes"][0]["on_watch"], "yes");
    assert_eq!(show["episodes"][1]["on_watch"], "no");
    let book = unit(&app, "/api/library", "audiobook:Book").await;
    assert_eq!(book["on_watch"], "yes");
    assert_eq!(book["files_on_watch"], 1);
}

#[tokio::test]
async fn a_watch_file_without_tags_matches_by_normalised_file_name_and_size() {
    let dir = tempfile::tempdir().unwrap();
    let config = filter_library(dir.path());
    common::put(
        &dir.path().join("share"),
        "Music/night & day.mp3",
        "untagged.mp3",
    );
    let watch = simulated_watch(dir.path());
    // The same untagged files as in the library, under names that differ in
    // case and in the characters that are not letters or digits.
    common::put(watch.folder(), "Podcasts/Show/Chat.MP3", "untagged.mp3");
    common::put(watch.folder(), "Music/x/Night_Day.mp3", "untagged.mp3");
    // The same name as the single-file book, but another size.
    common::put(watch.folder(), "Audiobooks/Single.m4b", "untagged.mp3");
    let app = start_with_watch(dir.path(), &config, watch);
    wait_for_scan(&app).await;
    wait_for_watch(&app, "plugged_in").await;

    assert_eq!(
        listed(&app, "/api/library?place=on_watch").await,
        [
            "music:night & day.mp3",
            "podcast:Show [podcast:Show/chat.mp3]"
        ]
    );
}

#[tokio::test]
async fn a_file_the_copy_record_names_is_on_the_watch_while_it_is_still_there_and_after_a_restart()
{
    let dir = tempfile::tempdir().unwrap();
    let config = filter_library(dir.path());
    let watch = simulated_watch(dir.path());
    // No tags, and a name unlike the library's: only the record can match.
    common::put(watch.folder(), "Music/gmm/r1.mp3", "untagged.mp3");
    let watch_folder = watch.folder().to_path_buf();
    let app = start_with_watch(dir.path(), &config, watch);
    wait_for_scan(&app).await;
    wait_for_watch(&app, "plugged_in").await;

    let copied = |library_id: &str, watch_path: &str, size: u64| Copied {
        library_id: library_id.to_string(),
        watch_path: watch_path.to_string(),
        size,
        copied_at: 1_765_000_000,
    };
    app.store()
        .add_copied(&[
            copied("music:rain.mp3", "Music/gmm/r1.mp3", 1388),
            // Deleted from the watch since.
            copied("music:Band/First Light/1.mp3", "Music/gmm/gone.mp3", 1472),
            // Something else now has that path.
            copied("audiobook:Single.m4b", "Music/gmm/r1.mp3", 9999),
        ])
        .unwrap();

    assert_eq!(
        listed(&app, "/api/library?place=on_watch").await,
        ["music:rain.mp3"]
    );
    drop(app);
    let watch = SimulatedWatch::with_capacity(&watch_folder, 1_000_000).unwrap();
    let app = start_with_watch(dir.path(), &config, watch);
    wait_for_scan(&app).await;
    wait_for_watch(&app, "plugged_in").await;
    let mut listed_after_restart = Vec::new();
    for _ in 0..250 {
        listed_after_restart = listed(&app, "/api/library?place=on_watch").await;
        if !listed_after_restart.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(listed_after_restart, ["music:rain.mp3"]);
}

/// The paths of the watch files a listing gives as not in the library.
async fn not_in_library(app: &garmin_music_manager::App, uri: &str) -> Vec<String> {
    let (status, body) = common::get_json(app, uri).await;
    assert_eq!(status, 200, "{uri}: {body}");
    body["not_in_library"]
        .as_array()
        .unwrap_or_else(|| panic!("no not_in_library in {body}"))
        .iter()
        .map(|f| {
            format!(
                "{} {}",
                f["kind"].as_str().unwrap(),
                f["path"].as_str().unwrap()
            )
        })
        .collect()
}

#[tokio::test]
async fn watch_files_with_no_match_in_the_library_are_listed_as_not_in_the_library() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    common::put(watch.folder(), "Music/Some/a.mp3", "morning.mp3");
    common::put(watch.folder(), "Music/Foreign/mix.ogg", "untagged.ogg");
    common::put(watch.folder(), "Podcasts/Old/old.mp3", "untagged.mp3");
    let app = start_with_watch(dir.path(), &filter_library(dir.path()), watch);
    wait_for_scan(&app).await;
    wait_for_watch(&app, "plugged_in").await;

    let both = [
        "music Music/Foreign/mix.ogg",
        "podcast Podcasts/Old/old.mp3",
    ];
    assert_eq!(not_in_library(&app, "/api/library").await, both);
    assert_eq!(
        not_in_library(&app, "/api/library?place=on_watch").await,
        both
    );
    assert_eq!(
        not_in_library(&app, "/api/library?kind=podcasts").await,
        ["podcast Podcasts/Old/old.mp3"]
    );
    assert_eq!(
        not_in_library(&app, "/api/library?q=FOREIGN").await,
        ["music Music/Foreign/mix.ogg"]
    );
    let none: [&str; 0] = [];
    assert_eq!(
        not_in_library(&app, "/api/library?place=not_on_watch").await,
        none
    );
    assert_eq!(
        not_in_library(&app, "/api/library?listening=not_finished").await,
        none
    );

    let (_, files) = common::get_json(&app, "/api/watch/files").await;
    let in_library: Vec<(&str, bool)> = files["music"]
        .as_array()
        .unwrap()
        .iter()
        .chain(files["podcast"].as_array().unwrap())
        .map(|f| {
            (
                f["path"].as_str().unwrap(),
                f["in_library"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        in_library,
        [
            ("Music/Foreign/mix.ogg", false),
            ("Music/Some/a.mp3", true),
            ("Podcasts/Old/old.mp3", false)
        ]
    );
}

#[tokio::test]
async fn filters_combine_with_each_other_and_with_search() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    common::put(watch.folder(), "Music/Some Folder/a.mp3", "morning.mp3");
    common::put(watch.folder(), "Podcasts/x/y.mp3", "episode.mp3");
    common::put(watch.folder(), "Audiobooks/b/c.m4b", "book.m4b");
    let app = start_with_watch(dir.path(), &filter_library(dir.path()), watch);
    wait_for_scan(&app).await;
    wait_for_watch(&app, "plugged_in").await;
    common::post_body(
        &app,
        "/api/listening/step",
        serde_json::json!({ "id": "podcast:Show/ep.mp3" }),
    )
    .await;
    common::post_body(
        &app,
        "/api/listening/set",
        serde_json::json!({ "ids": ["audiobook:Book"], "listening": "finished" }),
    )
    .await;

    let cases: [(&str, &[&str]); 7] = [
        (
            "kind=podcasts&place=on_watch",
            &["podcast:Show [podcast:Show/ep.mp3]"],
        ),
        ("kind=audiobooks&listening=finished", &["audiobook:Book"]),
        ("kind=music&listening=new", &[]),
        (
            "place=not_on_watch&listening=not_finished",
            &[
                "podcast:Show [podcast:Show/chat.mp3]",
                "audiobook:Single.m4b",
            ],
        ),
        (
            "place=on_watch&listening=not_finished",
            &["podcast:Show [podcast:Show/ep.mp3]"],
        ),
        (
            "q=fixture&place=on_watch",
            &[
                "music:Band/First Light",
                "podcast:Show [podcast:Show/ep.mp3]",
                "audiobook:Book",
            ],
        ),
        ("q=morning&place=not_on_watch", &[]),
    ];
    for (query, expected) in cases {
        let uri = format!("/api/library?{query}");
        assert_eq!(listed(&app, &uri).await, expected, "{uri}");
    }
    let album = unit(
        &app,
        "/api/library?q=song&place=not_on_watch",
        "music:Band/First Light",
    )
    .await;
    let tracks: Vec<(&str, &str)> = album["matching_tracks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| (t["id"].as_str().unwrap(), t["on_watch"].as_str().unwrap()))
        .collect();
    assert_eq!(tracks, [("music:Band/First Light/2.mp3", "no")]);
}
