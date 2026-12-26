//! Tests at the HTTP API seam for the watch: the app is started with a
//! simulated watch (or none) and checked through HTTP responses, the way the
//! UI sees it.

mod common;

use std::path::Path;
use std::time::Duration;

use common::{put, start_with_watch, wait_for_watch};
use garmin_music_manager::App;
use garmin_music_manager::watch::simulated::SimulatedWatch;
use garmin_music_manager::watch::{NoWatch, WatchTiming};
use serde_json::json;

/// How many things to check the app names when it finds no watch: the two
/// of spec W3 and, on a Mac, the system's question to allow the accessory.
fn checks_for_no_watch() -> usize {
    if cfg!(target_os = "macos") { 3 } else { 2 }
}

#[tokio::test]
async fn with_no_watch_the_status_says_so_and_names_the_things_to_check() {
    let dir = tempfile::tempdir().unwrap();
    let app = start_with_watch(dir.path(), "", NoWatch);

    let watch = wait_for_watch(&app, "none").await;

    assert_eq!(watch["simulated"], false);
    assert_eq!(watch["message"], "No watch found.");
    let checks = watch["checks"].as_array().unwrap();
    assert_eq!(checks.len(), checks_for_no_watch(), "{checks:?}");
    if cfg!(target_os = "macos") {
        assert!(
            checks[2]
                .as_str()
                .unwrap()
                .contains("asks to allow the accessory"),
            "{checks:?}"
        );
    }
    assert!(
        checks[0].as_str().unwrap().contains("data cable"),
        "{checks:?}"
    );
    assert!(
        checks[1].as_str().unwrap().contains("USB Mode"),
        "{checks:?}"
    );
    assert!(checks[1].as_str().unwrap().contains("MTP"), "{checks:?}");
    // Where the setting is, as Garmin's manual has it.
    assert!(
        checks[1]
            .as_str()
            .unwrap()
            .contains("(Watch Settings > System > Advanced > USB Mode)"),
        "{checks:?}"
    );
}

/// A simulated watch of 1,000,000 bytes in `dir/watch`.
fn simulated_watch(dir: &Path) -> SimulatedWatch {
    SimulatedWatch::with_capacity(&dir.join("watch"), 1_000_000).unwrap()
}

/// Three audio files and a picture, put on the watch by another tool.
fn put_files_of_another_tool(watch: &SimulatedWatch) {
    let folder = watch.folder();
    put(folder, "Music/Band/First Light/morning.mp3", "morning.mp3");
    put(folder, "Podcasts/Show/episode.mp3", "episode.mp3");
    put(folder, "Audiobooks/Book/book.m4b", "book.m4b");
    common::put_text(folder, "Music/Band/First Light/cover.jpg", "x");
}

#[tokio::test]
async fn a_plugged_in_watch_shows_its_name_used_and_free_space_and_its_audio_file_count() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    put_files_of_another_tool(&watch);
    let identity_file = std::fs::metadata(watch.folder().join("GARMIN/GarminDevice.xml"))
        .unwrap()
        .len();
    let app = start_with_watch(dir.path(), "", watch);

    let status = wait_for_watch(&app, "plugged_in").await;

    let used = 1472 + 1459 + 3384 + 1 + identity_file;
    assert_eq!(
        status,
        json!({
            "state": "plugged_in", "simulated": true, "name": "Simulated watch",
            "capacity": 1_000_000, "used": used, "free": 1_000_000 - used,
            "audio_files": 3, "unreadable_folders": [],
        })
    );
}

