//! Tests at the HTTP API seam for the library: the app is started from a
//! config file over a fixture library, and checked through HTTP responses.

mod common;

use common::{get_json, library_config, put, start, wait_for_scan};
use serde_json::json;

#[tokio::test]
async fn the_library_lists_albums_loose_tracks_shows_with_episodes_and_books() {
    let dir = tempfile::tempdir().unwrap();
    let share = dir.path().join("share");
    put(&share, "Music/Band/First Light/1.mp3", "morning.mp3");
    put(&share, "Music/Band/First Light/2.flac", "tagged.flac");
    put(&share, "Music/rain.mp3", "rain.mp3");
    let episode = put(&share, "Podcasts/Show/ep.mp3", "episode.mp3");
    common::set_modified(&episode, 1_760_000_000);
    put(&share, "Books/Book/01.m4b", "book.m4b");
    let app = start(
        dir.path(),
        &library_config(
            Some(&share.join("Music")),
            Some(&share.join("Podcasts")),
            Some(&share.join("Books")),
        ),
    );
    wait_for_scan(&app).await;

    let (status, body) = get_json(&app, "/api/library").await;

    assert_eq!(status, 200);
    assert_eq!(
        body["units"],
        json!([
            {
                "unit": "album", "id": "music:Band/First Light", "kind": "music",
                "name": "First Light", "artist": "Fixture Band", "artists_mixed": false,
                "tracks": 2, "size": 1472 + 12068, "needs_converting": true,
                "on_watch": "no", "tracks_on_watch": 0
            },
            {
                "unit": "track", "id": "music:rain.mp3", "kind": "music",
                "title": "Rain Song", "artist": "Other Band", "album": "Second Wind",
                "size": 1467, "format": "mp3", "needs_converting": false,
                "on_watch": "no"
            },
            {
                "unit": "show", "id": "podcast:Show", "kind": "podcast", "name": "Fixture Show",
                "on_watch": "no",
                "episodes": [{
                    "id": "podcast:Show/ep.mp3", "title": "Episode One", "modified": 1_760_000_000,
                    "size": 1459, "format": "mp3", "needs_converting": false,
                    "on_watch": "no", "listening": "new"
                }]
            },
            {
                "unit": "book", "id": "audiobook:Book", "kind": "audiobook",
                "title": "Fixture Book", "author": "Fixture Author", "authors_mixed": false,
                "files": 1, "size": 3384, "needs_converting": false,
                "on_watch": "no", "files_on_watch": 0, "listening": "new"
            }
        ])
    );
}

#[tokio::test]
async fn an_albums_tracks_come_from_a_second_call_each_with_its_own_id() {
    let dir = tempfile::tempdir().unwrap();
    let music = dir.path().join("Music");
    put(&music, "Band/First Light/b.mp3", "morning.mp3");
    put(&music, "Band/First Light/a.flac", "tagged.flac");
    let app = start(dir.path(), &library_config(Some(&music), None, None));
    wait_for_scan(&app).await;

    let (status, body) = get_json(&app, "/api/library/album?id=music%3ABand%2FFirst%20Light").await;

    assert_eq!(status, 200);
    assert_eq!(
        body,
        json!({
            "id": "music:Band/First Light", "name": "First Light", "artist": "Fixture Band",
            "artists_mixed": false,
            "tracks": [
                {
                    "id": "music:Band/First Light/b.mp3", "title": "Morning Song",
                    "artist": "Fixture Band", "number": 1, "disc": null,
                    "size": 1472, "format": "mp3", "needs_converting": false,
                    "on_watch": "no"
                },
                {
                    "id": "music:Band/First Light/a.flac", "title": "Flac Song",
                    "artist": "Fixture Band", "number": null, "disc": null,
                    "size": 12068, "format": "flac", "needs_converting": true,
                    "on_watch": "no"
                }
            ]
        })
    );
    let (missing, body) = get_json(&app, "/api/library/album?id=music%3ANo%20Such%20Album").await;
    assert_eq!(missing, 404);
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .contains("music:No Such Album")
    );
}

/// A music, podcast and audiobook folder with one of each pick unit:
/// album "First Light" by Fixture Band (Morning Song, Evening Song), loose
/// track Rain Song by Other Band from Second Wind, show Fixture Show
/// (Episode One, an untagged "chat"), book Fixture Book by Fixture Author.
fn small_library(dir: &std::path::Path) -> garmin_music_manager::App {
    let share = dir.join("share");
    put(&share, "Music/Band/First Light/1.mp3", "morning.mp3");
    put(&share, "Music/Band/First Light/2.mp3", "evening.mp3");
    put(&share, "Music/rain.mp3", "rain.mp3");
    put(&share, "Podcasts/Show/ep.mp3", "episode.mp3");
    put(&share, "Podcasts/Show/chat.mp3", "untagged.mp3");
    put(&share, "Books/Book/01.m4b", "book.m4b");
    start(
        dir,
        &library_config(
            Some(&share.join("Music")),
            Some(&share.join("Podcasts")),
            Some(&share.join("Books")),
        ),
    )
}