#[tokio::test]
async fn the_files_on_the_watch_are_listed_by_kind_with_tags_including_those_another_tool_put_there()
 {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    put_files_of_another_tool(&watch);
    let episode = watch.folder().join("Podcasts/Show/episode.mp3");
    common::set_modified(&episode, 1_760_000_000);
    let untagged = put(watch.folder(), "Music/untagged.mp3", "untagged.mp3");
    common::set_modified(&untagged, 1_750_000_000);
    common::set_modified(
        &watch.folder().join("Music/Band/First Light/morning.mp3"),
        1_740_000_000,
    );
    let app = start_with_watch(dir.path(), "", watch);
    wait_for_watch(&app, "plugged_in").await;

    let (status, body) = common::get_json(&app, "/api/watch/files").await;

    assert_eq!(status, 200);
    assert_eq!(body["state"], "plugged_in");
    assert_eq!(
        body["music"],
        json!([
            {
                "kind": "music", "path": "Music/Band/First Light/morning.mp3", "size": 1472,
                "modified": 1_740_000_000,
                "title": "Morning Song", "artist": "Fixture Band", "album": "First Light",
                "in_library": false,
            },
            {
                "kind": "music", "path": "Music/untagged.mp3",
                "size": 1388, "modified": 1_750_000_000,
                "title": null, "artist": null, "album": null,
                "in_library": false,
            },
        ])
    );
    assert_eq!(
        body["podcast"],
        json!([{
            "kind": "podcast", "path": "Podcasts/Show/episode.mp3", "size": 1459,
            "modified": 1_760_000_000,
            "title": "Episode One", "artist": "Fixture Host", "album": "Fixture Show",
            "in_library": false,
        }])
    );
    assert_eq!(body["audiobook"][0]["path"], "Audiobooks/Book/book.m4b");
    assert_eq!(body["audiobook"][0]["title"], "Chapter One");
    assert_eq!(body["audiobook"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_folder_the_watch_cannot_list_is_named_and_everything_else_on_the_watch_is_shown() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    put_files_of_another_tool(&watch);
    put(watch.folder(), "Music/Broken/rain.mp3", "rain.mp3");
    watch.refuse_to_list("Music/Broken");
    let app = start_with_watch(dir.path(), "", watch);

    let status = wait_for_watch(&app, "plugged_in").await;
    let (_, files) = common::get_json(&app, "/api/watch/files").await;

    assert_eq!(status["audio_files"], 3);
    assert_eq!(status["unreadable_folders"], json!(["Music/Broken"]));
    assert_eq!(files["state"], "plugged_in");
    assert_eq!(files["unreadable_folders"], json!(["Music/Broken"]));
    let music: Vec<&str> = files["music"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert_eq!(music, ["Music/Band/First Light/morning.mp3"]);
    assert_eq!(files["podcast"].as_array().unwrap().len(), 1);
    assert_eq!(files["audiobook"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_watch_held_by_another_program_is_reported_with_retry_and_retry_takes_it_once_free() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    watch.hold_elsewhere(true);
    let switches = watch.clone();
    let config = dir.path().join("config.toml");
    std::fs::write(&config, "").unwrap();
    // Looks once at the start, then only when asked to.
    let timing = WatchTiming {
        poll: Duration::from_secs(3600),
        ..common::fast_watch_timing()
    };
    let app = App::with_timing(&config, watch, common::places(dir.path()), timing).unwrap();

    let held = wait_for_watch(&app, "held").await;

    assert_eq!(held["retry"], "/api/watch/retry");
    let message = held["message"].as_str().unwrap();
    assert!(
        message.contains("Another program holds the watch"),
        "{message}"
    );
    switches.hold_elsewhere(false);
    let (status, _) = common::post_json(&app, "/api/watch/retry").await;
    assert_eq!(status, 202);
    wait_for_watch(&app, "plugged_in").await;
}

#[tokio::test]
async fn a_watch_not_offering_its_storage_is_reported_with_what_to_do_on_the_watch_and_a_wake() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    watch.not_offering_until_woken();
    let app = start_with_watch(dir.path(), "", watch);

    let status = wait_for_watch(&app, "not_offering").await;

    assert_eq!(
        status,
        json!({
            "state": "not_offering", "simulated": true,
            "message": "A Garmin watch is plugged in but is not offering its music storage.",
            "checks": [
                "Unplug the watch and plug it in again.",
                "Unlock the watch and answer any question on its screen.",
                "USB Mode = MTP on the watch (Watch Settings > System > Advanced > USB Mode).",
            ],
            "wake": "/api/watch/wake",
        })
    );
}

/// The app with `watch` that looks once at the start, then only when asked
/// to.
fn start_looking_only_when_asked(dir: &Path, watch: SimulatedWatch) -> App {
    let config = dir.join("config.toml");
    std::fs::write(&config, "").unwrap();
    let timing = WatchTiming {
        poll: Duration::from_secs(3600),
        ..common::fast_watch_timing()
    };
    App::with_timing(&config, watch, common::places(dir), timing).unwrap()
}

#[tokio::test]
async fn a_wake_answers_at_once_and_the_woken_watch_is_shown_as_plugged_in() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    watch.not_offering_until_woken();
    let app = start_looking_only_when_asked(dir.path(), watch);
    wait_for_watch(&app, "not_offering").await;

    let (status, _) = common::post_json(&app, "/api/watch/wake").await;

    assert_eq!(status, 202);
    wait_for_watch(&app, "plugged_in").await;
}

/// The watch state after the keeper has had many looks (every 20 ms).
async fn state_after_many_looks(app: &App) -> serde_json::Value {
    tokio::time::sleep(Duration::from_millis(300)).await;
    common::get_json(app, "/api/status").await.1["watch"]["state"].clone()
}

/// The app with `watch` and a grace that does not run out within a test.
fn start_with_a_long_grace(dir: &Path, watch: SimulatedWatch) -> App {
    let config = dir.join("config.toml");
    std::fs::write(&config, "").unwrap();
    let timing = WatchTiming {
        not_offering_grace: Duration::from_secs(3600),
        ..common::fast_watch_timing()
    };
    App::with_timing(&config, watch, common::places(dir), timing).unwrap()
}

#[tokio::test]
async fn a_watch_not_offering_within_the_grace_is_shown_waiting_without_checks_or_a_wake() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    watch.not_offering_until_woken();
    let app = start_with_a_long_grace(dir.path(), watch);

    let status = wait_for_watch(&app, "not_offering").await;

    assert_eq!(
        status,
        json!({
            "state": "not_offering", "simulated": true,
            "waiting": "A Garmin watch is plugged in. Waiting for it to offer its music \
                        storage; this can take a minute.",
        })
    );
    // Look after look, it stays so while the grace runs.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        common::get_json(&app, "/api/status").await.1["watch"],
        status
    );
}

/// Waits until the status's `watch` part has `what`, and gives it.
async fn wait_for_watch_with(
    app: &App,
    what: &str,
    mut has: impl FnMut(&serde_json::Value) -> bool,
) -> serde_json::Value {
    let mut last = serde_json::Value::Null;
    for _ in 0..250 {
        last = common::get_json(app, "/api/status").await.1["watch"].clone();
        if has(&last) {
            return last;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the watch did not get {what} within 5 s; last: {last}");
}

#[tokio::test]
async fn a_watch_that_offers_its_storage_while_waited_for_is_shown_plugged_in_without_the_message()
{
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    watch.not_offering_until_woken();
    let switches = watch.clone();
    let app = start_with_a_long_grace(dir.path(), watch);
    wait_for_watch(&app, "not_offering").await;

    // As on macOS, some seconds after plugging in: no wake needed.
    switches.start_offering();
    let mut seen = Vec::new();
    let plugged_in = wait_for_watch_with(&app, "plugged in", |w| {
        seen.push(w.clone());
        w["state"] == "plugged_in"
    })
    .await;

    assert_eq!(plugged_in["name"], "Simulated watch");
    for watch in seen {
        assert!(watch["message"].is_null(), "{watch}");
        assert!(watch["wake"].is_null(), "{watch}");
    }
}

#[tokio::test]
async fn after_the_grace_a_watch_still_not_offering_is_reported_with_the_checks_and_a_wake() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    watch.not_offering_until_woken();
    let config = dir.path().join("config.toml");
    std::fs::write(&config, "").unwrap();
    let timing = WatchTiming {
        not_offering_grace: Duration::from_millis(600),
        ..common::fast_watch_timing()
    };
    let app = App::with_timing(&config, watch, common::places(dir.path()), timing).unwrap();
    let waiting = wait_for_watch(&app, "not_offering").await;
    assert!(waiting["waiting"].is_string(), "{waiting}");

    let after = wait_for_watch_with(&app, "a message", |w| w["message"].is_string()).await;

    assert_eq!(
        after,
        json!({
            "state": "not_offering", "simulated": true,
            "message": "A Garmin watch is plugged in but is not offering its music storage.",
            "checks": [
                "Unplug the watch and plug it in again.",
                "Unlock the watch and answer any question on its screen.",
                "USB Mode = MTP on the watch (Watch Settings > System > Advanced > USB Mode).",
            ],
            "wake": "/api/watch/wake",
        })
    );
}

#[tokio::test]
async fn after_a_wake_the_status_says_so_through_the_watchs_absence_until_the_wait_is_over() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    watch.not_offering_even_when_woken();
    let switches = watch.clone();
    let config = dir.path().join("config.toml");
    std::fs::write(&config, "").unwrap();
    let timing = WatchTiming {
        after_wake: Duration::from_millis(1500),
        ..common::fast_watch_timing()
    };
    let app = App::with_timing(&config, watch, common::places(dir.path()), timing).unwrap();
    wait_for_watch(&app, "not_offering").await;

    common::post_json(&app, "/api/watch/wake").await;
    let waking = wait_for_watch_with(&app, "a waking line", |w| w["waking"].is_string()).await;

    assert_eq!(
        waking,
        json!({
            "state": "not_offering", "simulated": true,
            "message": "A Garmin watch is plugged in but is not offering its music storage.",
            "checks": [
                "Unplug the watch and plug it in again.",
                "Unlock the watch and answer any question on its screen.",
                "USB Mode = MTP on the watch (Watch Settings > System > Advanced > USB Mode).",
            ],
            "waking": "Asked the watch to start again; this can take a minute.",
        })
    );
    // A reset watch leaves USB for a while before it comes back.
    switches.unplug();
    assert_eq!(state_after_many_looks(&app).await, "not_offering");
    wait_for_watch(&app, "none").await;
}

#[tokio::test]
async fn a_wake_that_fails_says_so_with_the_message_the_checks_and_a_wake_until_the_next_wake() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    watch.not_offering_until_woken();
    watch.fail_wakes(true);
    let switches = watch.clone();
    let app = start_with_watch(dir.path(), "", watch);
    wait_for_watch(&app, "not_offering").await;

    common::post_json(&app, "/api/watch/wake").await;
    let failed = wait_for_watch_with(&app, "a failed wake", |w| w["wake_failed"].is_string()).await;

    assert_eq!(
        failed,
        json!({
            "state": "not_offering", "simulated": true,
            "message": "A Garmin watch is plugged in but is not offering its music storage.",
            "checks": [
                "Unplug the watch and plug it in again.",
                "Unlock the watch and answer any question on its screen.",
                "USB Mode = MTP on the watch (Watch Settings > System > Advanced > USB Mode).",
            ],
            "wake": "/api/watch/wake",
            "wake_failed": "The watch could not be started again: the simulated watch refused \
                            the reset. Unplug it and plug it in again.",
        })
    );
    // Look after look, the failure stays until the next wake.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        common::get_json(&app, "/api/status").await.1["watch"],
        failed
    );

    switches.fail_wakes(false);
    common::post_json(&app, "/api/watch/wake").await;
    let woken = wait_for_watch(&app, "plugged_in").await;
    assert!(woken["wake_failed"].is_null(), "{woken}");
}

#[tokio::test]
async fn a_watch_unplugged_while_running_shows_as_unplugged_and_comes_back_when_plugged_in() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    let switches = watch.clone();
    let app = start_with_watch(dir.path(), "", watch);
    wait_for_watch(&app, "plugged_in").await;

    switches.unplug();
    let unplugged = wait_for_watch(&app, "unplugged").await;

    assert_eq!(unplugged["message"], "The watch was unplugged.");
    assert_eq!(
        unplugged["checks"].as_array().unwrap().len(),
        checks_for_no_watch()
    );
    let (_, files) = common::get_json(&app, "/api/watch/files").await;
    assert_eq!(files["music"], json!([]));
    switches.plug_in();
    wait_for_watch(&app, "plugged_in").await;
}

#[tokio::test]
async fn a_watch_plugged_in_after_the_start_appears_without_asking() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    watch.unplug();
    let switches = watch.clone();
    let app = start_with_watch(dir.path(), "", watch);
    wait_for_watch(&app, "none").await;

    switches.plug_in();

    wait_for_watch(&app, "plugged_in").await;
}

#[tokio::test]
async fn a_watch_that_stops_answering_is_let_go_with_a_message_and_retry() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    let switches = watch.clone();
    let app = start_with_watch(dir.path(), "", watch);
    wait_for_watch(&app, "plugged_in").await;

    switches.stop_answering(true);
    let started = std::time::Instant::now();
    let stuck = wait_for_watch(&app, "not_answering").await;

    // The limit is 200 ms in the tests.
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    let message = stuck["message"].as_str().unwrap();
    assert!(message.contains("stopped answering"), "{message}");
    assert_eq!(stuck["retry"], "/api/watch/retry");
    switches.stop_answering(false);
    wait_for_watch(&app, "plugged_in").await;
}