async fn search_ids(app: &garmin_music_manager::App, query: &str) -> Vec<String> {
    let uri = format!("/api/library?q={}", query.replace(' ', "%20"));
    let (status, body) = get_json(app, &uri).await;
    assert_eq!(status, 200, "{query}");
    body["units"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| u["id"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn search_ignores_case_and_matches_every_word_against_title_artist_album_show_and_author() {
    let dir = tempfile::tempdir().unwrap();
    let app = small_library(dir.path());
    wait_for_scan(&app).await;

    let cases: [(&str, &[&str]); 9] = [
        ("FIXTURE band", &["music:Band/First Light"]),
        ("rain OTHER", &["music:rain.mp3"]),
        ("second wind", &["music:rain.mp3"]),
        ("fixture show", &["podcast:Show"]),
        ("episode one", &["podcast:Show"]),
        ("Fixture Author", &["audiobook:Book"]),
        ("evening", &["music:Band/First Light"]),
        ("morning rain", &[]),
        (
            "fixture",
            &["music:Band/First Light", "podcast:Show", "audiobook:Book"],
        ),
    ];
    for (query, expected) in cases {
        assert_eq!(search_ids(&app, query).await, expected, "query {query:?}");
    }
}

#[tokio::test]
async fn a_search_that_matches_tracks_or_episodes_returns_their_unit_with_just_those() {
    let dir = tempfile::tempdir().unwrap();
    let app = small_library(dir.path());
    wait_for_scan(&app).await;

    let (_, body) = get_json(&app, "/api/library?q=morning%20first").await;
    let units = body["units"].as_array().unwrap();
    assert_eq!(units.len(), 1);
    assert_eq!(units[0]["id"], "music:Band/First Light");
    let matching: Vec<&str> = units[0]["matching_tracks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(matching, ["music:Band/First Light/1.mp3"]);

    let (_, body) = get_json(&app, "/api/library?q=CHAT").await;
    let units = body["units"].as_array().unwrap();
    assert_eq!(units.len(), 1);
    let episodes: Vec<&str> = units[0]["episodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["title"].as_str().unwrap())
        .collect();
    assert_eq!(episodes, ["chat"]);

    let (_, body) = get_json(&app, "/api/library?q=fixture%20show").await;
    assert_eq!(body["units"][0]["episodes"].as_array().unwrap().len(), 2);
    assert!(body["units"][0].get("matching_tracks").is_none());
}

async fn post(app: &garmin_music_manager::App, uri: &str) -> (u16, serde_json::Value) {
    let (status, body) = common::post_json(app, uri).await;
    (status.as_u16(), body)
}

#[tokio::test]
async fn the_status_reports_scan_progress_and_a_rescan_reads_only_changed_files() {
    let dir = tempfile::tempdir().unwrap();
    let app = small_library(dir.path());

    let status = wait_for_scan(&app).await;
    assert_eq!(status["scan"]["files_found"], 6);
    assert_eq!(status["scan"]["files_read"], 6);

    put(&dir.path().join("share"), "Music/new.mp3", "untagged.mp3");
    let (accepted, _) = post(&app, "/api/library/rescan").await;
    assert_eq!(accepted, 202);
    let status = common::wait_for_scans(&app, 2).await;
    assert_eq!(status["scan"]["files_found"], 7);
    assert_eq!(status["scan"]["files_read"], 1);
    let ids = search_ids(&app, "new").await;
    assert_eq!(ids, ["music:new.mp3"]);
}

#[tokio::test]
async fn an_unreachable_folder_is_reported_while_the_rest_lists_and_retry_picks_it_up() {
    let dir = tempfile::tempdir().unwrap();
    let music = dir.path().join("Music");
    put(&music, "rain.mp3", "rain.mp3");
    let share = dir.path().join("share not mounted");
    let podcasts = share.join("Podcasts");
    let app = start(
        dir.path(),
        &library_config(Some(&music), Some(&podcasts), None),
    );

    let status = wait_for_scan(&app).await;

    assert_eq!(
        status["library"]["podcasts"],
        json!([{ "path": podcasts.to_str().unwrap(), "reachable": false }])
    );
    assert_eq!(status["library"]["music"][0]["reachable"], true);
    assert_eq!(search_ids(&app, "").await, ["music:rain.mp3"]);

    put(&podcasts, "Show/ep.mp3", "episode.mp3");
    post(&app, "/api/library/rescan").await;
    let status = common::wait_for_scans(&app, 2).await;

    assert_eq!(status["library"]["podcasts"][0]["reachable"], true);
    assert_eq!(
        search_ids(&app, "").await,
        ["music:rain.mp3", "podcast:Show"]
    );
}

#[tokio::test]
async fn an_unknown_key_in_the_dotfile_is_an_error_that_names_the_key() {
    for (text, key) in [
        ("[library]\npodcast = [\"/x\"]\n", "podcast"),
        ("[server]\nadress = \"127.0.0.1\"\n", "adress"),
        ("[libary]\nmusic = []\n", "libary"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        std::fs::write(&config, text).unwrap();

        let result = garmin_music_manager::App::with_places(
            &config,
            garmin_music_manager::watch::NoWatch,
            common::places(dir.path()),
        );

        let error = match result {
            Ok(_) => panic!("{key} was accepted"),
            Err(error) => error.to_string(),
        };
        assert!(error.contains(key), "{key}: {error}");
        assert!(error.contains("unknown"), "{key}: {error}");
    }
}

#[tokio::test]
async fn a_leading_tilde_in_a_library_folder_is_the_home_folder() {
    let dir = tempfile::tempdir().unwrap();
    let home = common::places(dir.path()).home.unwrap();
    put(&home.join("Music"), "rain.mp3", "rain.mp3");
    let app = start(dir.path(), "[library]\nmusic = [\"~/Music\"]\n");

    let status = wait_for_scan(&app).await;

    assert_eq!(
        status["library"]["music"],
        json!([{ "path": home.join("Music").to_str().unwrap(), "reachable": true }])
    );
    assert_eq!(search_ids(&app, "rain").await, ["music:rain.mp3"]);
}

/// A file that hangs whoever opens it for reading, like a file on a network
/// share that has gone away, until `release` is called.
struct HangingFile(std::path::PathBuf);

impl HangingFile {
    fn new(path: std::path::PathBuf) -> HangingFile {
        let made = std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap();
        assert!(made.success());
        HangingFile(path)
    }

    /// Lets the reader go on: it sees an empty file.
    fn release(&self) {
        let path = self.0.clone();
        std::thread::spawn(move || drop(std::fs::OpenOptions::new().write(true).open(path)));
    }
}

#[tokio::test]
async fn a_later_start_shows_the_last_scan_at_once_and_answers_while_a_folder_hangs() {
    let dir = tempfile::tempdir().unwrap();
    let music = dir.path().join("Music");
    let podcasts = dir.path().join("Podcasts");
    put(&music, "rain.mp3", "rain.mp3");
    put(&podcasts, "Show/ep.mp3", "episode.mp3");
    let config = library_config(Some(&music), Some(&podcasts), None);
    let first = start(dir.path(), &config);
    wait_for_scan(&first).await;
    drop(first);
    let hanging = HangingFile::new(music.join("hang.mp3"));
    put(&podcasts, "Other/ep.mp3", "untagged.mp3");
    // Holds the podcasts folder too until the cached listing is checked, so
    // its rescan cannot finish first.
    let podcasts_held = HangingFile::new(podcasts.join("Other/held.mp3"));

    let app = start(dir.path(), &config);

    assert_eq!(
        search_ids(&app, "").await,
        ["music:rain.mp3", "podcast:Show"],
        "the last scan is not shown at once"
    );
    podcasts_held.release();
    let mut podcasts_done = false;
    for _ in 0..250 {
        let started = std::time::Instant::now();
        let (_, status) = get_json(&app, "/api/status").await;
        let (_, _) = get_json(&app, "/api/library").await;
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        assert_eq!(status["scan"]["running"], true);
        if status["scan"]["folders_done"] == 1 {
            podcasts_done = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(
        podcasts_done,
        "the podcasts folder waited for the music folder"
    );
    assert_eq!(
        search_ids(&app, "").await,
        ["music:rain.mp3", "podcast:Other", "podcast:Show"]
    );

    hanging.release();
    wait_for_scan(&app).await;
    assert_eq!(
        search_ids(&app, "").await,
        [
            "music:hang.mp3",
            "music:rain.mp3",
            "podcast:Other",
            "podcast:Show"
        ]
    );
    let cache = dir.path().join("cache").join("garmin-music-manager");
    assert_eq!(
        std::fs::read_dir(&cache).unwrap().count(),
        1,
        "one index file"
    );
}