#[tokio::test]
async fn the_identity_files_content_appears_in_no_response() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    put_files_of_another_tool(&watch);
    let app = start_with_watch(dir.path(), "", watch);
    wait_for_watch(&app, "plugged_in").await;

    for uri in ["/", "/api/status", "/api/watch/files", "/api/library"] {
        let response = common::get_text(&app, uri).await;

        assert!(
            !response.contains(SimulatedWatch::IDENTITY_SENTINEL),
            "{uri}: {response}"
        );
    }
}

/// `gmm serve` as its own process, with its log lines collected.
struct Served {
    child: std::process::Child,
    address: std::net::SocketAddr,
    log: std::sync::mpsc::Receiver<String>,
    lines: Vec<String>,
}

impl Served {
    /// Starts `gmm serve` with `args`, a config in `dir` that listens on a
    /// free port, and home and cache folders inside `dir`.
    fn start(dir: &Path, args: &[&std::ffi::OsStr]) -> Served {
        use std::io::BufRead;
        let config = dir.join("config.toml");
        std::fs::write(&config, "[server]\naddress = \"127.0.0.1\"\nport = 0\n").unwrap();
        let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_gmm"))
            .arg("serve")
            .arg("--config")
            .arg(&config)
            .args(args)
            .env("HOME", dir.join("home"))
            .env("XDG_CACHE_HOME", dir.join("cache"))
            .env_remove("GMM_CONFIG")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let (send, log) = std::sync::mpsc::channel();
        for stream in [
            Box::new(child.stderr.take().unwrap()) as Box<dyn std::io::Read + Send>,
            Box::new(child.stdout.take().unwrap()),
        ] {
            let send = send.clone();
            std::thread::spawn(move || {
                for line in std::io::BufReader::new(stream).lines() {
                    let _ = send.send(line.unwrap());
                }
            });
        }
        let mut served = Served {
            child,
            address: "127.0.0.1:0".parse().unwrap(),
            log,
            lines: Vec::new(),
        };
        let line = served.wait_for_line("serving on http://");
        let address = line.split("http://").nth(1).unwrap().trim_end_matches('/');
        served.address = address.parse().unwrap();
        served
    }

    /// The first line with `text`: one already read, or the next to come.
    /// The watch is taken before the server listens, so "watch plugged in"
    /// may be logged before "serving on" and is then among the lines read
    /// while waiting for that one.
    fn wait_for_line(&mut self, text: &str) -> String {
        if let Some(line) = self.lines.iter().find(|line| line.contains(text)) {
            return line.clone();
        }
        loop {
            let line = self
                .log
                .recv_timeout(Duration::from_secs(10))
                .unwrap_or_else(|_| panic!("no line with {text:?} in 10 s: {:?}", self.lines));
            self.lines.push(line.clone());
            if line.contains(text) {
                return line;
            }
        }
    }

    /// Stops the program and gives every line it logged.
    fn stop(mut self) -> Vec<String> {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
        self.lines.extend(self.log.iter());
        self.lines
    }
}

#[tokio::test]
async fn gmm_serve_with_a_simulated_watch_labels_it_and_never_shows_or_logs_the_identity_file() {
    let dir = tempfile::tempdir().unwrap();
    let watch = SimulatedWatch::new(&dir.path().join("watch")).unwrap();
    put_files_of_another_tool(&watch);
    let mut served = Served::start(
        dir.path(),
        &["--simulated-watch".as_ref(), watch.folder().as_os_str()],
    );

    let started = std::time::Instant::now();
    let mut status = String::new();
    while started.elapsed() < Duration::from_secs(5) && !status.contains("plugged_in") {
        status = common::get_over_socket(served.address, "/api/status").await;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let files = common::get_over_socket(served.address, "/api/watch/files").await;
    served.wait_for_line("Simulated watch");
    let log = served.stop();

    assert!(status.contains(r#""state":"plugged_in""#), "{status}");
    assert!(status.contains(r#""simulated":true"#), "{status}");
    assert!(
        files.contains("Music/Band/First Light/morning.mp3"),
        "{files}"
    );
    for text in [&status, &files, &log.join("\n")] {
        assert!(!text.contains(SimulatedWatch::IDENTITY_SENTINEL), "{text}");
    }
}

/// Spec WA6: when the terminal version stops (SIGTERM or Ctrl-C end
/// `run`; `run_until` ends the same way on its own signal), it lets go of
/// the watch before the program ends.
#[tokio::test]
async fn a_stopped_server_lets_go_of_the_watch() {
    let dir = tempfile::tempdir().unwrap();
    let watch = simulated_watch(dir.path());
    let switches = watch.clone();
    let app = start_with_watch(dir.path(), "[server]\nport = 0\n", watch);
    wait_for_watch(&app, "plugged_in").await;
    let server = app.bind().await.unwrap();
    let held_while_serving = switches.is_held();

    server
        .run_until(tokio::time::sleep(Duration::from_millis(50)))
        .await
        .unwrap();

    assert!(held_while_serving);
    assert!(
        !switches.is_held(),
        "the watch is still held after the server stopped"
    );
}
